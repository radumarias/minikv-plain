//! What a node keeps in its folder: one file, `node.db`, built like that of a store (see `store`),
//! with another mark at the front.
//!
//! Each record is something that the node has to remember (see `raft::Record`), in the order in which
//! it came. What it knows is what all of them say, one after the other. Nothing is ever taken back:
//! an entry that replaces others just comes later. So everything that `store` says about damage and
//! power failures holds here too, also for votes. The first record says which node of how many this
//! is. The file only grows for now.
//!
//! In a record, the key holds what kind it is and its numbers, and the value the change itself.
//!
//! `node.made` is what `minikv.made` is for a store. While a node runs, it has a lock on `node.db`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::log::{
    self, check, damaged, decode_record, encode_record, failed, open_dir, sync_parents, Head, Magic,
    Moment, Result, Trouble, LOG, RECORD,
};
use crate::raft::{Entry, Record};
use crate::store;
use crate::wire::{decode_data, put_len, put_numbers, Bytes, Data};

pub const DB: &str = "node.db";
const NEW: &str = "node.db.new";
const MADE: &str = "node.made";
const MAGIC: &Magic = b"minikv node 1\n\0\0";

/// How long to wait for a node that is just ending.
const LOCK_WAIT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------- records

const GROUP: u8 = 1;
const BORN: u8 = 2;
const KNOWN: u8 = 3;
const VOTE: u8 = 4;
const ENTRY: u8 = 5;
const COMMIT: u8 = 6;

/// The length of the key of an entry: what kind it is, and four numbers.
const ENTRY_KEY: usize = 1 + 4 * 8;

/// The key and the value of a record.
fn encode(record: &Record) -> (Vec<u8>, &[u8]) {
    let mut key = Vec::new();
    let mut value = &[][..];
    match record {
        Record::Born { term, spent, floor } => {
            key.extend([BORN, *spent as u8]);
            put_numbers(&mut key, &[*term, floor.0, floor.1]);
        }
        Record::Known(bits) => key.extend([KNOWN, *bits]),
        Record::Vote { term, vote } => {
            key.extend([VOTE, vote.is_some() as u8, vote.unwrap_or(0)]);
            put_numbers(&mut key, &[*term]);
        }
        Record::Entry { index, commit, entry } => {
            key.push(ENTRY);
            put_numbers(&mut key, &[*index, *commit, entry.term, entry.n]);
            value = &entry.data;
        }
        Record::Commit(commit) => {
            key.push(COMMIT);
            put_numbers(&mut key, &[*commit]);
        }
    }
    (key, value)
}

fn decode(key: &[u8], value: &[u8]) -> Option<Record> {
    let mut b = Bytes(key);
    let record = match b.u8()? {
        BORN => Record::Born { spent: b.bool()?, term: b.u64()?, floor: b.last()? },
        KNOWN => Record::Known(b.u8()?),
        VOTE => {
            let (there, vote) = (b.bool()?, b.u8()?);
            Record::Vote { term: b.u64()?, vote: there.then_some(vote) }
        }
        ENTRY => {
            let (index, commit, term, n) = (b.u64()?, b.u64()?, b.u64()?, b.u64()?);
            let good = value.is_empty() || decode_data(value).is_some();
            let entry = good.then(|| Entry { term, n, data: value.to_vec() })?;
            Record::Entry { index, commit, entry }
        }
        COMMIT => Record::Commit(b.u64()?),
        _ => return None,
    };
    b.0.is_empty().then_some(record)
}

// ---------------------------------------------------------------- what is in it

/// Where the record of an entry is in the file.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub index: u64,
    at: u64,
    len: u32,
}

/// The length of the record of an entry.
pub fn entry_len(data: usize) -> usize {
    RECORD + ENTRY_KEY + data
}

/// Where the value of a key is, and when the key ends.
#[derive(Clone, Copy)]
struct Value {
    index: u64,
    ends: Option<Moment>,
}

impl Value {
    fn is_there(&self, now: Moment) -> bool {
        self.ends.is_none_or(|ends| now < ends)
    }
}

/// What an entry does, as far as it has to be known in memory.
#[derive(Default)]
struct Effect {
    /// The key that it changes, and whether that has a value then.
    key: Option<(Vec<u8>, Option<Value>)>,
    time: Option<Moment>,
}

impl Effect {
    fn of(index: u64, data: &[u8]) -> Effect {
        match decode_data(data) {
            Some((Data::Put { key, ends, .. }, time)) => {
                Effect { key: Some((key.to_vec(), Some(Value { index, ends }))), time }
            }
            Some((Data::Del { key }, time)) => Effect { key: Some((key.to_vec(), None)), time },
            Some((Data::Time, time)) => Effect { key: None, time },
            None => Effect::default(),
        }
    }

    fn value(&self) -> Option<Value> {
        self.key.as_ref().and_then(|(_, value)| *value)
    }
}

/// How many keys that have ended are thrown away at once, so that it never takes long.
const CLEAN_AT_ONCE: usize = 1000;

/// Where the entries are, and which keys there are after those that count.
#[derive(Default)]
pub struct Contents {
    places: Vec<(u64, u32)>,
    /// So many entries count, and `keys` has the last value of each key among them. So late it was
    /// in the group then. A key that has ended by that time is gone, even if it is still in here.
    counted: u64,
    time: Moment,
    keys: BTreeMap<Vec<u8>, Value>,
    /// What the entries behind will do.
    waiting: VecDeque<Effect>,
    /// The keys that end, those behind too: when, and which entry says so.
    ends: BTreeMap<(Moment, u64), Vec<u8>>,
}

impl Contents {
    /// `Raft` has checked that the record fits.
    pub fn note(&mut self, record: &Record, at: u64, len: usize) {
        match record {
            Record::Entry { index, commit, entry } => {
                self.places.truncate(*index as usize - 1);
                for old in self.waiting.drain((*index - 1 - self.counted) as usize..) {
                    forget(&mut self.ends, old.value());
                }
                self.places.push((at, len as u32));
                let effect = Effect::of(*index, &entry.data);
                if let Some((key, Some(Value { index, ends: Some(ends) }))) = &effect.key {
                    self.ends.insert((*ends, *index), key.clone());
                }
                self.waiting.push_back(effect);
                self.count(*commit);
            }
            Record::Commit(commit) => self.count(*commit),
            _ => {}
        }
    }

    pub fn count(&mut self, commit: u64) {
        while self.counted < commit {
            let Some(Effect { key, time }) = self.waiting.pop_front() else { break };
            self.counted += 1;
            self.time = self.time.max(time.unwrap_or_default());
            let Some((key, value)) = key else { continue };
            let old = match value {
                Some(value) => self.keys.insert(key, value),
                None => self.keys.remove(&key),
            };
            forget(&mut self.ends, old);
        }
        for _ in 0..CLEAN_AT_ONCE {
            let Some(first) = self.ends.first_entry() else { return };
            if first.key().0 > self.time {
                return;
            }
            let ((_, index), key) = first.remove_entry();
            if self.keys.get(&key).is_some_and(|value| value.index == index) {
                self.keys.remove(&key);
            }
        }
    }

    /// Where the value of a key is, after all entries that count.
    pub fn find(&self, key: &[u8]) -> Option<Place> {
        let value = self.keys.get(key).filter(|value| value.is_there(self.time))?;
        Some(self.place(value.index))
    }

    /// Whether a key ends after the first moment and not after the second one. Those that only an
    /// entry behind has replaced are among them.
    pub fn any_ends(&self, after: Moment, upto: Moment) -> bool {
        after < upto && self.ends.range((after, u64::MAX)..=(upto, u64::MAX)).next().is_some()
    }

    pub fn newest(&self) -> Newest<'_> {
        let behind = self.waiting.iter().filter_map(|effect| effect.key.as_ref());
        Newest { contents: self, behind: behind.map(|(key, value)| (&key[..], *value)).collect() }
    }

    fn place(&self, index: u64) -> Place {
        let (at, len) = self.places[index as usize - 1];
        Place { index, at, len }
    }
}

fn forget(ends: &mut BTreeMap<(Moment, u64), Vec<u8>>, value: Option<Value>) {
    if let Some(Value { index, ends: Some(at) }) = value {
        ends.remove(&(at, index));
    }
}

/// What the keys have after all entries, those that don't count yet too.
pub struct Newest<'a> {
    contents: &'a Contents,
    /// What the ones behind do to their keys.
    behind: HashMap<&'a [u8], Option<Value>>,
}

impl Newest<'_> {
    /// Where the value is, if a key can have this one. `now` is how late it is after all entries.
    /// So nobody has to read a long value to see that a short one is another.
    pub fn find(&self, key: &[u8], value: &[u8], now: Moment) -> Option<Place> {
        let found = self.behind.get(key).copied();
        let found = found.unwrap_or_else(|| self.contents.keys.get(key).copied());
        let found = found.filter(|found| found.is_there(now))?;
        let place = self.contents.place(found.index);
        let len = entry_len(put_len(key, value, found.ends.is_some()));
        (place.len as usize == len).then_some(place)
    }
}

/// A file from which entries can be read, also by several threads.
#[derive(Clone)]
pub struct Reader {
    path: PathBuf,
    file: Arc<File>,
}

impl Reader {
    fn entry(&self, place: Place) -> Result<Entry> {
        let mut raw = vec![0; place.len as usize];
        self.file.read_exact_at(&mut raw, place.at).map_err(failed("read", &self.path))?;
        // It was right when it was written. A disk that fails can give something else now.
        let record = decode_record(&raw, place.at);
        match record.and_then(|r| decode(r.key, r.value?.bytes)) {
            Some(Record::Entry { index, entry, .. }) if index == place.index => Ok(entry),
            _ => Err(damaged(&self.path, format!("the record at byte {}", place.at))),
        }
    }

    pub fn value(&self, place: Place) -> Result<Vec<u8>> {
        let mut data = self.entry(place)?.data;
        let value = match decode_data(&data) {
            Some((Data::Put { value, .. }, _)) => value.len(),
            _ => 0,
        };
        Ok(data.split_off(data.len() - value))
    }
}

/// Reads and checks the whole file.
fn read(
    reader: &Reader,
    group: &mut Option<(u8, u8)>,
    mut remember: impl FnMut(&Record) -> std::result::Result<(), &'static str>,
) -> Result<(log::State, Contents)> {
    let mut contents = Contents::default();
    let path = &reader.path;
    let state = check(&reader.file, path, MAGIC, |raw| {
        let bad = |why| damaged(path, format!("the record at byte {}: {why}", raw.at));
        let strange = || bad("it isn't one of a node");
        let value = raw.value.ok_or_else(strange)?.bytes;
        if group.is_none() {
            let [GROUP, me, n] = *raw.key else { return Err(strange()) };
            *group = Some((me, n));
            return Ok(());
        }
        let record = decode(raw.key, value).ok_or_else(strange)?;
        remember(&record).map_err(bad)?;
        contents.note(&record, raw.at, raw.raw.len());
        Ok(())
    })?;
    if group.is_none() {
        return Err(damaged(path, "it doesn't say which node it belongs to"));
    }
    Ok((state, contents))
}

// ---------------------------------------------------------------- the folder

/// Whether the folder belongs to a node.
pub fn is_node(dir: &Path) -> Result<bool> {
    let there = |name| {
        let path = dir.join(name);
        path.try_exists().map_err(failed("read", &path))
    };
    match dir.metadata() {
        Ok(meta) if meta.is_dir() => Ok(there(DB)? || there(MADE)?),
        // Whoever uses the folder finds out what is wrong.
        _ => Ok(false),
    }
}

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

/// What a node that is stopped knows.
pub struct Stopped {
    reader: Reader,
    contents: Contents,
}

pub fn read_stopped(dir: &Path) -> Result<Stopped> {
    let path = dir.join(DB);
    let file = open_db(dir, OpenOptions::new().read(true))?
        .ok_or_else(|| Trouble(format!("{} is gone", path.display())))?;
    match file.try_lock_shared() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            let why = "is in use by a node that runs. Ask it over the network";
            return Err(Trouble(format!("{} {why}", dir.display())));
        }
        Err(TryLockError::Error(e)) => return Err(failed("lock", &path)(e)),
    }
    let reader = Reader { path, file: Arc::new(file) };
    let mut raft = crate::raft::Raft::new(0, 1, 1);
    let (_, contents) = read(&reader, &mut None, |record| raft.remember(record))?;
    Ok(Stopped { reader, contents })
}

/// No one else can say how late it is now, so the clock of this computer has to do.
impl Stopped {
    fn now(&self) -> Moment {
        Moment::now().max(self.contents.time)
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let value = self.contents.keys.get(key).filter(|value| value.is_there(self.now()));
        value.map(|value| self.reader.value(self.contents.place(value.index))).transpose()
    }

    pub fn each<E: From<Trouble>>(
        &self,
        part: store::Part,
        mut visit: impl FnMut(&[u8], &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let now = self.now();
        let there = part.of(&self.contents.keys).filter(|(_, value)| value.is_there(now));
        for (key, value) in there.take(part.limit) {
            visit(key, &self.reader.value(self.contents.place(value.index))?)?;
        }
        Ok(())
    }
}

impl Stopped {
    /// How many keys there are that start with this.
    pub fn count(&self, prefix: &[u8]) -> usize {
        let now = self.now();
        let keys = self.contents.keys.iter();
        keys.filter(|(key, value)| key.starts_with(prefix) && value.is_there(now)).count()
    }

    /// The number of the last write that counts.
    pub fn last_n(&self) -> Result<u64> {
        match self.contents.counted {
            0 => Ok(0),
            index => Ok(self.reader.entry(self.contents.place(index))?.n),
        }
    }

    /// The `put` of each key that is there, with its number, in the order in which they were made.
    pub fn each_put(&self, mut visit: impl FnMut(u64, &[u8], log::Value) -> Result<()>) -> Result<()> {
        let now = self.now();
        let there = self.contents.keys.values().filter(|value| value.is_there(now));
        let mut all: Vec<u64> = there.map(|value| value.index).collect();
        all.sort_unstable();
        for index in all {
            let place = self.contents.place(index);
            let Entry { n, data, .. } = self.reader.entry(place)?;
            let Some((Data::Put { key, value, ends }, _)) = decode_data(&data) else {
                return Err(damaged(&self.reader.path, format!("the record at byte {}", place.at)));
            };
            visit(n, key, log::Value { bytes: value, ends })?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- writing

pub struct Journal {
    dir: PathBuf,
    reader: Reader,
    /// The newest head on the disk.
    head: Head,
    /// The number of the last record, and where it ends. They are ahead of `head` before `sync`.
    seq: u64,
    end: u64,
    contents: Contents,
}

impl Journal {
    /// Opens the folder for node `me` of `n`, and makes it if it isn't there. Tells `remember` all
    /// that it holds.
    pub fn open(
        dir: &Path,
        (me, n): (u8, u8),
        remember: impl FnMut(&Record) -> std::result::Result<(), &'static str>,
    ) -> Result<Journal> {
        let lock = match open_dir(dir)? {
            Some(lock) => lock,
            None => {
                fs::create_dir_all(dir).map_err(failed("make", dir))?;
                File::open(dir).map_err(failed("open", dir))?
            }
        };
        // Only until the file is there and locked. Then the other commands see that it is a node's.
        lock.lock().map_err(failed("lock", dir))?;
        for name in [store::DB, store::MADE] {
            let path = dir.join(name);
            if path.try_exists().map_err(failed("read", &path))? {
                let why = "holds an ordinary store. A node needs a folder of its own";
                return Err(Trouble(format!("{} {why}", dir.display())));
            }
        }
        let path = dir.join(DB);
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        let file = match open_db(dir, &options)? {
            Some(file) => file,
            None => {
                make(&dir.join(NEW), (me, n))?;
                fs::rename(dir.join(NEW), &path).map_err(failed("make", &path))?;
                options.open(&path).map_err(failed("open", &path))?
            }
        };
        lock_for_good(&file, dir)?;

        let reader = Reader { path, file: Arc::new(file) };
        let mut group = None;
        let (log::State { head, .. }, contents) = read(&reader, &mut group, remember)?;
        if let Some((old_me, old_n)) = group.filter(|&group| group != (me, n)) {
            let whose = format!("belongs to node {old_me} of {old_n}, not to node {me} of {n}");
            return Err(Trouble(format!("{} {whose}", dir.display())));
        }

        // As in `store`: a run that was killed can have left something half done.
        lock.sync_all().map_err(failed("sync", dir))?;
        let made = dir.join(MADE);
        if !made.try_exists().map_err(failed("read", &made))? {
            sync_parents(dir)?;
            File::create(&made).map_err(failed("make", &made))?;
            lock.sync_all().map_err(failed("sync", dir))?;
        }
        match fs::remove_file(dir.join(NEW)) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(failed("remove", &dir.join(NEW))(e))
            }
            _ => {}
        }
        let (file, path) = (&reader.file, &reader.path);
        file.set_len(head.end)
            .and_then(|()| file.sync_all())
            .and_then(|()| head.write(file, MAGIC))
            .and_then(|()| file.sync_data())
            .map_err(failed("write", path))?;
        let dir = dir.to_path_buf();
        Ok(Journal { dir, reader, head, seq: head.seq, end: head.end, contents })
    }

    /// Adds records. They can be read from now on, but they are safe only after `sync`.
    pub fn write(&mut self, records: &[Record]) -> Result<()> {
        // Afterwards a file that was cut would be as long as before again.
        self.look_after()?;
        let mut bytes = Vec::new();
        for record in records {
            self.seq += 1;
            let (key, value) = encode(record);
            let start = bytes.len();
            let value = Some(log::Value { bytes: value, ends: None });
            encode_record(&mut bytes, self.seq, &key, value, false);
            self.contents.note(record, self.end + start as u64, bytes.len() - start);
        }
        let written = self.reader.file.write_all_at(&bytes, self.end);
        written.map_err(failed("write", &self.reader.path))?;
        self.end += bytes.len() as u64;
        Ok(())
    }

    pub fn sync(&mut self) -> Result<()> {
        self.look_after()?;
        let head = Head { round: self.head.round + 1, seq: self.seq, end: self.end, whole: None };
        let file = &self.reader.file;
        file.sync_data()
            .and_then(|()| head.write(file, MAGIC))
            .and_then(|()| file.sync_data())
            .map_err(failed("write", &self.reader.path))?;
        self.head = head;
        Ok(())
    }

    /// Fails if the file isn't there any more, or somebody has cut it.
    pub fn look_after(&self) -> Result<()> {
        let path = &self.reader.path;
        let there = fs::metadata(path).map_err(failed("find", path))?;
        let mine = self.reader.file.metadata().map_err(failed("read", path))?;
        if (there.dev(), there.ino(), there.len()) != (mine.dev(), mine.ino(), self.end) {
            return Err(damaged(path, "somebody has changed it while the node was running"));
        }
        Ok(())
    }

    /// So many entries count.
    pub fn count(&mut self, commit: u64) {
        self.contents.count(commit);
    }

    pub fn entry(&self, index: u64) -> Result<Entry> {
        self.reader.entry(self.contents.place(index))
    }

    pub fn contents(&self) -> &Contents {
        &self.contents
    }

    pub fn reader(&self) -> Reader {
        self.reader.clone()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

fn make(new: &Path, (me, n): (u8, u8)) -> Result<()> {
    let mut first = Vec::new();
    encode_record(&mut first, 1, &[GROUP, me, n], Some(log::Value { bytes: b"", ends: None }), false);
    let file = File::create(new).map_err(failed("make", new))?;
    let end = LOG + first.len() as u64;
    file.write_all_at(&first, LOG)
        .and_then(|()| Head { round: 0, seq: 1, end, whole: None }.write(&file, MAGIC))
        .and_then(|()| Head { round: 1, seq: 1, end, whole: None }.write(&file, MAGIC))
        .and_then(|()| file.sync_all())
        .map_err(failed("write", new))
}

/// The lock stays until the program ends.
fn lock_for_good(file: &File, dir: &Path) -> Result<()> {
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                sleep(Duration::from_millis(50))
            }
            Err(TryLockError::WouldBlock) => {
                let why = "is in use by another node that runs";
                return Err(Trouble(format!("{} {why}", dir.display())));
            }
            Err(TryLockError::Error(e)) => return Err(failed("lock", dir)(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::HEAD;
    use crate::store::Change;
    use crate::wire::{encode_change, encode_time, stamp};

    fn entry(index: u64, term: u64, commit: u64, change: Vec<u8>) -> Record {
        Record::Entry { index, commit, entry: Entry { term, n: index, data: change } }
    }

    fn put(key: &str, value: &str) -> Vec<u8> {
        change(key, Some(value), None)
    }

    fn change(key: &str, value: Option<&str>, seconds: Option<u64>) -> Vec<u8> {
        let value = value.map(str::as_bytes);
        encode_change(&Change { key: key.as_bytes(), value, seconds })
    }

    fn has(journal: &Journal, key: &str, value: &str, now: Moment) -> bool {
        let place = journal.contents().newest().find(key.as_bytes(), value.as_bytes(), now);
        place.is_some_and(|place| journal.reader().value(place).unwrap() == value.as_bytes())
    }

    fn open(dir: &Path) -> (Journal, Vec<Record>) {
        let mut records = Vec::new();
        let journal = Journal::open(dir, (0, 3), |record| {
            records.push(record.clone());
            Ok(())
        });
        (journal.unwrap(), records)
    }

    #[test]
    fn later_entries_replace_earlier_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut journal, records) = open(tmp.path());
        assert!(records.is_empty());
        let written = [
            Record::Known(5),
            Record::Born { term: 1, spent: true, floor: (2, 3) },
            Record::Vote { term: 2, vote: Some(1) },
            Record::Vote { term: 3, vote: None },
            entry(1, 1, 0, Vec::new()),
            entry(2, 1, 0, put("a", "1")),
            entry(3, 1, 1, put("b", "wrong")),
            entry(4, 1, 2, put("a", "wrong")),
            entry(3, 2, 2, put("c", "3")),
            entry(4, 2, 2, change("a", None, None)),
        ];
        journal.write(&written).unwrap();
        journal.sync().unwrap();
        let look = |journal: &Journal| {
            ["a", "b", "c"].map(|key| {
                let place = journal.contents().find(key.as_bytes())?;
                Some(String::from_utf8(journal.reader().value(place).unwrap()).unwrap())
            })
        };
        assert_eq!(look(&journal), [Some("1".into()), None, None]);
        let newest = |journal: &Journal| {
            [("a", "1"), ("b", "wrong"), ("c", "3"), ("c", "4"), ("c", ""), ("d", "")]
                .map(|(key, value)| has(journal, key, value, Moment(0)))
        };
        assert_eq!(newest(&journal), [false, false, true, false, false, false]);
        journal.count(4);
        assert_eq!(newest(&journal), [false, false, true, false, false, false]);
        assert_eq!(look(&journal), [None, None, Some("3".into())]);
        assert_eq!(journal.entry(3).unwrap().data, put("c", "3"));
        drop(journal);
        // The disk only knows that two of them count.
        let (mut journal, records) = open(tmp.path());
        assert_eq!(records, written);
        assert_eq!(look(&journal), [Some("1".into()), None, None]);
        journal.write(&[Record::Commit(3)]).unwrap();
        journal.sync().unwrap();
        drop(journal);
        let stopped = read_stopped(tmp.path()).unwrap();
        assert_eq!(stopped.get(b"c").unwrap(), Some(b"3".to_vec()));
        assert_eq!(stopped.get(b"b").unwrap(), None);
    }

    #[test]
    fn keys_end_when_the_log_says_that_it_is_time() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut journal, _) = open(tmp.path());
        const SECOND: u64 = 1_000_000;
        let put_for = |key, seconds, at| {
            let mut data = change(key, Some("1"), Some(seconds));
            stamp(&mut data, Moment(at));
            data
        };
        let there = |journal: &Journal| {
            ["a", "b", "c", "d"].map(|key| journal.contents().find(key.as_bytes()).is_some())
        };
        let any = |journal: &Journal, after, upto| {
            journal.contents().any_ends(Moment(after), Moment(upto))
        };
        let first = [
            Record::Born { term: 1, spent: false, floor: (0, 0) },
            entry(1, 1, 0, put_for("a", 2, 0)),
            entry(2, 1, 0, put_for("b", 2, 1)),
            entry(3, 1, 0, put_for("c", 9, 1)),
            entry(4, 1, 0, put("b", "for good")),
            entry(5, 1, 0, put_for("d", 1, 2)),
            entry(6, 1, 0, encode_time(Moment(8 * SECOND))),
        ];
        journal.write(&first).unwrap();
        // Nothing counts yet, but all of it is known.
        assert_eq!(there(&journal), [false; 4]);
        assert!(any(&journal, 0, SECOND + 2) && !any(&journal, 0, SECOND + 1));
        assert!(has(&journal, "a", "1", Moment(2 * SECOND - 1)));
        assert!(!has(&journal, "a", "1", Moment(2 * SECOND)));
        journal.count(5);
        assert_eq!(there(&journal), [true; 4]);
        // The end of what `b` had before is forgotten.
        assert!(any(&journal, SECOND + 2, 2 * SECOND) && !any(&journal, 2 * SECOND, 9 * SECOND));

        // Another leader has put something else in place of the last one.
        let second = [entry(6, 2, 5, put_for("a", 5, SECOND)), entry(7, 2, 5, encode_time(Moment(3 * SECOND)))];
        journal.write(&second).unwrap();
        assert_eq!(there(&journal), [true; 4]);
        journal.count(6);
        assert_eq!(there(&journal), [true, true, true, true]);
        journal.count(7);
        assert_eq!(there(&journal), [true, true, true, false]);
        assert!(any(&journal, 3 * SECOND, 6 * SECOND) && !any(&journal, 3 * SECOND, 6 * SECOND - 1));
        journal.write(&[Record::Commit(7)]).unwrap();
        journal.sync().unwrap();
        drop(journal);
        let (journal, _) = open(tmp.path());
        assert_eq!(there(&journal), [true, true, true, false]);
        drop(journal);
        // By the clock of this computer it is much later.
        let stopped = read_stopped(tmp.path()).unwrap();
        assert_eq!(["a", "b", "c", "d"].map(|key| stopped.get(key.as_bytes()).unwrap().is_some()), [false, true, false, false]);
    }

    /// What can be on the disk when the power goes during a write, state by state.
    #[test]
    fn power_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join(DB);
        let (mut journal, _) = open(tmp.path());
        let first = [Record::Vote { term: 1, vote: Some(0) }, entry(1, 1, 0, put("a", "1"))];
        journal.write(&first).unwrap();
        journal.sync().unwrap();
        let before = fs::read(&db).unwrap();
        let second = [entry(2, 1, 1, put("b", "2")), Record::Vote { term: 2, vote: Some(2) }];
        journal.write(&second).unwrap();
        journal.sync().unwrap();
        let after = fs::read(&db).unwrap();
        drop(journal);
        let both = [first.to_vec(), second.to_vec()].concat();

        // First the records, all or a part of them, or zeros in their place. The heads are old.
        for len in before.len()..=after.len() {
            for zeros in [0, 1, 30] {
                let mut disk = [&before[..], &after[before.len()..len]].concat();
                let from = before.len().max(len.saturating_sub(zeros));
                disk[from..].fill(0);
                fs::write(&db, &disk).unwrap();
                let (mut journal, records) = open(tmp.path());
                assert_eq!(records, first);
                // It can go on.
                journal.write(&second).unwrap();
                journal.sync().unwrap();
                drop(journal);
                assert_eq!(open(tmp.path()).1, both);
            }
        }
        // Then the head, over the older one.
        let place = if before[..HEAD] == after[..HEAD] { HEAD } else { 0 };
        let mut whole = 0;
        for cut in (0..=50).chain((512..HEAD).step_by(512)).chain(HEAD - 10..=HEAD) {
            for front_is_new in [true, false] {
                let mut disk = after.clone();
                let old = if front_is_new { place + cut..place + HEAD } else { place..place + cut };
                disk[old.clone()].copy_from_slice(&before[old]);
                fs::write(&db, &disk).unwrap();
                let (_, records) = open(tmp.path());
                assert!(records == first || records == both);
                whole += (records == both) as u32;
            }
        }
        assert!(whole > 50);
    }
}
