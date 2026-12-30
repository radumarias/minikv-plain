//! The store: one file, `minikv.db`, with two heads and a log behind them.
//!
//! ```text
//! 0      head 0   4096 bytes: magic, round, seq, end, zeros, crc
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
//! `minikv.made` is empty. It is made once the first `minikv.db` is safely there, so a store whose
//! file got lost isn't taken for a new one.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{fchown, FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crc::crc64;

pub const MAX_KEY: usize = 1024;
pub const MAX_VALUE: usize = 1_000_000;

const DB: &str = "minikv.db";
const NEW: &str = "minikv.db.new";
const MADE: &str = "minikv.made";

const MAGIC: &[u8; 16] = b"minikv store 1\n\0";
const HEAD: usize = 4096;
const LOG: u64 = 2 * HEAD as u64;
const RECORD: usize = 22;
/// A log that isn't longer than this is never made small without being asked.
const ROOM: u64 = 1_000_000;
const DELETED: u32 = u32::MAX;
const ENDS: u32 = 1 << 31;
const GOES_ON: u16 = 1 << 15;

/// What is wrong with the store, in words for people.
#[derive(Debug)]
pub struct Trouble(pub String);

type Result<T> = std::result::Result<T, Trouble>;

fn failed<'a>(what: &'a str, path: &'a Path) -> impl Fn(io::Error) -> Trouble + 'a {
    move |e| Trouble(format!("cannot {what} {}: {e}", path.display()))
}

fn damaged(path: &Path, why: impl Display) -> Trouble {
    Trouble(format!("{} is damaged: {why}", path.display()))
}

/// A moment by the clock of the system, in microseconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
struct Moment(u64);

impl Moment {
    fn now() -> Moment {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Moment(since.as_micros() as u64)
    }

    fn plus_seconds(self, seconds: u64) -> Moment {
        Moment(self.0.saturating_add(seconds.saturating_mul(1_000_000)))
    }
}

/// What a write stores under a key.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Value<'a> {
    bytes: &'a [u8],
    /// From this moment on the key is gone.
    ends: Option<Moment>,
}

/// How long the log may get before a write makes it small, if this much of it is still needed.
fn limit(needed: u64) -> u64 {
    2 * needed + ROOM
}

// ---------------------------------------------------------------- heads

#[derive(Clone, Copy, Debug, PartialEq)]
struct Head {
    /// Counts the heads written to this file. Its last bit says which of the two places it is in.
    round: u64,
    /// The number of the last write.
    seq: u64,
    /// Where the log ends.
    end: u64,
}

impl Head {
    fn encode(&self) -> [u8; HEAD] {
        let mut b = [0; HEAD];
        b[..16].copy_from_slice(MAGIC);
        b[16..24].copy_from_slice(&self.round.to_le_bytes());
        b[24..32].copy_from_slice(&self.seq.to_le_bytes());
        b[32..40].copy_from_slice(&self.end.to_le_bytes());
        let crc = crc64(&b[..HEAD - 8]);
        b[HEAD - 8..].copy_from_slice(&crc.to_le_bytes());
        b
    }

    fn decode(b: &[u8; HEAD], place: u64) -> Option<Head> {
        let head = Head {
            round: u64_at(b, 16),
            seq: u64_at(b, 24),
            end: u64_at(b, 32),
        };
        let good = b[..16] == *MAGIC
            && u64_at(b, HEAD - 8) == crc64(&b[..HEAD - 8])
            && head.round % 2 == place
            && head.end >= LOG;
        good.then_some(head)
    }

    fn write(&self, file: &File) -> io::Result<()> {
        file.write_all_at(&self.encode(), self.round % 2 * HEAD as u64)
    }
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn read_heads(file: &File, path: &Path) -> Result<[Option<Head>; 2]> {
    let mut heads = [None; 2];
    for (place, head) in heads.iter_mut().enumerate() {
        let mut b = [0; HEAD];
        match file.read_exact_at(&mut b, (place * HEAD) as u64) {
            Ok(()) => *head = Head::decode(&b, place as u64),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                return Err(damaged(path, "it is too short"))
            }
            Err(e) => return Err(failed("read", path)(e)),
        }
    }
    Ok(heads)
}

/// The newer of two whole heads.
fn newest(a: Head, b: Head) -> Option<Head> {
    let (old, new) = if a.round < b.round { (a, b) } else { (b, a) };
    (old.round + 1 == new.round && old.seq <= new.seq && old.end <= new.end).then_some(new)
}

// ---------------------------------------------------------------- records

struct Record<'a> {
    at: u64,
    seq: u64,
    key: &'a [u8],
    /// None: the key was taken away.
    value: Option<Value<'a>>,
    /// The next record belongs to this one. After `compact` this says nothing any more.
    goes_on: bool,
    raw: &'a [u8],
}

fn encode_record(out: &mut Vec<u8>, seq: u64, key: &[u8], value: Option<Value>, goes_on: bool) {
    let start = out.len();
    out.extend([0; 8]);
    out.extend(seq.to_le_bytes());
    out.extend((key.len() as u16 | if goes_on { GOES_ON } else { 0 }).to_le_bytes());
    let ends = value.and_then(|v| v.ends);
    let flag = if ends.is_some() { ENDS } else { 0 };
    out.extend(value.map_or(DELETED, |v| v.bytes.len() as u32 | flag).to_le_bytes());
    if let Some(Moment(at)) = ends {
        out.extend(at.to_le_bytes());
    }
    out.extend(key);
    out.extend(value.map_or(&[][..], |v| v.bytes));
    let crc = crc64(&out[start + 8..]);
    out[start..start + 8].copy_from_slice(&crc.to_le_bytes());
}

/// The length of the whole record, if its first bytes can be true.
fn record_len(start: &[u8; RECORD]) -> Option<usize> {
    let key = (u16::from_le_bytes([start[16], start[17]]) & !GOES_ON) as usize;
    let (ends, value) = match u32::from_le_bytes(start[18..22].try_into().unwrap()) {
        DELETED => (0, 0),
        n if n & ENDS != 0 => (8, (n & !ENDS) as usize),
        n => (0, n as usize),
    };
    ((1..=MAX_KEY).contains(&key) && value <= MAX_VALUE).then_some(RECORD + ends + key + value)
}

/// Takes a whole record apart. Its length has been checked with `record_len`.
fn decode_record(raw: &[u8], at: u64) -> Option<Record<'_>> {
    if u64_at(raw, 0) != crc64(&raw[8..]) {
        return None;
    }
    let key_len = u16::from_le_bytes([raw[16], raw[17]]);
    let value_len = u32::from_le_bytes(raw[18..22].try_into().unwrap());
    let deleted = value_len == DELETED;
    let ends = (!deleted && value_len & ENDS != 0).then(|| Moment(u64_at(raw, RECORD)));
    let key_at = if ends.is_some() { RECORD + 8 } else { RECORD };
    let (key, bytes) = raw[key_at..].split_at((key_len & !GOES_ON) as usize);
    Some(Record {
        at,
        seq: u64_at(raw, 8),
        key,
        value: (!deleted).then_some(Value { bytes, ends }),
        goes_on: key_len & GOES_ON != 0,
        raw,
    })
}

/// Reads and checks every record between two places in the log. Returns the last number in it.
fn replay<E: From<Trouble>>(
    file: &File,
    path: &Path,
    (from, to): (u64, u64),
    mut last: u64,
    mut visit: impl FnMut(Record) -> std::result::Result<(), E>,
) -> std::result::Result<u64, E> {
    let mut input = BufReader::with_capacity(1 << 18, file);
    input.seek(SeekFrom::Start(from)).map_err(failed("read", path))?;
    let bad = |at: u64| damaged(path, format!("the record at byte {at} is not what was written"));
    let mut raw = Vec::new();
    let mut at = from;
    while at < to {
        let mut start = [0; RECORD];
        if to - at < RECORD as u64 {
            return Err(bad(at).into());
        }
        input.read_exact(&mut start).map_err(failed("read", path))?;
        let len = record_len(&start).ok_or_else(|| bad(at))?;
        if to - at < len as u64 {
            return Err(bad(at).into());
        }
        raw.clear();
        raw.extend(start);
        raw.resize(len, 0);
        input.read_exact(&mut raw[RECORD..]).map_err(failed("read", path))?;
        let record = decode_record(&raw, at).ok_or_else(|| bad(at))?;
        if record.seq <= last {
            return Err(bad(at).into());
        }
        last = record.seq;
        visit(record)?;
        at += len as u64;
    }
    Ok(last)
}

struct State {
    head: Head,
    /// The newest head is missing. `head` is what it has to say.
    rebuilt: bool,
}

/// Finds out how far the log goes, and reads and checks all of it.
fn check(file: &File, path: &Path, mut visit: impl FnMut(Record) -> Result<()>) -> Result<State> {
    let heads = read_heads(file, path)?;
    let len = file.metadata().map_err(failed("read", path))?.len();
    let (head, rebuilt) = match heads {
        [Some(a), Some(b)] => {
            let head = newest(a, b).ok_or_else(|| damaged(path, "its two heads don't fit"))?;
            (head, false)
        }
        [Some(head), None] | [None, Some(head)] => (head, true),
        [None, None] => {
            return Err(damaged(path, "it doesn't start like a store of this version"))
        }
    };
    if len < head.end {
        let missing = head.end - len;
        return Err(damaged(path, format!("the last {missing} bytes are missing")));
    }
    let last = replay(file, path, (LOG, head.end), 0, &mut visit)?;
    if last > head.seq {
        return Err(damaged(path, "a record is newer than the head"));
    }
    if !rebuilt {
        return Ok(State { head, rebuilt });
    }
    let (mut seq, mut goes_on) = (head.seq, false);
    let lost = |_| damaged(path, "one of its heads can't be read");
    replay(file, path, (head.end, len), head.seq, |record| {
        seq += 1;
        if record.seq != seq {
            return Err(Trouble(String::new()));
        }
        goes_on = record.goes_on;
        visit(record)
    })
    .map_err(lost)?;
    if seq == head.seq || goes_on {
        return Err(lost(Trouble(String::new())));
    }
    let head = Head { round: head.round + 1, seq, end: len };
    Ok(State { head, rebuilt })
}

// ---------------------------------------------------------------- the folder

/// Opens the folder, so that it can be locked and synced. None if there is no such folder.
fn open_dir(dir: &Path) -> Result<Option<File>> {
    let file = match File::open(dir) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed("open", dir)(e)),
    };
    if !file.metadata().map_err(failed("read", dir))?.is_dir() {
        return Err(Trouble(format!("{} is not a folder", dir.display())));
    }
    Ok(Some(file))
}

/// Opens the file of the store. None if this is a folder without a store.
fn open_db(dir: &Path, options: &OpenOptions) -> Result<Option<File>> {
    let (db, made) = (dir.join(DB), dir.join(MADE));
    match options.open(&db) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if made.try_exists().map_err(failed("read", &made))? {
                return Err(Trouble(format!("{} is missing", db.display())));
            }
            Ok(None)
        }
        Err(e) => Err(failed("open", &db)(e)),
    }
}

/// Makes sure that the folder itself is still there after a power failure. It and the folders above
/// it may be new, also from an earlier run that was killed.
fn sync_parents(dir: &Path) -> Result<()> {
    let dir = dir.canonicalize().map_err(failed("find", dir))?;
    let device = |p: &Path| p.metadata().map(|m| m.dev()).map_err(failed("read", p));
    let here = device(&dir)?;
    for parent in dir.ancestors().skip(1) {
        if device(parent)? != here {
            break;
        }
        match File::open(parent) {
            Ok(file) => file.sync_all().map_err(failed("sync", parent))?,
            // A folder that this user can't read is one that was there before.
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {}
            Err(e) => return Err(failed("open", parent)(e)),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- reading

/// Opens the store for reading, and checks all of it. The lock is gone when this returns, so
/// nobody has to wait for a reader whose output nobody takes.
fn read_store(dir: &Path, visit: impl FnMut(Record) -> Result<()>) -> Result<Option<File>> {
    let Some(lock) = open_dir(dir)? else {
        return Ok(None);
    };
    lock.lock_shared().map_err(failed("lock", dir))?;
    let Some(file) = open_db(dir, OpenOptions::new().read(true))? else {
        return Ok(None);
    };
    check(&file, &dir.join(DB), visit)?;
    Ok(Some(file))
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

/// A key that has ended stays in here until `drop_ended`, in place of what it had before.
type Index = BTreeMap<Vec<u8>, Place>;

fn note(index: &mut Index, record: &Record) {
    let Some(value) = record.value else {
        index.remove(record.key);
        return;
    };
    let place = Place { at: record.at, len: record.raw.len(), ends: value.ends };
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
    Ok(Scan { path: dir.join(DB), file, index })
}

impl Scan {
    pub fn each<E: From<Trouble>>(
        &self,
        mut visit: impl FnMut(&[u8], &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut raw = Vec::new();
        for (key, &Place { at, len, .. }) in &self.index {
            raw.resize(len, 0);
            file.read_exact_at(&mut raw, at).map_err(failed("read", &self.path))?;
            // It was right a moment ago. A disk that fails can give something else now.
            match decode_record(&raw, at) {
                Some(Record { key: k, value: Some(value), .. }) if k == key => {
                    visit(key, value.bytes)?
                }
                _ => return Err(damaged(&self.path, format!("the record at byte {at}")).into()),
            }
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
    /// Records that aren't in the file yet, and the number of the last one.
    waiting: Vec<u8>,
    seq: u64,
    /// How much is needed of the log and of `waiting`.
    needed: Needed,
    /// These two take long, so in a long `load` they aren't done for each write, but only when the
    /// log has got this long: to find keys that have ended, and to try again to make a new file.
    look_at: u64,
    try_at: u64,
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
        let mut writer = Writer {
            dir: dir.to_path_buf(),
            path: dir.join(DB),
            lock: None,
            open: None,
            waiting: Vec::new(),
            seq: 0,
            needed: Needed::default(),
            look_at: 0,
            try_at: 0,
        };
        writer.begin()?;
        writer.lock = None;
        Ok(writer)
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
            && match read_heads(file, &self.path)? {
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
        let State { head, rebuilt } = {
            self.needed = Needed::default();
            (self.look_at, self.try_at) = (0, 0);
            check(&file, &self.path, |record| {
                self.needed.note(record.key, record.raw.len(), record.value);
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
        head.write(&file).map_err(failed("write", &self.path))?;
        if rebuilt {
            file.sync_data().map_err(failed("sync", &self.path))?;
        }
        self.open = Some((file, head));
        Ok(())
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
            };
            file.write_all_at(&self.waiting, head.end)
                .and_then(|()| file.sync_data())
                .and_then(|()| next.write(file))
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
        let mut end = LOG;
        if let Some((old, head)) = old {
            let before = old.metadata().map_err(failed)?;
            let mine = file.metadata().map_err(failed)?;
            if (mine.uid(), mine.gid()) != (before.uid(), before.gid()) {
                // Whoever could use the store has to be able to go on. Someone who asked for
                // `compact` gets it anyway.
                let given = fchown(&file, Some(before.uid()), Some(before.gid()));
                if keep_owner {
                    given.map_err(failed)?;
                }
            }
            file.set_permissions(before.permissions()).map_err(failed)?;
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
                }
                Ok(())
            })?;
            out.flush().map_err(failed)?;
        }
        for round in 0..2 {
            Head { round, seq, end }.write(&file).map_err(failed)?;
        }
        file.sync_all().map_err(failed)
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
        let head = |round| Head { round, seq: round, end: LOG + round };
        assert_eq!(newest(head(4), head(5)), Some(head(5)));
        assert_eq!(newest(head(6), head(5)), Some(head(6)));
        assert_eq!(newest(head(4), head(7)), None);
        assert_eq!(Head::decode(&head(5).encode(), 1), Some(head(5)));
        assert_eq!(Head::decode(&head(5).encode(), 0), None);
    }
}
