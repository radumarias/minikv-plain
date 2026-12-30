//! The files of a store stay small by themselves, and nobody notices.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::Kv;
use proptest::prelude::*;

const MB: u64 = 1_000_000;

fn size(kv: &Kv) -> u64 {
    let Ok(files) = fs::read_dir(&kv.dir) else {
        return 0;
    };
    // A file can go away while this looks.
    files.map(|f| f.unwrap().metadata().map_or(0, |m| m.len())).sum()
}

/// Does something with the store, and says how big its folder was at most meanwhile.
fn largest(kv: &Kv, work: impl FnOnce()) -> u64 {
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        let watch = s.spawn(|| {
            let mut most = 0;
            while !done.load(Ordering::Relaxed) {
                most = most.max(size(kv));
                std::thread::sleep(Duration::from_micros(200));
            }
            most.max(size(kv))
        });
        work();
        done.store(true, Ordering::Relaxed);
        watch.join().unwrap()
    })
}

/// 1 MB in ten keys, as lines.
fn megabyte(round: usize) -> String {
    (0..10).map(|key| format!("put k{key} {round} {}\n", "v".repeat(100_000))).collect()
}

#[track_caller]
fn has_round(kv: &Kv, round: usize) {
    let all: String = megabyte(round)
        .lines()
        .map(|line| line[4..].replacen(' ', "\t", 1) + "\n")
        .collect();
    assert!(kv.run(&["scan"]).out == all.as_bytes());
}

#[test]
fn the_same_megabyte_with_put() {
    let kv = Kv::new();
    let most = largest(&kv, || {
        for i in 0..150 {
            let value = format!("{} {}", i / 10, "v".repeat(100_000));
            kv.run(&["put", &format!("k{}", i % 10), &value]).is(0, format!("ok {}\n", i + 1));
        }
    });
    assert!(most < 5 * MB, "{most}");
    has_round(&kv, 14);
}

#[test]
fn the_same_megabyte_with_load() {
    let kv = Kv::new();
    let lines: String = (0..40).map(megabyte).collect();
    let oks: String = (1..=400).map(|n| format!("ok {n}\n")).collect();
    let most = largest(&kv, || kv.load(lines).is(0, oks));
    assert!(most < 5 * MB, "{most}");
    has_round(&kv, 39);
}

#[test]
fn the_same_megabyte_with_batch() {
    let kv = Kv::new();
    let most = largest(&kv, || {
        for round in 0..15 {
            kv.batch(megabyte(round)).is(0, format!("ok {}\n", round * 10 + 10));
        }
        // What is replaced in the batch itself doesn't even get to the disk.
        kv.batch((0..30).map(megabyte).collect::<String>()).is(0, "ok 450\n");
    });
    assert!(most < 5 * MB, "{most}");
    has_round(&kv, 29);
    kv.run(&["del", "k0"]).is(0, "ok 451\n");
}

#[test]
fn what_is_needed_is_not_written_again_and_again() {
    let kv = Kv::new();
    let lines = |tag| -> String {
        (0..50).map(|i| format!("put {tag}{i} {}\n", "v".repeat(100_000))).collect()
    };
    let file = |kv: &Kv| {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(kv.db()).unwrap().ino()
    };
    kv.run(&["put", "a", "1"]).is(0, "ok 1\n");
    let keep = fs::File::open(kv.db()).unwrap();
    let before = file(&kv);
    assert_eq!(kv.load(lines("x")).code, 0);
    assert_eq!(kv.batch(lines("y")).code, 0);
    assert_eq!(file(&kv), before);
    drop(keep);
}

#[test]
fn after_deleting_and_ending() {
    let kv = Kv::new();
    let lines: String = (0..30).map(|i| format!("put k{i} {}\n", "v".repeat(100_000))).collect();
    let deletes: String = (0..30).map(|i| format!("del k{i}\n")).collect();
    assert_eq!(kv.load(lines.clone() + "put a 1\n").code, 0);
    assert!(size(&kv) > 3 * MB);
    kv.load(&deletes);
    assert!(size(&kv) < 2 * MB);
    kv.run(&["scan"]).is(0, "a\t1\n");

    // All in one `load`, which knows the store already.
    kv.load(lines.clone() + &deletes);
    assert!(size(&kv) < 2 * MB);

    let ending = lines.replace('\n', " ttl 1\n");
    let mut child = kv.start(&["load"]);
    let mut stdin = child.stdin.take().unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin.write_all(ending.as_bytes()).unwrap();
    assert_eq!(said.by_ref().take(30).count(), 30);
    std::thread::sleep(Duration::from_millis(1100));
    // The first lot has ended, and this one is still there, or ended too on a slow machine.
    stdin.write_all(ending.as_bytes()).unwrap();
    assert_eq!(said.by_ref().take(30).count(), 30);
    assert!(size(&kv) < 5 * MB, "{}", size(&kv));
    std::thread::sleep(Duration::from_millis(1100));
    kv.run(&["put", "a", "2"]);
    assert!(size(&kv) < MB / 2);
    kv.run(&["scan"]).is(0, "a\t2\n");
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn if_there_can_be_no_new_file_the_write_is_made_anyway() {
    let kv = Kv::new();
    let mut child = kv.start(&["load"]);
    let mut stdin = child.stdin.take().unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut load = |round: usize| {
        stdin.write_all(megabyte(round).as_bytes()).unwrap();
        for n in round * 10 + 1..=round * 10 + 10 {
            assert_eq!(said.next().unwrap().unwrap(), format!("ok {n}"));
        }
    };
    load(0);
    fs::create_dir(kv.dir.join("minikv.db.new")).unwrap();
    (1..10).for_each(&mut load);
    has_round(&kv, 9);
    assert!(size(&kv) > 9 * MB);
    fs::remove_dir(kv.dir.join("minikv.db.new")).unwrap();
    (10..15).for_each(&mut load);
    has_round(&kv, 14);
    assert!(size(&kv) < 5 * MB);
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn damage_found_on_the_way_is_reported() {
    let kv = Kv::new();
    let mut child = kv.start(&["load"]);
    let mut stdin = child.stdin.take().unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin.write_all(megabyte(0).as_bytes()).unwrap();
    assert_eq!(said.by_ref().take(10).count(), 10);
    let mut bytes = fs::read(kv.db()).unwrap();
    bytes[500_000] ^= 1;
    fs::write(kv.db(), bytes).unwrap();
    let _ = stdin.write_all((1..10).map(megabyte).collect::<String>().as_bytes());
    drop(stdin);
    assert_eq!(child.wait().unwrap().code(), Some(3));
    let oks = said.count();
    assert!(oks < 40, "{oks}");
    assert_eq!(kv.run(&["scan"]).code, 3);
}

/// Each of these batches is made by putting a new file in place.
#[test]
fn killed_while_it_makes_the_file_small() {
    let kv = Kv::new();
    let batch = |round: usize| -> String {
        (0..60).map(|i| format!("put k{} {round} {i} {}\n", i % 10, "v".repeat(40_000))).collect()
    };
    let start = Instant::now();
    kv.batch(batch(0)).is(0, "ok 60\n");
    let usual = start.elapsed();
    let (mut now, mut n, mut stopped) = (0, 60, 0);
    for round in 1..=40 {
        let mut child = kv.start(&["batch"]);
        child.stdin.take().unwrap().write_all(batch(round).as_bytes()).unwrap();
        // Reading the lines comes first, so most of these are in the second half.
        std::thread::sleep(usual * (round as u32 % 20) / 20);
        let _ = child.kill();
        let said = child.wait_with_output().unwrap().stdout;
        let scan = String::from_utf8(kv.run(&["scan"]).out).unwrap();
        let there: usize = scan[3..].split(' ').next().unwrap().parse().unwrap();
        let whole: String = (50..60)
            .map(|i| format!("k{}\t{there} {i} {}\n", i % 10, "v".repeat(40_000)))
            .collect();
        assert!(scan == whole, "round {round}: only a part is there");
        assert!(there == round || (there == now && said.is_empty()), "round {round}");
        n += if there == round { 60 } else { 0 };
        stopped += (there != round) as u32;
        now = there;
        n += 1;
        kv.run(&["del", "x"]).is(0, format!("ok {n}\n"));
        assert!(!kv.dir.join("minikv.db.new").exists());
    }
    assert!(stopped > 0);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, failure_persistence: None, ..Default::default() })]

    /// With large values, so that the file is made small often.
    #[test]
    fn it_still_does_what_a_map_does(
        ops in prop::collection::vec((0..8u8, 0..90_000usize, 0..10u8), 100..200),
        parts in 1..5usize,
    ) {
        let kv = Kv::new();
        let mut map = BTreeMap::new();
        let mut n = 0;
        for part in ops.chunks(ops.len().div_ceil(parts)) {
            let (mut lines, mut oks) = (String::new(), String::new());
            for (key, len, kind) in part {
                n += 1;
                let value = format!("{n}{}", "v".repeat(*len));
                if *kind < 2 {
                    map.remove(key);
                    lines += &format!("del k{key}\n");
                } else {
                    let time = if *kind == 2 { " ttl 5000" } else { "" };
                    lines += &format!("put k{key} {value}{time}\n");
                    map.insert(key, value);
                }
                oks += &format!("ok {n}\n");
            }
            kv.load(lines).is(0, oks);
            let all: String = map.iter().map(|(k, v)| format!("k{k}\t{v}\n")).collect();
            assert!(kv.run(&["scan"]).out == all.as_bytes());
            assert!(size(&kv) < 5 * MB);
        }
    }
}
