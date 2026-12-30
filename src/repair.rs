//! Makes a damaged store work again, with all writes before the first one that can't be read.
//!
//! What the records before the damage say has to be exactly what the store held at some moment. After
//! each `put` and `del` that's so by itself. But `compact` leaves out what was replaced, so the
//! records that it wrote belong together: only with the last of them they say something, and that is
//! how it was at the time of `compact`. A `batch` counts only as a whole too. The heads say how far
//! `compact` got (`Whole`). For files of earlier versions it can often be worked out.
//!
//! The new file is whole and on the disk before anything else happens. Then the damaged one gets a
//! second name, and then the new one takes its place. So at each moment there is either the damaged
//! store or the repaired one.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::journal;
use crate::log::*;
use crate::store::{finish_new, open_db, same_rights, DB, MAGIC};

/// Not the name that `compact` uses, so that nothing is lost that may be there.
const NEW: &str = "minikv.db.repaired";

/// Returns the number of the last write that is there now, and where the damaged file is, if there
/// was any damage.
pub fn repair(dir: &Path) -> Result<(u64, Option<PathBuf>)> {
    let Some(lock) = open_dir(dir)? else {
        return Ok((0, None));
    };
    lock.lock().map_err(failed("lock", dir))?;
    if journal::is_node(dir)? {
        let why = "belongs to a node. Give the node an empty folder, and it gets all from the others";
        return Err(Trouble(format!("{} {why}", dir.display())));
    }
    let Some(file) = open_db(dir, OpenOptions::new().read(true))? else {
        return Ok((0, None));
    };
    let path = dir.join(DB);
    let damage = match check(&file, &path, MAGIC, |_| Ok(())) {
        Ok(state) => return Ok((state.head.seq, None)),
        Err(Trouble(damage)) => damage,
    };
    let kept = find(&file, &path).ok_or_else(|| {
        let why = "What can still be read doesn't say for sure what the store held at any moment. \
                   Nothing was changed";
        Trouble(format!("{damage}. {why}"))
    })?;

    let new = dir.join(NEW);
    let result = write_new(&file, &path, &new, kept).and_then(|()| {
        let old = keep_damaged(dir, &file, &path)?;
        lock.sync_all().map_err(failed("sync", dir))?;
        fs::rename(&new, &path).map_err(failed("replace", &path))?;
        Ok(old)
    });
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    let old = result?;
    lock.sync_all().map_err(failed("sync", dir))?;
    Ok((kept.seq, Some(old)))
}

/// The last moment that can be brought back.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Kept {
    seq: u64,
    /// Where the last record ends that belongs to it.
    end: u64,
    whole: Whole,
}

/// What the heads that can be read know.
struct Hints {
    heads: Vec<Head>,
    whole: Option<Whole>,
    /// The heads say `whole` themselves. If not, it is worked out from how many there have been.
    said: bool,
    /// `Whole::seq` isn't greater than this, even if it isn't known.
    at_most: Option<u64>,
}

impl Hints {
    fn read(file: &File) -> Hints {
        let mut heads = Vec::new();
        for place in 0..2 {
            let mut b = [0; HEAD];
            if file.read_exact_at(&mut b, place * HEAD as u64).is_ok() {
                heads.extend(Head::decode(&b, MAGIC, place));
            }
        }
        let said = heads.iter().find_map(|head| head.whole);
        // A new file starts with the rounds 0 and 1, and each one after that is at least one write.
        let first = heads.iter().find(|head| head.round <= 1);
        let first = first.map(|head| Whole { seq: head.seq, end: head.end });
        let at_most = heads.iter().map(|head| head.seq.saturating_sub(head.round.saturating_sub(1))).min();
        let never_compacted = (at_most == Some(0)).then_some(Whole { seq: 0, end: LOG });
        Hints { whole: said.or(first).or(never_compacted), said: said.is_some(), at_most, heads }
    }
}

/// Reads as far as it goes. None: there is no moment that is sure.
fn find(file: &File, path: &Path) -> Option<Kept> {
    let Hints { heads, whole, said, at_most } = Hints::read(file);
    let len = file.metadata().ok()?.len();
    let to = match heads[..] {
        // What stands behind was never reported as done.
        [a, b] => newest(a, b).map_or(len, |head| head.end.min(len)),
        _ => len,
    };
    let mut kept = None;
    let (mut last, mut count) = (0, 0);
    // Whether everything is there up to here that is needed for each moment from now on.
    let mut is_whole = false;
    if let Some(whole) = whole.filter(|whole| whole.end == LOG) {
        (is_whole, last) = (true, whole.seq);
        kept = Some(Kept { seq: whole.seq, end: LOG, whole });
    }
    let stop = || Err(Trouble(String::new()));
    // It ends with an error where the damage is.
    let _ = replay(file, path, (LOG, to), 0, |record| {
        let end = record.at + record.raw.len() as u64;
        // A piece may have been cut out, so that all that is left can be read.
        let out_of_step = |head: &Head| {
            (record.at < head.end && head.end < end) || (head.end == end && record.seq > head.seq)
        };
        if heads.iter().any(out_of_step) || (is_whole && record.seq != last + 1) {
            return stop();
        }
        last = record.seq;
        count += 1;
        match whole {
            Some(whole) if !is_whole && end >= whole.end => {
                if end > whole.end || record.seq > whole.seq {
                    return stop();
                }
                (is_whole, last) = (true, whole.seq);
                kept = Some(Kept { seq: last, end, whole: Whole::of(count, last, end) });
                return Ok(());
            }
            _ => {}
        }
        // Without a word from the heads, it is sure only if nothing at all is missing, or if so many
        // writes have been made that `compact` must have been before.
        let all = !said && count == last;
        let late = !said && at_most.is_some_and(|at_most| last >= at_most);
        is_whole |= late;
        if (is_whole || all) && !record.goes_on {
            let known = whole.filter(|whole| is_whole && end > whole.end && count != last);
            kept = Some(Kept { seq: last, end, whole: known.unwrap_or(Whole::of(count, last, end)) });
        }
        Ok(())
    });
    kept
}

fn write_new(old: &File, path: &Path, new: &Path, Kept { seq, end, whole }: Kept) -> Result<()> {
    let failed = |e| failed("write", new)(e);
    let file = File::create(new).map_err(failed)?;
    same_rights(old, &file, false).map_err(failed)?;
    let mut out = BufWriter::with_capacity(1 << 18, &file);
    out.seek(SeekFrom::Start(LOG)).map_err(failed)?;
    replay(old, path, (LOG, end), 0, |record| out.write_all(record.raw).map_err(failed))?;
    out.flush().map_err(failed)?;
    finish_new(&file, seq, end, whole).map_err(failed)
}

/// Gives the damaged file another name, besides the one that it has.
fn keep_damaged(dir: &Path, file: &File, path: &Path) -> Result<PathBuf> {
    let mine = file.metadata().map_err(failed("read", path))?;
    for i in 1.. {
        let name = dir.join(format!("{DB}.damaged-{i}"));
        match fs::hard_link(path, &name) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                // Perhaps from a `repair` that was stopped right after this.
                let there = fs::symlink_metadata(&name).map_err(failed("read", &name))?;
                if (there.dev(), there.ino()) == (mine.dev(), mine.ino()) {
                    return Ok(name);
                }
            }
            // Some disks, like most USB sticks, can't give a file two names.
            Err(_) => {
                let result = copy(file, &name);
                if result.is_err() {
                    let _ = fs::remove_file(&name);
                }
                return result.map(|()| name.clone()).map_err(failed("write", &name));
            }
        }
    }
    unreachable!("there is always a number left")
}

fn copy(mut from: &File, name: &Path) -> io::Result<()> {
    let mut to = File::create_new(name)?;
    from.seek(SeekFrom::Start(0))?;
    io::copy(&mut from, &mut to)?;
    to.sync_all()
}
