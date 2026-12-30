//! What the files have in common: two heads and a log behind them.
//!
//! `store` keeps an ordinary store this way and says what the parts mean. `journal` does the same
//! for a node, with another mark at the front and other things in the records.

use std::fmt::Display;
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crc::crc64;

pub const MAX_KEY: usize = 1024;
pub const MAX_VALUE: usize = 1_000_000;
/// A node keeps the key and a few bytes more together with the value.
pub const MAX_DATA: usize = MAX_VALUE + MAX_KEY + 64;

/// What the first bytes of a head say.
pub type Magic = [u8; 16];
pub const HEAD: usize = 4096;
pub const LOG: u64 = 2 * HEAD as u64;
pub const RECORD: usize = 22;
pub const DELETED: u32 = u32::MAX;
pub const ENDS: u32 = 1 << 31;
pub const GOES_ON: u16 = 1 << 15;

/// What is wrong with the store, in words for people.
#[derive(Debug)]
pub struct Trouble(pub String);

pub type Result<T> = std::result::Result<T, Trouble>;

pub fn failed<'a>(what: &'a str, path: &'a Path) -> impl Fn(io::Error) -> Trouble + 'a {
    move |e| Trouble(format!("cannot {what} {}: {e}", path.display()))
}

pub fn damaged(path: &Path, why: impl Display) -> Trouble {
    Trouble(format!("{} is damaged: {why}", path.display()))
}

/// A moment by the clock of the system, in microseconds since 1970.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub u64);

impl Moment {
    pub fn now() -> Moment {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Moment(since.as_micros() as u64)
    }

    pub fn plus_seconds(self, seconds: u64) -> Moment {
        Moment(self.0.saturating_add(seconds.saturating_mul(1_000_000)))
    }
}

/// What a write stores under a key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value<'a> {
    pub bytes: &'a [u8],
    /// From this moment on the key is gone.
    pub ends: Option<Moment>,
}

// ---------------------------------------------------------------- heads

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    /// Counts the heads written to this file. Its last bit says which of the two places it is in.
    pub round: u64,
    /// The number of the last write.
    pub seq: u64,
    /// Where the log ends.
    pub end: u64,
    /// Only a store says this. See `Whole`.
    pub whole: Option<Whole>,
}

/// What `compact` left out was replaced by some later write, but not later than `seq`. So together
/// with all records before `end`, those behind it say exactly what there was after each write from
/// `seq` on. If nothing was left out, it is number 0 and the start of the log.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Whole {
    pub seq: u64,
    pub end: u64,
}

impl Whole {
    /// For a file that holds so many records and has been checked up to this write.
    pub fn of(count: u64, seq: u64, end: u64) -> Whole {
        if count == seq { Whole { seq: 0, end: LOG } } else { Whole { seq, end } }
    }
}

impl Head {
    pub fn encode(&self, magic: &Magic) -> [u8; HEAD] {
        let mut b = [0; HEAD];
        b[..16].copy_from_slice(magic);
        b[16..24].copy_from_slice(&self.round.to_le_bytes());
        b[24..32].copy_from_slice(&self.seq.to_le_bytes());
        b[32..40].copy_from_slice(&self.end.to_le_bytes());
        if let Some(Whole { seq, end }) = self.whole {
            b[40..48].copy_from_slice(&seq.to_le_bytes());
            b[48..56].copy_from_slice(&end.to_le_bytes());
        }
        let crc = crc64(&b[..HEAD - 8]);
        b[HEAD - 8..].copy_from_slice(&crc.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8; HEAD], magic: &Magic, place: u64) -> Option<Head> {
        let head = Head {
            round: u64_at(b, 16),
            seq: u64_at(b, 24),
            end: u64_at(b, 32),
            // Earlier versions left zeros here.
            whole: Some(Whole { seq: u64_at(b, 40), end: u64_at(b, 48) }).filter(|w| w.end >= LOG),
        };
        let good = b[..16] == *magic
            && u64_at(b, HEAD - 8) == crc64(&b[..HEAD - 8])
            && head.round % 2 == place
            && head.end >= LOG;
        good.then_some(head)
    }

    pub fn write(&self, file: &File, magic: &Magic) -> io::Result<()> {
        file.write_all_at(&self.encode(magic), self.round % 2 * HEAD as u64)
    }
}

pub fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

pub fn read_heads(file: &File, path: &Path, magic: &Magic) -> Result<[Option<Head>; 2]> {
    let mut heads = [None; 2];
    for (place, head) in heads.iter_mut().enumerate() {
        let mut b = [0; HEAD];
        match file.read_exact_at(&mut b, (place * HEAD) as u64) {
            Ok(()) => *head = Head::decode(&b, magic, place as u64),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                return Err(damaged(path, "it is too short"))
            }
            Err(e) => return Err(failed("read", path)(e)),
        }
    }
    Ok(heads)
}

/// The newer of two whole heads.
pub fn newest(a: Head, b: Head) -> Option<Head> {
    let (old, new) = if a.round < b.round { (a, b) } else { (b, a) };
    (old.round + 1 == new.round && old.seq <= new.seq && old.end <= new.end).then_some(new)
}

// ---------------------------------------------------------------- records

pub struct Record<'a> {
    pub at: u64,
    pub seq: u64,
    pub key: &'a [u8],
    /// None: the key was taken away.
    pub value: Option<Value<'a>>,
    /// The next record belongs to this one. After `compact` this says nothing any more.
    pub goes_on: bool,
    pub raw: &'a [u8],
}

pub fn encode_record(out: &mut Vec<u8>, seq: u64, key: &[u8], value: Option<Value>, goes_on: bool) {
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
pub fn record_len(start: &[u8; RECORD]) -> Option<usize> {
    let key = (u16::from_le_bytes([start[16], start[17]]) & !GOES_ON) as usize;
    let (ends, value) = match u32::from_le_bytes(start[18..22].try_into().unwrap()) {
        DELETED => (0, 0),
        n if n & ENDS != 0 => (8, (n & !ENDS) as usize),
        n => (0, n as usize),
    };
    ((1..=MAX_KEY).contains(&key) && value <= MAX_DATA).then_some(RECORD + ends + key + value)
}

/// Takes a whole record apart. Its length has been checked with `record_len`.
pub fn decode_record(raw: &[u8], at: u64) -> Option<Record<'_>> {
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
pub fn replay<E: From<Trouble>>(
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

pub struct State {
    pub head: Head,
    /// The newest head is missing. `head` is what it has to say.
    pub rebuilt: bool,
}

/// Finds out how far the log goes, and reads and checks all of it.
pub fn check(
    file: &File,
    path: &Path,
    magic: &Magic,
    mut visit: impl FnMut(Record) -> Result<()>,
) -> Result<State> {
    let heads = read_heads(file, path, magic)?;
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
    let head = Head { round: head.round + 1, seq, end: len, whole: head.whole };
    Ok(State { head, rebuilt })
}

// ---------------------------------------------------------------- the folder

/// Opens the folder, so that it can be locked and synced. None if there is no such folder.
pub fn open_dir(dir: &Path) -> Result<Option<File>> {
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

/// Makes sure that the folder itself is still there after a power failure. It and the folders above
/// it may be new, also from an earlier run that was killed.
pub fn sync_parents(dir: &Path) -> Result<()> {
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
