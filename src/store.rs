//! The store: one file, `minikv.db`, with two heads and a log behind them.
//!
//! ```text
//! 0      head 0   4096 bytes: magic, round, seq, end, whole, zeros, crc
//! 4096   head 1   the same
//! 8192   the log  records, one after the other: crc, seq, key length, value length, key, value
//! ```
//!
//! For a key that ends by itself, the highest bit of the value length is set, and the time when it
//! ends stands before the key. Versions before this one take such a record for damage.
//!
//! Changes that belong together have one head, so usually all of them are there or none. To be sure
//! of it when a head has to be made again from the log, all of their records but the last have the
//! highest bit of the key length set. The log can't end after one of these.
//!
//! A write adds its records to the log and syncs them. Then it writes a head that says how far the
//! log goes now, and syncs that. Only then it is reported as done. Heads take turns, so the one
//! before is still whole if the power goes while the new one is written.
//!
//! This is what makes damage and an interrupted write tell apart:
//! * Up to `end` of the newest head everything was reported as done. All of it has to be right.
//! * What stands behind `end` was never reported as done, and is left out.
//! * If one head can't be read, it may be the newest, cut off by a power failure or damaged later.
//!   Its records were synced before it was written, so they have to be there, whole, up to the end
//!   of the file. If they are, they count. If they aren't, the file is damaged.
//!
//! The log up to `end` never changes. `compact` writes a new file and puts it in place of the old
//! one, so a reader can go on with the file it has opened, without a lock.
//!
//! A write does the same by itself when the log would get longer than `limit` with it. Then the new
//! file has the changes in it already, and they are done when it is in place. If the new file can't
//! be made, for example because the disk is full, the write goes to the log as usual.
//!
//! `whole` in the heads is only for `repair`, see `log::Whole`. Versions before that left zeros there
//! and don't look at it.
//!
//! `minikv.made` is empty. It is made once the first `minikv.db` is safely there, so a store whose
//! file got lost isn't taken for a new one.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{self, BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::ops::Bound;
use std::os::unix::fs::{fchown, FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::crc::crc64;
use crate::journal;
use crate::log::*;

pub const DB: &str = "minikv.db";
const NEW: &str = "minikv.db.new";
pub const MADE: &str = "minikv.made";

pub const MAGIC: &Magic = b"minikv store 1\n\0";
/// A log that isn't longer than this is never made small without being asked.
const ROOM: u64 = 1_000_000;

/// How long the log may get before a write makes it small, if this much of it is still needed.
fn limit(needed: u64) -> u64 {
    2 * needed + ROOM
}

// ---------------------------------------------------------------- the folder

/// Opens the file of the store. None if this is a folder without a store.
pub fn open_db(dir: &Path, options: &OpenOptions) -> Result<Option<File>> {
    let (db, made) = (dir.join(DB), dir.join(MADE));
    match options.open(&db) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if made.try_exists().map_err(failed("read", &made))? {
                return Err(Trouble(format!("{} is missing", db.display())));
            }
            if journal::is_node(dir)? {
                let why = "belongs to a node. Only the group can change what is in it";
                return Err(Trouble(format!("{} {why}", dir.display())));
            }
            Ok(None)
        }
        Err(e) => Err(failed("open", &db)(e)),
    }
}

// ---------------------------------------------------------------- reading

/// Opens the store for reading, and checks all of it. The lock is gone when this returns, so
/// nobody has to wait for a reader whose output nobody takes.
fn read_store(dir: &Path, visit: impl FnMut(Record) -> Result<()>) -> Result<Option<(File, Head)>> {
    let Some(lock) = open_dir(dir)? else {
        return Ok(None);
    };
    lock.lock_shared().map_err(failed("lock", dir))?;
    let Some(file) = open_db(dir, OpenOptions::new().read(true))? else {
        return Ok(None);
    };
    let State { head, .. } = check(&file, &dir.join(DB), MAGIC, visit)?;
    Ok(Some((file, head)))
}

/// Opens the store for a copy of its log.
pub fn read_whole(dir: &Path) -> Result<Option<(File, Head, Whole)>> {
    let mut count = 0;
    let store = read_store(dir, |_| {
        count += 1;
        Ok(())
    })?;
    Ok(store.map(|(file, head)| {
        let whole = head.whole.unwrap_or(Whole::of(count, head.seq, head.end));
        (file, head, whole)
    }))
}

pub fn get(dir: &Path, key: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut found = None;
    read_store(dir, |record| {
        if record.key == key {
            found = record.value.map(|v| (v.bytes.to_vec(), v.ends));
        }
        Ok(())
    })?;
    let now = Moment::now();
    Ok(found.filter(|&(_, ends)| is_there(ends, now)).map(|(bytes, _)| bytes))
}

fn is_there(ends: Option<Moment>, now: Moment) -> bool {
    ends.is_none_or(|ends| now < ends)
}

/// The newest record of a key: where it is, how long it is, and when the key ends.
struct Place {
    at: u64,
    len: usize,
    ends: Option<Moment>,
}

impl Place {
    fn of(record: &Record, value: Value) -> Place {
        Place { at: record.at, len: record.raw.len(), ends: value.ends }
    }

    /// Reads the value again. It was right a moment ago, but a disk that fails can give something
    /// else now.
    fn value<'a>(&self, file: &File, path: &Path, key: &[u8], raw: &'a mut Vec<u8>) -> Result<&'a [u8]> {
        raw.resize(self.len, 0);
        file.read_exact_at(raw, self.at).map_err(failed("read", path))?;
        match decode_record(raw, self.at) {
            Some(Record { key: k, value: Some(value), .. }) if k == key => Ok(value.bytes),
            _ => Err(damaged(path, format!("the record at byte {}", self.at))),
        }
    }
}

/// A key that has ended stays in here until `drop_ended`, in place of what it had before.
type Index = BTreeMap<Vec<u8>, Place>;

fn note(index: &mut Index, record: &Record) {
    let Some(value) = record.value else {
        index.remove(record.key);
        return;
    };
    let place = Place::of(record, value);
    if let Some(old) = index.get_mut(record.key) {
        *old = place;
    } else {
        index.insert(record.key.to_vec(), place);
    }
}

fn drop_ended(index: &mut Index) {
    let now = Moment::now();
    index.retain(|_, place| is_there(place.ends, now));
}

/// All keys and values as they are at this moment, sorted by the bytes of the keys.
pub struct Scan {
    path: PathBuf,
    file: Option<File>,
    index: Index,
}

pub fn scan(dir: &Path) -> Result<Scan> {
    let mut index = Index::new();
    let file = read_store(dir, |record| {
        note(&mut index, &record);
        Ok(())
    })?;
    drop_ended(&mut index);
    Ok(Scan { path: dir.join(DB), file: file.map(|(file, _)| file), index })
}

/// How many keys there are that start with this.
pub fn count(dir: &Path, prefix: &[u8]) -> Result<usize> {
    let mut index = Index::new();
    read_store(dir, |record| {
        if record.key.starts_with(prefix) {
            note(&mut index, &record);
        }
        Ok(())
    })?;
    drop_ended(&mut index);
    Ok(index.len())
}

/// Which keys a `scan` prints.
#[derive(Clone, Copy)]
pub struct Part<'a> {
    /// Only those that come after this one, if it is given. It needn't be there.
    pub after: Option<&'a [u8]>,
    /// Not more than this.
    pub limit: usize,
}

impl Part<'_> {
    pub fn of<'m, V>(&self, map: &'m BTreeMap<Vec<u8>, V>) -> impl Iterator<Item = (&'m Vec<u8>, &'m V)> {
        let from = self.after.map_or(Bound::Unbounded, Bound::Excluded);
        map.range::<[u8], _>((from, Bound::Unbounded))
    }
}

impl Scan {
    pub fn each<E: From<Trouble>>(
        &self,
        part: Part,
        mut visit: impl FnMut(&[u8], &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut raw = Vec::new();
        for (key, place) in part.of(&self.index).take(part.limit) {
            visit(key, place.value(file, &self.path, key, &mut raw)?)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- writing

/// How much of the log is still needed. This has to be fast, because each write works it out, so it
/// tells keys apart only by a checksum. Two keys with the same one make the sum a bit wrong. That's
/// good enough to decide when to make the file small, but not what to leave out of it.
#[derive(Default)]
struct Needed {
    bytes: u64,
    /// The length of the newest record of each key.
    lens: ByChecksum<u32>,
    /// Only for keys that end by themselves.
    ends: ByChecksum<Moment>,
}

type ByChecksum<T> = HashMap<u64, T, BuildHasherDefault<AsItIs>>;

/// The keys are checksums already. They only get mixed a bit, because those of similar keys are
/// similar in some way too.
#[derive(Default)]
struct AsItIs(u64);

impl Hasher for AsItIs {
    fn write(&mut self, _: &[u8]) {
        unreachable!("only numbers are used")
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(32);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

impl Needed {
    fn note(&mut self, key: &[u8], len: usize, value: Option<Value>) {
        let key = crc64(key);
        let old = if value.is_some() {
            self.bytes += len as u64;
            self.lens.insert(key, len as u32)
        } else {
            self.lens.remove(&key)
        };
        self.bytes -= old.unwrap_or(0) as u64;
        if let Some(ends) = value.and_then(|v| v.ends) {
            self.ends.insert(key, ends);
        } else if !self.ends.is_empty() {
            self.ends.remove(&key);
        }
    }

    fn drop_ended(&mut self, now: Moment) {
        for (key, _) in self.ends.extract_if(|_, ends| !is_there(Some(*ends), now)) {
            self.bytes -= self.lens.remove(&key).unwrap_or(0) as u64;
        }
    }
}

/// A change to one key.
pub struct Change<'a> {
    pub key: &'a [u8],
    /// None: the key is taken away.
    pub value: Option<&'a [u8]>,
    /// How long the key stays, if not for good.
    pub seconds: Option<u64>,
}

/// Writes to the store. Between `begin` and `commit` or `compact` no one else can.
pub struct Writer {
    dir: PathBuf,
    path: PathBuf,
    lock: Option<File>,
    /// The file that this writer has checked, and its newest head.
    open: Option<(File, Head)>,
    /// What to say in the next head, if the newest one comes from a version that didn't say it.
    whole: Whole,
    /// Records that aren't in the file yet, and the number of the last one.
    waiting: Vec<u8>,
    seq: u64,
    /// How much is needed of the log and of `waiting`.
    needed: Needed,
    /// These two take long, so in a long `load` they aren't done for each write, but only when the
    /// log has got this long: to find keys that have ended, and to try again to make a new file.
    look_at: u64,
    try_at: u64,
    /// A key, and where its newest value was when the file was checked.
    watched: Option<(Vec<u8>, Option<Place>)>,
}

/// Puts a new value in place of `old`. None: the key has another one, or there is none, and nothing
/// has changed.
pub fn swap(dir: &Path, key: &[u8], old: &[u8], new: &[u8]) -> Result<Option<u64>> {
    let Some(lock) = open_dir(dir)? else {
        return Ok(None);
    };
    lock.lock().map_err(failed("lock", dir))?;
    if open_db(dir, OpenOptions::new().read(true))?.is_none() {
        return Ok(None);
    }
    let mut writer = Writer::closed(dir);
    writer.watched = Some((key.to_vec(), None));
    writer.reopen(&lock)?;
    writer.seq = writer.current().1.seq;
    // From here to `commit` no one else can change anything.
    writer.lock = Some(lock);
    if !writer.watched_is(old)? {
        return Ok(None);
    }
    let seq = writer.change(&[Change { key, value: Some(new), seconds: None }])?;
    writer.commit()?;
    Ok(Some(seq))
}

/// Why there is no new file in place of the old one.
enum NotReplaced {
    /// It couldn't be made. The old file is as it was.
    NoNewFile(Trouble),
    /// Something else is wrong, so nothing may go on.
    Broken(Trouble),
}

impl From<Trouble> for NotReplaced {
    fn from(trouble: Trouble) -> NotReplaced {
        NotReplaced::Broken(trouble)
    }
}

impl From<NotReplaced> for Trouble {
    fn from(why: NotReplaced) -> Trouble {
        match why {
            NotReplaced::NoNewFile(trouble) | NotReplaced::Broken(trouble) => trouble,
        }
    }
}

impl Writer {
    /// Makes the store if it isn't there.
    pub fn new(dir: &Path) -> Result<Writer> {
        let mut writer = Writer::closed(dir);
        writer.begin()?;
        writer.lock = None;
        Ok(writer)
    }

    fn closed(dir: &Path) -> Writer {
        Writer {
            dir: dir.to_path_buf(),
            path: dir.join(DB),
            lock: None,
            open: None,
            whole: Whole { seq: 0, end: LOG },
            waiting: Vec::new(),
            seq: 0,
            needed: Needed::default(),
            look_at: 0,
            try_at: 0,
            watched: None,
        }
    }

    /// Waits until no one else uses the store, and takes in what others changed meanwhile.
    fn begin(&mut self) -> Result<()> {
        if self.lock.is_some() {
            return Ok(());
        }
        let lock = match open_dir(&self.dir)? {
            Some(lock) => lock,
            None if self.open.is_some() => {
                return Err(Trouble(format!("{} is gone", self.dir.display())))
            }
            None => {
                fs::create_dir_all(&self.dir).map_err(failed("make", &self.dir))?;
                File::open(&self.dir).map_err(failed("open", &self.dir))?
            }
        };
        lock.lock().map_err(failed("lock", &self.dir))?;
        if !self.is_unchanged()? {
            self.reopen(&lock)?;
        }
        self.seq = self.current().1.seq;
        self.lock = Some(lock);
        Ok(())
    }

    fn current(&self) -> (&File, Head) {
        let (file, head) = self.open.as_ref().expect("begin has opened the file");
        (file, *head)
    }

    fn is_unchanged(&self) -> Result<bool> {
        let Some((file, head)) = &self.open else {
            return Ok(false);
        };
        // `file` is still open, so no other file can have its inode number.
        let there = fs::metadata(&self.path).map_err(failed("read", &self.path))?;
        let mine = file.metadata().map_err(failed("read", &self.path))?;
        Ok((there.dev(), there.ino(), there.len()) == (mine.dev(), mine.ino(), head.end)
            && match read_heads(file, &self.path, MAGIC)? {
                [Some(a), Some(b)] => newest(a, b) == Some(*head),
                _ => false,
            })
    }

    /// Opens and checks the file, and finishes or takes back what a killed run left half done.
    fn reopen(&mut self, lock: &File) -> Result<()> {
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        let file = match open_db(&self.dir, &options)? {
            Some(file) => file,
            None => {
                self.replace(lock, 0, None, false)?;
                options.open(&self.path).map_err(failed("open", &self.path))?
            }
        };
        let mut count = 0;
        let State { head, rebuilt } = {
            self.needed = Needed::default();
            (self.look_at, self.try_at) = (0, 0);
            check(&file, &self.path, MAGIC, |record| {
                count += 1;
                self.needed.note(record.key, record.raw.len(), record.value);
                if let Some((_, place)) = self.watched.as_mut().filter(|(key, _)| key == record.key) {
                    *place = record.value.map(|value| Place::of(&record, value));
                }
                Ok(())
            })?
        };

        // A run that was killed can have put this file in place without syncing the folder.
        lock.sync_all().map_err(failed("sync", &self.dir))?;
        let made = self.dir.join(MADE);
        if !made.try_exists().map_err(failed("read", &made))? {
            sync_parents(&self.dir)?;
            File::create(&made).map_err(failed("make", &made))?;
            lock.sync_all().map_err(failed("sync", &self.dir))?;
        }
        let new = self.dir.join(NEW);
        match fs::remove_file(&new) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(failed("remove", &new)(e)),
            _ => {}
        }

        file.set_len(head.end).map_err(failed("write", &self.path))?;
        if rebuilt {
            file.sync_data().map_err(failed("sync", &self.path))?;
        }
        // If a sync failed earlier, the system can hold a head that isn't on the disk, and not know
        // it. Writing the same bytes again makes the next sync take them along.
        head.write(&file, MAGIC).map_err(failed("write", &self.path))?;
        if rebuilt {
            file.sync_data().map_err(failed("sync", &self.path))?;
        }
        self.whole = Whole::of(count, head.seq, head.end);
        self.open = Some((file, head));
        Ok(())
    }

    /// Whether the watched key has this value now.
    fn watched_is(&self, value: &[u8]) -> Result<bool> {
        let Some((key, Some(place))) = &self.watched else { return Ok(false) };
        if !is_there(place.ends, Moment::now()) {
            return Ok(false);
        }
        let mut raw = Vec::new();
        Ok(place.value(self.current().0, &self.path, key, &mut raw)? == value)
    }

    /// Notes changes that belong together: all of them will be there, or none. Returns the number
    /// of the last one. They are done when `commit` has returned. The seconds start now, not before
    /// others have let go of the store, and for all of them at the same moment.
    pub fn change(&mut self, changes: &[Change]) -> Result<u64> {
        self.begin()?;
        let now = Moment::now();
        for (i, change) in changes.iter().enumerate() {
            self.seq += 1;
            let ends = change.seconds.map(|s| now.plus_seconds(s));
            let value = change.value.map(|bytes| Value { bytes, ends });
            let goes_on = i + 1 < changes.len();
            let start = self.waiting.len();
            encode_record(&mut self.waiting, self.seq, change.key, value, goes_on);
            self.needed.note(change.key, self.waiting.len() - start, value);
        }
        Ok(self.seq)
    }

    /// Brings the changes safely to the disk, all together, and lets others use the store.
    pub fn commit(&mut self) -> Result<()> {
        if !self.waiting.is_empty() && !self.make_small()? {
            let (file, head) = self.current();
            let next = Head {
                round: head.round + 1,
                seq: self.seq,
                end: head.end + self.waiting.len() as u64,
                whole: head.whole.or(Some(self.whole)),
            };
            file.write_all_at(&self.waiting, head.end)
                .and_then(|()| file.sync_data())
                .and_then(|()| next.write(file, MAGIC))
                .and_then(|()| file.sync_data())
                .map_err(failed("write", &self.path))?;
            if let Some((_, head)) = &mut self.open {
                *head = next;
            }
        }
        self.waiting.clear();
        self.lock = None;
        Ok(())
    }

    /// If the log would get too long with the changes that wait, writes a new file with what is
    /// needed of both. Returns whether it did.
    fn make_small(&mut self) -> Result<bool> {
        let end = self.current().1.end + self.waiting.len() as u64;
        if end - LOG <= ROOM {
            return Ok(false);
        }
        let later = end + ROOM.max(end / 8);
        if end >= self.look_at {
            self.needed.drop_ended(Moment::now());
            self.look_at = later;
        }
        if end - LOG > limit(self.needed.bytes) && end >= self.try_at {
            match self.write_needed(true) {
                Ok(()) => return Ok(true),
                Err(NotReplaced::NoNewFile(_)) => self.try_at = later,
                Err(NotReplaced::Broken(trouble)) => return Err(trouble),
            }
        }
        Ok(false)
    }

    /// Writes a new file with only what is still needed. Returns the number of the last write.
    pub fn compact(&mut self) -> Result<u64> {
        self.commit()?;
        self.begin()?;
        self.write_needed(false)?;
        self.lock = None;
        Ok(self.seq)
    }

    /// Puts a new file in place, with the records that are still needed. The next `begin` finds
    /// another file there than the one it knows, and opens and checks it.
    fn write_needed(&self, keep_owner: bool) -> std::result::Result<(), NotReplaced> {
        let lock = self.lock.as_ref().expect("begin has locked the folder");
        self.replace(lock, self.seq, Some(self.current()), keep_owner)
    }

    /// Puts a new file in place of the old one, or of none.
    fn replace(
        &self,
        lock: &File,
        seq: u64,
        old: Option<(&File, Head)>,
        keep_owner: bool,
    ) -> std::result::Result<(), NotReplaced> {
        let new = self.dir.join(NEW);
        let result = self.write_new(&new, seq, old, keep_owner).and_then(|()| {
            let failed = failed("replace", &self.path);
            fs::rename(&new, &self.path).map_err(|e| NotReplaced::NoNewFile(failed(e)))
        });
        if result.is_err() {
            // The old file is as it was. What is left of the new one only takes room.
            let _ = fs::remove_file(&new);
        }
        result?;
        Ok(lock.sync_all().map_err(failed("sync", &self.dir))?)
    }

    fn write_new(
        &self,
        new: &Path,
        seq: u64,
        old: Option<(&File, Head)>,
        keep_owner: bool,
    ) -> std::result::Result<(), NotReplaced> {
        let failed = |e| NotReplaced::NoNewFile(failed("write", new)(e));
        let file = File::create(new).map_err(failed)?;
        let (mut end, mut count) = (LOG, 0);
        if let Some((old, head)) = old {
            same_rights(old, &file, keep_owner).map_err(failed)?;
            let mut out = BufWriter::with_capacity(1 << 18, &file);
            out.seek(SeekFrom::Start(LOG)).map_err(failed)?;
            let mut index = Index::new();
            self.records(old, head, |record| -> Result<()> {
                note(&mut index, &record);
                Ok(())
            })?;
            drop_ended(&mut index);
            self.records(old, head, |record: Record| -> std::result::Result<(), NotReplaced> {
                if index.get(record.key).is_some_and(|place| place.at == record.at) {
                    out.write_all(record.raw).map_err(failed)?;
                    end += record.raw.len() as u64;
                    count += 1;
                }
                Ok(())
            })?;
            out.flush().map_err(failed)?;
        }
        finish_new(&file, seq, end, Whole::of(count, seq, end)).map_err(failed)
    }

    /// Goes through the records in the file, and then through those that wait, as if they stood
    /// there already.
    fn records<E: From<Trouble>>(
        &self,
        file: &File,
        head: Head,
        mut visit: impl FnMut(Record) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        replay(file, &self.path, (LOG, head.end), 0, &mut visit)?;
        let mut rest = &self.waiting[..];
        while let Some(start) = rest.first_chunk() {
            let (raw, after) = rest.split_at(record_len(start).expect("it was made here"));
            let at = head.end + (self.waiting.len() - rest.len()) as u64;
            visit(decode_record(raw, at).expect("it was made here"))?;
            rest = after;
        }
        Ok(())
    }
}

/// Gives a new file the access rights and the owner of the old one. Whoever could use the store has
/// to be able to go on. Someone who has asked for the new file gets it even if the owner has to
/// change.
pub fn same_rights(old: &File, new: &File, keep_owner: bool) -> io::Result<()> {
    let (before, mine) = (old.metadata()?, new.metadata()?);
    if (mine.uid(), mine.gid()) != (before.uid(), before.gid()) {
        let given = fchown(new, Some(before.uid()), Some(before.gid()));
        if keep_owner {
            given?;
        }
    }
    new.set_permissions(before.permissions())
}

/// Copies the log up to `end` into a new file, and checks it again on the way.
pub fn copy_log(from: &File, path: &Path, new: &File, new_path: &Path, end: u64) -> Result<()> {
    let failed = |e| failed("write", new_path)(e);
    let mut out = BufWriter::with_capacity(1 << 18, new);
    out.seek(SeekFrom::Start(LOG)).map_err(failed)?;
    replay(from, path, (LOG, end), 0, |record| out.write_all(record.raw).map_err(failed))?;
    out.flush().map_err(failed)
}

/// Writes the heads of a new file whose log is there already, and brings all of it to the disk.
pub fn finish_new(file: &File, seq: u64, end: u64, whole: Whole) -> io::Result<()> {
    for round in 0..2 {
        Head { round, seq, end, whole: Some(whole) }.write(file, MAGIC)?;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_come_back_as_they_were() {
        let forever = |bytes| Some(Value { bytes, ends: None });
        let for_a_while = |bytes| Some(Value { bytes, ends: Some(Moment(1 << 50)) });
        for (key, value) in [
            (&b"k"[..], forever(&b""[..])),
            (b"\0\xff\n", forever(b"v v")),
            (b"k", None),
            (b"k", for_a_while(b"")),
            (b"kk", for_a_while(b"v v")),
        ] {
            for goes_on in [false, true] {
                let mut raw = Vec::new();
                encode_record(&mut raw, 7, key, value, goes_on);
                assert_eq!(record_len(raw[..RECORD].try_into().unwrap()), Some(raw.len()));
                let record = decode_record(&raw, 0).unwrap();
                assert_eq!((record.seq, record.key, record.value), (7, key, value));
                assert_eq!(record.goes_on, goes_on);
            }
        }
    }

    #[test]
    fn a_key_is_gone_from_the_moment_it_ends() {
        let ends = Moment(5).plus_seconds(2);
        assert_eq!(ends, Moment(2_000_005));
        assert!(is_there(Some(ends), Moment(2_000_004)));
        assert!(!is_there(Some(ends), ends));
        assert!(is_there(None, Moment(u64::MAX)));
    }

    #[test]
    fn needed_is_what_the_newest_records_take() {
        let mut needed = Needed::default();
        let value = |ends: Option<u64>| Some(Value { bytes: b"", ends: ends.map(Moment) });
        needed.note(b"a", 100, value(None));
        needed.note(b"b", 10, value(Some(5)));
        needed.note(b"c", 1, value(Some(7)));
        assert_eq!(needed.bytes, 111);
        needed.note(b"a", 200, value(Some(5)));
        needed.note(b"b", 20, value(None));
        needed.note(b"d", 1000, None);
        assert_eq!(needed.bytes, 221);
        needed.drop_ended(Moment(5));
        assert_eq!(needed.bytes, 21);
        needed.note(b"a", 1000, None);
        needed.note(b"b", 1000, None);
        assert_eq!(needed.bytes, 1);
        needed.drop_ended(Moment(7));
        assert_eq!(needed.bytes, 0);
    }

    #[test]
    fn only_neighbouring_heads_fit() {
        let head = |round| Head { round, seq: round, end: LOG + round, whole: None };
        assert_eq!(newest(head(4), head(5)), Some(head(5)));
        assert_eq!(newest(head(6), head(5)), Some(head(6)));
        assert_eq!(newest(head(4), head(7)), None);
        assert_eq!(Head::decode(&head(5).encode(MAGIC), MAGIC, 1), Some(head(5)));
        assert_eq!(Head::decode(&head(5).encode(MAGIC), MAGIC, 0), None);
    }
}
