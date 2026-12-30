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

use crate::log::{self, *};
use crate::raft::{Entry, Record};
use crate::store;
use crate::wire::{change_len, decode_change, put_numbers, Bytes};

const DB: &str = "node.db";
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
            let good = value.is_empty() || decode_change(value).is_some();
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
    index: u64,
    at: u64,
    len: u32,
}

/// Where the entries are, and which keys there are after those that count.
#[derive(Default)]
struct Contents {
    places: Vec<(u64, u32)>,
    /// So many entries count, and `keys` has the last entry of each key among them.
    counted: u64,
    keys: BTreeMap<Vec<u8>, u64>,
    /// For the entries behind: their key, if they have one, and whether it gets a value.
    waiting: VecDeque<Option<(Vec<u8>, bool)>>,
}

impl Contents {
    /// `Raft` has checked that the record fits.
    fn note(&mut self, record: &Record, at: u64, len: usize) {
        match record {
            Record::Entry { index, commit, entry } => {
                self.places.truncate(*index as usize - 1);
                self.waiting.truncate((*index - 1 - self.counted) as usize);
                self.places.push((at, len as u32));
                let change = decode_change(&entry.data);
                self.waiting.push_back(change.map(|(key, value)| (key.to_vec(), value.is_some())));
                self.count(*commit);
            }
            Record::Commit(commit) => self.count(*commit),
            _ => {}
        }
    }

    fn count(&mut self, commit: u64) {
        while self.counted < commit {
            let Some(change) = self.waiting.pop_front() else { return };
            self.counted += 1;
            match change {
                Some((key, true)) => drop(self.keys.insert(key, self.counted)),
                Some((key, false)) => drop(self.keys.remove(&key)),
                None => {}
            }
        }
    }

    fn place(&self, index: u64) -> Place {
        let (at, len) = self.places[index as usize - 1];
        Place { index, at, len }
    }
}

/// What the keys have after all entries, those that don't count yet too.
pub struct Newest<'a> {
    journal: &'a Journal,
    /// Where the last value of a key among those is, or none if the key was taken away.
    behind: HashMap<&'a [u8], Option<Place>>,
}

impl Newest<'_> {
    pub fn has(&self, key: &[u8], value: &[u8]) -> Result<bool> {
        let place = self.behind.get(key).copied().unwrap_or_else(|| self.journal.find(key));
        // Nobody has to read a long value to see that a short one is another.
        let len = RECORD + ENTRY_KEY + change_len(key, value);
        match place {
            Some(place) if place.len as usize == len => Ok(self.journal.reader.value(place)? == value),
            _ => Ok(false),
        }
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
        let value = decode_change(&data).and_then(|(_, value)| value).map_or(0, <[u8]>::len);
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

impl Stopped {
    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let index = self.contents.keys.get(key);
        index.map(|&index| self.reader.value(self.contents.place(index))).transpose()
    }

    pub fn each<E: From<Trouble>>(
        &self,
        mut visit: impl FnMut(&[u8], &[u8]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        for (key, &index) in &self.contents.keys {
            visit(key, &self.reader.value(self.contents.place(index))?)?;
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
            let value = Some(Value { bytes: value, ends: None });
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
        let head = Head { round: self.head.round + 1, seq: self.seq, end: self.end };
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

    /// Where the value of a key is, after all entries that count.
    pub fn find(&self, key: &[u8]) -> Option<Place> {
        self.contents.keys.get(key).map(|&index| self.contents.place(index))
    }

    pub fn newest(&self) -> Newest<'_> {
        let behind = self.contents.waiting.iter().zip(self.contents.counted + 1..);
        let behind = behind.filter_map(|(change, index)| {
            let (key, there) = change.as_ref()?;
            Some((&key[..], there.then(|| self.contents.place(index))))
        });
        Newest { journal: self, behind: behind.collect() }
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
    encode_record(&mut first, 1, &[GROUP, me, n], Some(Value { bytes: b"", ends: None }), false);
    let file = File::create(new).map_err(failed("make", new))?;
    let end = LOG + first.len() as u64;
    file.write_all_at(&first, LOG)
        .and_then(|()| Head { round: 0, seq: 1, end }.write(&file, MAGIC))
        .and_then(|()| Head { round: 1, seq: 1, end }.write(&file, MAGIC))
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
    use crate::wire::encode_change;

    fn entry(index: u64, term: u64, commit: u64, change: Vec<u8>) -> Record {
        Record::Entry { index, commit, entry: Entry { term, n: index, data: change } }
    }

    fn put(key: &str, value: &str) -> Vec<u8> {
        encode_change(key.as_bytes(), Some(value.as_bytes()))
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
            entry(4, 2, 2, encode_change(b"a", None)),
        ];
        journal.write(&written).unwrap();
        journal.sync().unwrap();
        let look = |journal: &Journal| {
            ["a", "b", "c"].map(|key| {
                let place = journal.find(key.as_bytes())?;
                Some(String::from_utf8(journal.reader().value(place).unwrap()).unwrap())
            })
        };
        assert_eq!(look(&journal), [Some("1".into()), None, None]);
        let newest = |journal: &Journal| {
            let newest = journal.newest();
            [("a", "1"), ("b", "wrong"), ("c", "3"), ("c", "4"), ("c", ""), ("d", "")]
                .map(|(key, value)| newest.has(key.as_bytes(), value.as_bytes()).unwrap())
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
