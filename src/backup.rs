//! Makes a copy of a store, as a store of its own.
//!
//! The copy is made in a folder beside the one that was asked for, `FOLDER.part-1`, and only gets its
//! name when all of it is on the disk. So under that name there is never a half one. The heads of its
//! file are written last. If this is stopped on the way, what is left in `FOLDER.part-1` can't be taken
//! for a store either.
//!
//! The copy has the same log as the store. What a node knows is written as the `put`s that made it,
//! with the numbers of the group.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::journal;
use crate::log::*;
use crate::store::{self, copy_log, finish_new, DB, MADE};

/// Returns the number of the last write in the copy.
pub fn backup(dir: &Path, folder: &Path) -> Result<u64> {
    let there = || Trouble(format!("{} is there already. Nothing was changed", folder.display()));
    // Without a slash at its end, which would follow a link.
    let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
        return Err(there());
    };
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let folder = &parent.join(name);
    match folder.symlink_metadata() {
        Ok(_) => return Err(there()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(failed("read", folder)(e)),
    }
    // Perhaps a disk that isn't there. The copy would end up on another one, and nobody would notice.
    if !parent.is_dir() {
        return Err(Trouble(format!("there is no folder {} to make the copy in", parent.display())));
    }

    let source = Source::open(dir)?;
    let part = make_part(parent, name.to_os_string())?;
    let result = source.copy_to(&part).and_then(|seq| {
        sync_folder(&part)?;
        // Two at the same time: the first one wins, because its folder isn't empty.
        fs::rename(&part, folder).map_err(|e| match e.kind() {
            ErrorKind::DirectoryNotEmpty | ErrorKind::NotADirectory | ErrorKind::AlreadyExists => there(),
            _ => failed("make", folder)(e),
        })?;
        Ok(seq)
    });
    if result.is_err() {
        // Only what was made here.
        let _ = fs::remove_file(part.join(DB));
        let _ = fs::remove_file(part.join(MADE));
        let _ = fs::remove_dir(&part);
    }
    let seq = result?;
    sync_parents(folder)?;
    Ok(seq)
}

fn sync_folder(dir: &Path) -> Result<()> {
    File::open(dir).and_then(|dir| dir.sync_all()).map_err(failed("sync", dir))
}

/// Makes an empty folder with a name that nobody has.
fn make_part(parent: &Path, name: OsString) -> Result<PathBuf> {
    for i in 1.. {
        let mut name = name.clone();
        name.push(format!(".part-{i}"));
        let part = parent.join(name);
        match DirBuilder::new().mode(0o700).create(&part) {
            Ok(()) => return Ok(part),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed("make", &part)(e)),
        }
    }
    unreachable!("there is always a number left")
}

struct Source {
    path: PathBuf,
    dir: Permissions,
    file: Permissions,
    what: What,
}

enum What {
    Store(File, Head, Whole),
    Node(journal::Stopped),
}

impl Source {
    fn open(dir: &Path) -> Result<Source> {
        let rights = |path: &Path| path.metadata().map(|m| m.permissions()).map_err(failed("read", path));
        if journal::is_node(dir)? {
            let what = What::Node(journal::read_stopped(dir)?);
            let path = dir.join(journal::DB);
            return Ok(Source { dir: rights(dir)?, file: rights(&path)?, path, what });
        }
        let Some((file, head, whole)) = store::read_whole(dir)? else {
            return Err(Trouble(format!("there is no store in {}", dir.display())));
        };
        let path = dir.join(DB);
        let what = What::Store(file, head, whole);
        Ok(Source { dir: rights(dir)?, file: rights(&path)?, path, what })
    }

    fn copy_to(&self, part: &Path) -> Result<u64> {
        let path = part.join(DB);
        let failed = |e| failed("write", &path)(e);
        let file = File::create_new(&path).map_err(failed)?;
        // Nobody may read the copy who can't read the store. But whoever makes it has to be able to
        // use it. Some disks don't know such rights, and then there is nothing to keep.
        let keep = |path: &Path, rights: &Permissions, own| {
            let _ = fs::set_permissions(path, Permissions::from_mode(rights.mode() & 0o777 | own));
        };
        keep(&path, &self.file, 0o600);
        let seq = match &self.what {
            What::Store(from, head, whole) => {
                copy_log(from, &self.path, &file, &path, head.end)?;
                finish_new(&file, head.seq, head.end, *whole).map_err(failed)?;
                head.seq
            }
            What::Node(node) => {
                let mut out = BufWriter::with_capacity(1 << 18, &file);
                out.seek(SeekFrom::Start(LOG)).map_err(failed)?;
                let (mut end, mut count) = (LOG, 0);
                let mut raw = Vec::new();
                node.each_put(|n, key, value| {
                    raw.clear();
                    encode_record(&mut raw, n, key, Some(value), false);
                    end += raw.len() as u64;
                    count += 1;
                    out.write_all(&raw).map_err(failed)
                })?;
                out.flush().map_err(failed)?;
                let seq = node.last_n()?;
                finish_new(&file, seq, end, Whole::of(count, seq, end)).map_err(failed)?;
                seq
            }
        };
        let made = part.join(MADE);
        File::create_new(&made).map_err(crate::log::failed("make", &made))?;
        keep(part, &self.dir, 0o700);
        Ok(seq)
    }
}
