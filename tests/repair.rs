//! `repair` brings a damaged store back to how it was after some write, and never makes things worse.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use common::Kv;
use proptest::prelude::*;

const LOG: usize = 8192;

impl Kv {
    /// All files in the folder with what is in them.
    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let files = fs::read_dir(&self.dir).unwrap().map(|file| file.unwrap().path());
        files.map(|path| (path.clone(), fs::read(path).unwrap())).collect()
    }

    fn damaged(&self, i: usize) -> PathBuf {
        self.dir.join(format!("minikv.db.damaged-{i}"))
    }

    fn old(name: &str) -> Kv {
        let kv = Kv::new();
        fs::create_dir(&kv.dir).unwrap();
        for file in ["minikv.db", "minikv.made"] {
            let old = format!("{}/tests/old/{name}/{file}", env!("CARGO_MANIFEST_DIR"));
            fs::copy(old, kv.dir.join(file)).unwrap();
        }
        kv
    }

    /// Changes a byte of this text in the file.
    fn damage(&self, text: &str) -> Vec<u8> {
        let mut bytes = fs::read(self.db()).unwrap();
        let at = bytes.windows(text.len()).position(|part| part == text.as_bytes()).unwrap();
        bytes[at] ^= 1;
        fs::write(self.db(), &bytes).unwrap();
        bytes
    }

    #[track_caller]
    fn can_not_be_repaired(&self) {
        let before = self.files();
        let said = self.run(&["repair"]);
        said.is(3, "");
        assert!(!said.err.is_empty());
        assert!(self.files() == before);
    }
}

#[test]
fn the_example_of_the_user() {
    let kv = Kv::new();
    for i in 1..=10 {
        kv.run(&["put", &format!("k{i}"), &format!("value {i}")]).is(0, format!("ok {i}\n"));
    }
    fs::set_permissions(kv.db(), fs::Permissions::from_mode(0o600)).unwrap();
    let bad = kv.damage("value 7");
    kv.run(&["get", "k1"]).is(3, "");
    let said = kv.run(&["repair"]);
    said.is(0, "ok 6\n");
    assert!(said.err.contains("minikv.db.damaged-1"), "{}", said.err);
    assert!(fs::read(kv.damaged(1)).unwrap() == bad);
    assert_eq!(kv.files().len(), 3);
    assert_eq!(fs::metadata(kv.db()).unwrap().permissions().mode() & 0o777, 0o600);
    kv.run(&["get", "k6"]).is(0, "value 6\n");
    kv.run(&["get", "k7"]).is(1, "");
    kv.run(&["put", "k7", "again"]).is(0, "ok 7\n");
    kv.run(&["repair"]).is(0, "ok 7\n");

    // And once more.
    let worse = kv.damage("value 3");
    kv.run(&["repair"]).is(0, "ok 2\n");
    assert!(fs::read(kv.damaged(1)).unwrap() == bad);
    assert!(fs::read(kv.damaged(2)).unwrap() == worse);
    kv.damage("value 1");
    kv.run(&["repair"]).is(0, "ok 0\n");
    kv.run(&["scan"]).is(0, "");
    kv.run(&["put", "a", "1"]).is(0, "ok 1\n");
}

#[test]
fn without_damage_nothing_changes() {
    let kv = Kv::new();
    kv.run(&["repair"]).is(0, "ok 0\n");
    assert!(!kv.dir.exists());
    fs::create_dir(&kv.dir).unwrap();
    kv.run(&["repair"]).is(0, "ok 0\n");
    assert!(kv.files().is_empty());

    let same = |n: u32| {
        let before = kv.files();
        let said = kv.run(&["repair"]);
        said.is(0, format!("ok {n}\n"));
        assert!(said.err.is_empty() && kv.files() == before);
    };
    kv.load("put a 1\nput b 2\nput a 3\n");
    same(3);
    kv.run(&["compact"]);
    same(3);
    kv.run(&["put", "c", "4"]);
    same(4);
    // What a killed or interrupted write leaves behind is no damage.
    let good = fs::read(kv.db()).unwrap();
    fs::write(kv.db(), [&good[..], b"half a record"].concat()).unwrap();
    fs::write(kv.dir.join("minikv.db.new"), "half").unwrap();
    same(4);
    let newest = if good[16] > good[4096 + 16] { 0 } else { 4096 };
    let mut bytes = good.clone();
    bytes[newest..newest + 4096].fill(0);
    fs::write(kv.db(), bytes).unwrap();
    same(4);
}

#[test]
fn what_compact_has_left_belongs_together() {
    let kv = Kv::new();
    kv.load("put a 1\nput b two\nput a three\nput c 4\ndel c\ncompact\n");
    kv.load("put a six\nput d seven\n");
    let good = fs::read(kv.db()).unwrap();
    // The value of `a` before number 3 is nowhere any more.
    for text in ["two", "three"] {
        fs::write(kv.db(), &good).unwrap();
        kv.damage(text);
        kv.can_not_be_repaired();
    }
    fs::write(kv.db(), &good).unwrap();
    kv.damage("six");
    kv.run(&["repair"]).is(0, "ok 5\n");
    kv.run(&["scan"]).is(0, "a\tthree\nb\ttwo\n");
    kv.run(&["put", "a", "6"]).is(0, "ok 6\n");
    kv.damage("two");
    kv.can_not_be_repaired();

    // If `compact` had nothing to leave out, every moment is still there.
    let kv = Kv::new();
    kv.load("put a 1\nput b two\nput c three\ncompact\nput c 4\n");
    kv.damage("three");
    kv.run(&["repair"]).is(0, "ok 2\n");
    kv.run(&["scan"]).is(0, "a\t1\nb\ttwo\n");

    // Everything was deleted, and that is something to go back to.
    let kv = Kv::new();
    kv.load("put a 1\ndel a\ncompact\nput b two\n");
    kv.damage("two");
    kv.run(&["repair"]).is(0, "ok 2\n");
    kv.run(&["scan"]).is(0, "");
}

#[test]
fn a_batch_is_kept_as_a_whole_or_not() {
    let kv = Kv::new();
    kv.batch("put a 1\nput b 2\n").is(0, "ok 2\n");
    kv.batch("del a\nput c three\nput d five\nput e six\n").is(0, "ok 6\n");
    kv.run(&["put", "f", "seven"]).is(0, "ok 7\n");
    let good = fs::read(kv.db()).unwrap();
    kv.damage("seven");
    kv.run(&["repair"]).is(0, "ok 6\n");
    for text in ["three", "six"] {
        fs::write(kv.db(), &good).unwrap();
        kv.damage(text);
        kv.run(&["repair"]).is(0, "ok 2\n");
        kv.run(&["scan"]).is(0, "a\t1\nb\t2\n");
    }
}

#[test]
fn when_nothing_is_left() {
    let kv = Kv::new();
    kv.load("put a 1\nput b 2\n");
    for bytes in [&b""[..], &[0; 9000], &b"something else entirely\n".repeat(1000)] {
        fs::write(kv.db(), bytes).unwrap();
        kv.can_not_be_repaired();
    }
    fs::remove_file(kv.db()).unwrap();
    kv.can_not_be_repaired();
}

/// Every place in the log, and some in the heads. These files don't say how far `compact` got.
fn old_store(name: &str, after: &[(usize, &str)], must: impl Fn(usize, usize) -> bool) {
    let good = fs::read(Kv::old(name).db()).unwrap();
    let mut seen = Vec::new();
    for at in (0..56).chain(4096..4152).chain(LOG..good.len()) {
        let kv = Kv::old(name);
        let mut bytes = good.clone();
        bytes[at] ^= 0x10;
        if at < 4096 {
            // Both heads. Then only the log can help.
            bytes[4096 + at] ^= 0x10;
        }
        fs::write(kv.db(), &bytes).unwrap();
        let said = kv.run(&["repair"]);
        if said.code == 3 {
            assert!(!must(at, 0), "byte {at}: {}", said.err);
            continue;
        }
        let n = String::from_utf8(said.out).unwrap()[3..].trim().parse().unwrap();
        let (_, all) = after.iter().find(|(m, _)| *m == n).unwrap_or_else(|| panic!("byte {at}: {n}"));
        kv.run(&["scan"]).is(0, all);
        assert!(must(at, n) || at < LOG, "byte {at}: {n}");
        kv.run(&["put", "new", "x"]).is(0, format!("ok {}\n", n + 1));
        seen.push(n);
    }
    seen.dedup();
    assert!(seen.len() >= after.len().min(4), "{seen:?}");
}

#[test]
fn stores_of_earlier_versions() {
    // `compact` left nothing out here.
    let after = [
        (0, ""),
        (1, "a\t1\n"),
        (2, "a\t1\ngone\tx\n"),
        (3, "a\t1\nb\t two words \ngone\tx\n"),
        (4, "a\t1\nb\t two words \ngone\tx\nlogin\tx ttl 1\n"),
        (5, "a\t3\nb\t two words \ngone\tx\nlogin\tx ttl 1\n"),
        (6, "a\t3\nb\t two words \nlogin\tx ttl 1\n"),
        (7, "a\t3\nb\t two words \nempty\t\nlogin\tx ttl 1\n"),
        (8, "a\t3\nb\t two words \nempty\t\nlogin\tx ttl 1\ntab\tkey\tline\nbreak\n"),
    ];
    old_store("store-1", &after, |at, _| at >= LOG + 24);

    // `tests/old/store-7` was made before there was `repair`, with `put a 1`, `put b 2`, `put a 3`,
    // `put d x`, `del d`, `compact`, `put c 6`, `put a 7`, `put e 8` and `put b 9` in one `load`,
    // `put f 10` and `del c` in one `batch`, and `put z 12`. What `compact` left are numbers 2 and
    // 3, so after 3 nothing says that there was still a `d`.
    let after = [
        (5, "a\t3\nb\t2\n"),
        (6, "a\t3\nb\t2\nc\t6\n"),
        (7, "a\t7\nb\t2\nc\t6\n"),
        (8, "a\t7\nb\t2\nc\t6\ne\t8\n"),
        (9, "a\t7\nb\t9\nc\t6\ne\t8\n"),
        (11, "a\t7\nb\t9\ne\t8\nf\t10\n"),
        (12, "a\t7\nb\t9\ne\t8\nf\t10\nz\t12\n"),
    ];
    // The heads say that 12 writes were made, and at least 5 of them after `compact`. So 7 is sure.
    old_store("store-7", &after, |at, _| at >= LOG + 4 * 24);
}

/// `repair` is stopped at any time, and called again.
#[test]
fn killed_while_it_repairs() {
    let kv = Kv::new();
    let lines: String = (1..=300).map(|i| format!("put k{i:03} {i} {}\n", "v".repeat(30_000))).collect();
    assert_eq!(kv.load(lines).code, 0);
    let bad = kv.damage("k290290 v");
    let start = Instant::now();
    kv.run(&["repair"]).is(0, "ok 289\n");
    let usual = start.elapsed();
    let all = kv.run(&["scan"]).out;
    fs::remove_file(kv.damaged(1)).unwrap();
    let (mut before, mut after) = (0, 0);
    for round in 0..40 {
        fs::write(kv.db(), &bad).unwrap();
        for part in [round, 40 - round] {
            let mut child = kv.start(&["repair"]);
            std::thread::sleep(usual * part / 38);
            let _ = child.kill();
            child.wait().unwrap();
            match kv.run(&["scan"]) {
                said if said.code == 3 => {
                    assert!(fs::read(kv.db()).unwrap() == bad);
                    before += 1;
                }
                said => {
                    assert!(said.out == all);
                    after += 1;
                }
            }
        }
        kv.run(&["repair"]).is(0, "ok 289\n");
        assert!(kv.run(&["scan"]).out == all);
        assert!(fs::read(kv.damaged(1)).unwrap() == bad);
        assert_eq!(kv.files().len(), 3, "{:?}", kv.files().keys());
        fs::remove_file(kv.damaged(1)).unwrap();
        fs::remove_file(kv.db()).unwrap();
    }
    assert!(before > 0 && after > 0, "{before} {after}");
}

#[test]
fn a_full_disk() {
    let kv = Kv::new();
    kv.load(format!("put a {}\nput b two\n", "x".repeat(30_000)));
    kv.damage("two");
    let before = kv.files();
    let mut limited = Command::new("bash");
    limited.args(["-c", "trap '' XFSZ; ulimit -f 20; exec \"$@\"", "bash", env!("CARGO_BIN_EXE_minikv")]);
    let done = limited.arg(&kv.dir).arg("repair").output().unwrap();
    assert_eq!((done.status.code(), &done.stdout[..]), (Some(3), &b""[..]));
    assert!(kv.files() == before);
    kv.run(&["repair"]).is(0, "ok 1\n");
}

/// A `load` that waits meanwhile goes on with the store as it is then.
#[test]
fn others_go_on_afterwards() {
    let kv = Kv::new();
    let mut child = kv.start(&["load"]);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"put a 1\nput b two\n").unwrap();
    while kv.run(&["get", "b"]).code != 0 {}
    kv.damage("two");
    kv.run(&["repair"]).is(0, "ok 1\n");
    stdin.write_all(b"put c 3\n").unwrap();
    drop(stdin);
    assert_eq!(child.wait_with_output().unwrap().stdout, b"ok 1\nok 2\nok 2\n");
    kv.run(&["scan"]).is(0, "a\t1\nc\t3\n");
}

#[derive(Clone, Debug)]
enum Op {
    /// Deletes if there is no value. The time ends long after the test.
    Load(Vec<(u8, Option<u8>, bool)>),
    Batch(Vec<(u8, Option<u8>, bool)>),
    Compact,
}

#[derive(Clone, Debug)]
enum Damage {
    Flip(prop::sample::Index, u8),
    Wipe(prop::sample::Index, usize),
    Cut(prop::sample::Index),
    /// Takes a piece out, so that the rest moves up.
    TakeOut(prop::sample::Index, usize),
    /// Takes out what one command has written.
    Lose(prop::sample::Index),
    Heads(bool, bool),
}

fn op() -> impl Strategy<Value = Op> {
    let changes = || prop::collection::vec((0..6u8, prop::option::weighted(0.7, any::<u8>()), any::<bool>()), 1..5);
    prop_oneof![
        5 => changes().prop_map(Op::Load),
        3 => changes().prop_map(Op::Batch),
        1 => Just(Op::Compact),
    ]
}

fn damage() -> impl Strategy<Value = Damage> {
    let at = any::<prop::sample::Index>;
    prop_oneof![
        5 => (at(), 1..=255u8).prop_map(|(at, bits)| Damage::Flip(at, bits)),
        2 => (at(), 1..200usize).prop_map(|(at, len)| Damage::Wipe(at, len)),
        2 => at().prop_map(Damage::Cut),
        1 => (at(), 1..200usize).prop_map(|(at, len)| Damage::TakeOut(at, len)),
        1 => at().prop_map(Damage::Lose),
        2 => (any::<bool>(), any::<bool>()).prop_map(|(a, b)| Damage::Heads(a, b)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, failure_persistence: None, ..Default::default() })]

    /// Whatever happened to the file, afterwards the store is as it was after the write that
    /// `repair` names. And it is the last one that is possible.
    #[test]
    fn it_brings_back_a_moment_that_has_been(
        ops in prop::collection::vec(op(), 1..12),
        damages in prop::collection::vec(damage(), 1..3),
    ) {
        let kv = Kv::new();
        let mut map = BTreeMap::new();
        // What `scan` says after each write, or none in the middle of a batch.
        let mut history = vec![Some(String::new())];
        // The numbers that the file can bring back, and how long it has to be for each.
        let mut ends = vec![(0, LOG)];
        for op in &ops {
            let len = || fs::metadata(kv.db()).unwrap().len() as usize;
            let (changes, is_batch) = match op {
                Op::Load(changes) => (changes, false),
                Op::Batch(changes) => (changes, true),
                Op::Compact => {
                    kv.run(&["compact"]).is(0, format!("ok {}\n", history.len() - 1));
                    ends = vec![(history.len() - 1, len())];
                    continue;
                }
            };
            for (i, (key, value, ends)) in changes.iter().enumerate() {
                match value {
                    Some(value) => map.insert(*key, *value),
                    None => map.remove(key),
                };
                let all = map.iter().map(|(key, value)| format!("{key}\tvalue {value}\n")).collect();
                history.push((!is_batch || i + 1 == changes.len()).then_some(all));
                let _ = ends;
            }
            let lines: String = changes.iter().map(|(key, value, ends)| match value {
                Some(value) => format!("put {key} value {value}{}\n", if *ends { " ttl 50000" } else { "" }),
                None => format!("del {key}\n"),
            }).collect();
            assert_eq!(kv.run_with(&[if is_batch { "batch" } else { "load" }], lines.as_bytes()).code, 0);
            ends.push((history.len() - 1, len()));
        }
        if !kv.db().exists() {
            return Ok(());
        }

        let good = fs::read(kv.db()).unwrap();
        let mut bad = good.clone();
        for damage in &damages {
            let place = |at: &prop::sample::Index| LOG + at.index((bad.len() - LOG).max(1));
            match damage {
                Damage::Flip(at, bits) => if let Some(b) = bad.get_mut(at.index(good.len())) { *b ^= bits },
                Damage::Wipe(at, len) => {
                    let at = place(at);
                    let to = bad.len().min(at + len);
                    bad[at.min(to)..to].fill(0);
                }
                Damage::Cut(at) => { let at = place(at); bad.truncate(at) }
                Damage::TakeOut(at, len) => {
                    let at = place(at);
                    let to = bad.len().min(at + len);
                    bad.drain(at.min(to)..to);
                }
                Damage::Lose(at) => {
                    let i = at.index(ends.len());
                    if i > 0 && ends[i].1 <= bad.len() { bad.drain(ends[i - 1].1..ends[i].1); }
                }
                Damage::Heads(a, b) => {
                    if *a { bad[100..200].fill(7) }
                    if *b { bad[4196..4296].fill(7) }
                }
            }
            if bad.len() < LOG { bad.resize(LOG, 0) }
        }
        fs::write(kv.db(), &bad).unwrap();
        let before = kv.files();
        let was_damaged = kv.run(&["scan"]).code == 3;
        let same = good.iter().zip(&bad).skip(LOG).take_while(|(a, b)| a == b).count() + LOG;
        let heads = [0, 4096].map(|at| good[at..at + 4096] == bad[at..at + 4096]);
        let best = ends.iter().rfind(|(_, end)| *end <= same).map(|(n, _)| *n);

        let said = kv.run(&["repair"]);
        if said.code == 3 {
            assert!(said.out.is_empty() && was_damaged);
            assert!(kv.files() == before);
            assert!(best.is_none() || heads == [false, false], "it gives up, but {best:?} is there");
            return Ok(());
        }
        let n: usize = String::from_utf8(said.out).unwrap()[3..].trim().parse().unwrap();
        assert!(n >= best.unwrap_or(0) || heads == [false, false], "{n}, but {best:?} is there");
        let all = history[n].as_ref().expect("not the middle of a batch");
        kv.run(&["scan"]).is(0, all);
        if was_damaged {
            assert!(fs::read(kv.damaged(1)).unwrap() == bad);
        } else {
            assert!(kv.files() == before);
        }
        kv.run(&["repair"]).is(0, format!("ok {n}\n"));
        kv.run(&["put", "z", "x"]).is(0, format!("ok {}\n", n + 1));
        kv.run(&["scan"]).is(0, format!("{all}z\tx\n"));
        kv.run(&["compact"]).is(0, format!("ok {}\n", n + 1));
    }
}
