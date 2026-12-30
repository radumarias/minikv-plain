//! Damaged files, killed programs, power failures and full disks.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use common::{command, Kv};

const LOG: usize = 8192;

/// A store with some history: made, compacted, changed again.
fn used() -> Kv {
    let kv = Kv::new();
    kv.load("put a 1\nput b 2\nput a 3\ncompact\n").is(0, "ok 1\nok 2\nok 3\nok 3\n");
    kv.run(&["put", "c", "4"]).is(0, "ok 4\n");
    kv.run(&["del", "b"]).is(0, "ok 5\n");
    kv.run(&["put", "d", "6", "ttl", "1000000000"]).is(0, "ok 6\n");
    kv
}
const USED: &str = "a\t3\nc\t4\nd\t6\n";

/// Nothing may use a damaged store, and nothing may change it.
#[track_caller]
fn refuses(kv: &Kv, what: &str) {
    let before = fs::read(kv.db()).ok();
    for args in [
        &["scan"][..], &["scan", "limit", "1"], &["scan", "after", "x"], &["count"], &["count", "a"], &["get", "a"], &["put", "a", "9"], &["swap", "a", "3", "9"], &["swap", "a", "9", "3"],
        &["compact"], &["load"], &["batch"],
    ] {
        let said = kv.run(args);
        assert_eq!(said.code, 3, "{what}, {args:?}");
        assert!(said.out.is_empty() && !said.err.is_empty(), "{what}, {args:?}");
    }
    assert_eq!(fs::read(kv.db()).ok(), before, "{what}");
}

/// Every place in the log, and those in the heads that aren't all the same.
fn places(len: usize) -> impl Iterator<Item = usize> {
    (0..len).filter(|&i| i >= LOG || i % 4096 < 42 || i % 4096 > 4084 || i % 511 == 0)
}

#[test]
fn a_changed_byte_is_never_a_wrong_answer() {
    let kv = used();
    let good = fs::read(kv.db()).unwrap();
    let mut told = 0;
    for at in places(good.len()) {
        for flip in [1, 0x80] {
            let mut bad = good.clone();
            bad[at] ^= flip;
            fs::write(kv.db(), &bad).unwrap();
            let said = kv.run(&["scan"]);
            if said.code == 3 {
                assert!(said.out.is_empty());
                told += 1;
            } else {
                // Only the newest head can be made again from the log.
                assert!(at < LOG, "byte {at}");
                said.is(0, USED);
                kv.run(&["put", "e", "7"]).is(0, "ok 7\n");
                kv.run(&["scan"]).is(0, format!("{USED}e\t7\n"));
            }
        }
    }
    assert!(told > 100);
    for at in [LOG, good.len() - 1, 100] {
        let mut bad = good.clone();
        bad[at] ^= 4;
        // Both heads, so that nothing can be made again.
        bad[4096 + at % 4096] ^= if at < LOG { 4 } else { 0 };
        fs::write(kv.db(), &bad).unwrap();
        refuses(&kv, &format!("byte {at}"));
    }
}

#[test]
fn a_file_that_was_cut_off_or_wiped_is_damaged() {
    let kv = used();
    let good = fs::read(kv.db()).unwrap();
    for len in places(good.len()) {
        fs::write(kv.db(), &good[..len]).unwrap();
        assert_eq!(kv.run(&["scan"]).code, 3, "{len} bytes");
    }
    for len in [0, 5000, LOG, good.len() - 1] {
        fs::write(kv.db(), &good[..len]).unwrap();
        refuses(&kv, &format!("{len} bytes"));
        let mut wiped = good.clone();
        wiped[len..].fill(0);
        fs::write(kv.db(), &wiped).unwrap();
        refuses(&kv, &format!("zeros from {len}"));
    }
    fs::write(kv.db(), "something else entirely\n".repeat(1000)).unwrap();
    refuses(&kv, "another file");
}

#[test]
fn a_file_that_is_gone_is_not_a_new_store() {
    let kv = used();
    fs::remove_file(kv.db()).unwrap();
    refuses(&kv, "no file");

    let kv = Kv::new();
    fs::write(&kv.dir, "a file, not a folder").unwrap();
    refuses(&kv, "not a folder");
}

/// What can be on the disk when the power goes during a write, played through state by state.
#[test]
fn power_failure_during_a_load() {
    power_failure_during("load");
}

#[test]
fn power_failure_during_a_batch() {
    power_failure_during("batch");
}

fn power_failure_during(command: &str) {
    let kv = used();
    let before = fs::read(kv.db()).unwrap();
    let old = USED.to_string();
    assert_eq!(kv.run_with(&[command], b"put a new\nput e 8\n").code, 0);
    let after = fs::read(kv.db()).unwrap();
    let new = "a\tnew\nc\t4\nd\t6\ne\t8\n".to_string();

    // First the records: any part of them, and any part of that still zeros. The heads are old.
    for len in before.len()..=after.len() {
        for zeros in [0, 1, 30] {
            let mut disk = [&before[..], &after[before.len()..len]].concat();
            let from = before.len().max(len.saturating_sub(zeros));
            disk[from..].fill(0);
            fs::write(kv.db(), &disk).unwrap();
            kv.run(&["scan"]).is(0, &old);
            kv.run(&["put", "z", ""]).is(0, "ok 7\n");
            kv.run(&["scan"]).is(0, format!("{old}z\t\n"));
        }
    }

    // Then the head, over the older one. All records are there.
    let place = if before[..4096] == after[..4096] { 4096 } else { 0 };
    let mut mixed = 0;
    for cut in 0..=4096 {
        if (50..=4080).contains(&cut) && cut % 512 != 0 {
            continue;
        }
        for front_is_new in [true, false] {
            let mut disk = after.clone();
            let part = if front_is_new { place + cut..place + 4096 } else { place..place + cut };
            disk[part.clone()].copy_from_slice(&before[part]);
            fs::write(kv.db(), &disk).unwrap();
            let said = kv.run(&["scan"]);
            let (now, n) = if said.out == old.as_bytes() { (&old, 7) } else { (&new, 9) };
            mixed += (disk != after && n == 9) as u32;
            said.is(0, now);
            kv.run(&["put", "z", ""]).is(0, format!("ok {n}\n"));
            kv.run(&["scan"]).is(0, format!("{now}z\t\n"));
        }
    }
    assert!(mixed > 50);
}

/// A batch was cut off, and then the head from before it got damaged too.
#[test]
fn half_a_batch_is_never_taken_for_done() {
    let kv = used();
    let before = fs::read(kv.db()).unwrap();
    kv.batch("put a new\ndel c\nput e 8\n").is(0, "ok 9\n");
    let after = fs::read(kv.db()).unwrap();
    let newest = if before[16] > before[4096 + 16] { 0 } else { 4096 };
    let mut refused = 0;
    for len in before.len()..=after.len() {
        let mut disk = [&before[..], &after[before.len()..len]].concat();
        disk[newest..newest + 4096].fill(0);
        fs::write(kv.db(), &disk).unwrap();
        if len == before.len() {
            kv.run(&["scan"]).is(0, USED);
        } else if len == after.len() {
            kv.run(&["scan"]).is(0, "a\tnew\nd\t6\ne\t8\n");
        } else {
            kv.run(&["scan"]).is(3, "");
            refused += 1;
        }
    }
    assert!(refused > 60);
}

#[test]
fn killed_during_a_batch() {
    let kv = Kv::new();
    let value = "v".repeat(100);
    let batch = |round: u32| -> String {
        (0..1000).map(|i| format!("put k{i:03} {round} {value}\n")).collect()
    };
    kv.batch(batch(0)).is(0, "ok 1000\n");
    let start = Instant::now();
    kv.batch(batch(0)).is(0, "ok 2000\n");
    let usual = start.elapsed();
    let (mut now, mut n, mut stopped) = (0, 2000, 0);
    for round in 1..=40 {
        let mut child = kv.start(&["batch"]);
        child.stdin.take().unwrap().write_all(batch(round).as_bytes()).unwrap();
        std::thread::sleep(usual * round / 40);
        let _ = child.kill();
        let said = child.wait_with_output().unwrap().stdout;
        let scan = String::from_utf8(kv.run(&["scan"]).out).unwrap();
        let there: u32 = scan[5..].split(' ').next().unwrap().parse().unwrap();
        let whole: String =
            (0..1000).map(|i| format!("k{i:03}\t{there} {value}\n")).collect();
        assert!(scan == whole, "round {round}: only a part is there");
        assert!(there == round || (there == now && said.is_empty()), "round {round}");
        n += if there == round { 1000 } else { 0 };
        stopped += (there != round) as u32;
        now = there;
        kv.run(&["compact"]).is(0, format!("ok {n}\n"));
    }
    assert!(stopped > 0);
}

#[test]
fn the_newest_head_is_lost_after_the_write() {
    let kv = used();
    let good = fs::read(kv.db()).unwrap();
    let round = |place: usize| good[place + 16];
    let (newest, older) = if round(0) > round(4096) { (0, 4096) } else { (4096, 0) };
    let without = |place: usize| {
        let mut disk = good.clone();
        disk[place..place + 4096].fill(0);
        disk
    };
    fs::write(kv.db(), without(newest)).unwrap();
    kv.run(&["scan"]).is(0, USED);
    kv.run(&["compact"]).is(0, "ok 6\n");
    kv.run(&["scan"]).is(0, USED);

    // Without the older one, it can't be told whether a newer one was there.
    fs::write(kv.db(), without(older)).unwrap();
    refuses(&kv, "older head");
    // Nor with the newest one and its record gone.
    let mut disk = without(newest);
    disk.truncate(good.len() - 1);
    fs::write(kv.db(), &disk).unwrap();
    refuses(&kv, "newest head and record");
}

#[test]
fn a_new_store_or_compact_that_was_interrupted() {
    let kv = Kv::new();
    fs::create_dir(&kv.dir).unwrap();
    fs::write(kv.dir.join("minikv.db.new"), "half").unwrap();
    kv.run(&["scan"]).is(0, "");
    kv.run(&["put", "a", "1"]).is(0, "ok 1\n");
    // As if it was killed before it made this one.
    fs::remove_file(kv.dir.join("minikv.made")).unwrap();
    fs::write(kv.dir.join("minikv.db.new"), "half").unwrap();
    kv.run(&["get", "a"]).is(0, "1\n");
    kv.run(&["put", "a", "2"]).is(0, "ok 2\n");
    assert!(!kv.dir.join("minikv.db.new").exists());
    fs::remove_file(kv.db()).unwrap();
    refuses(&kv, "no file");
}

#[test]
fn killed_while_it_loads() {
    let kv = Kv::new();
    let mut done = 0;
    for round in 0..15 {
        let mut child = command(&kv.dir, &["load"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let feeder = std::thread::spawn(move || {
            for i in done + 1.. {
                let compact = if i % 700 == 0 { "compact\n" } else { "" };
                let line = format!("put k{:03} {i}\n{compact}", i % 500);
                if stdin.write_all(line.as_bytes()).is_err() {
                    return;
                }
            }
        });
        let mut said = done;
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            said = line[3..].parse().unwrap();
            if said > done + 100 + round * 137 {
                let _ = child.kill();
            }
        }
        child.wait().unwrap();
        feeder.join().unwrap();

        // `n` writes are there, not fewer than it said, and just as they were made.
        let next = kv.run(&["put", "last", "x"]);
        let next: u64 = String::from_utf8(next.out).unwrap().trim()[3..].parse().unwrap();
        let n = next - 1;
        assert!(n >= said, "{n} are there, but it said ok to {said}");
        let mut expected: Vec<String> = (n.saturating_sub(499).max(1)..=n)
            .map(|i| format!("k{:03}\t{}\n", i % 500, newest_value(i, &kv)))
            .collect();
        expected.sort();
        expected.push("last\tx\n".into());
        kv.run(&["scan"]).is(0, expected.concat());
        done = next;
        // This number went to `last`, so the key whose turn it was still has its older value.
        fs::write(kv.dir.join("skipped"), format!("{}{next}\n", skipped(&kv))).unwrap();
    }
}

fn skipped(kv: &Kv) -> String {
    fs::read_to_string(kv.dir.join("skipped")).unwrap_or_default()
}

/// The value under the key of write `i`, if that write was the `put last` between two rounds.
fn newest_value(i: u64, kv: &Kv) -> u64 {
    if skipped(kv).lines().any(|n| n.parse() == Ok(i)) {
        i - 500
    } else {
        i
    }
}

#[test]
fn a_full_disk() {
    let kv = used();
    let before = fs::read(kv.db()).unwrap();
    // A limit on the size of files, in blocks of 1024 bytes, stands in for it.
    let limited = |args: &[&str], input: &str| {
        let mut child = Command::new("bash")
            .args(["-c", "trap '' XFSZ; ulimit -f 20; exec \"$@\"", "bash"])
            .args([env!("CARGO_BIN_EXE_minikv").as_ref(), kv.dir.as_os_str()])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let done = child.wait_with_output().unwrap();
        (done.status.code(), String::from_utf8(done.stdout).unwrap())
    };
    let big = format!("put e {}\n", "x".repeat(30_000));
    assert_eq!(limited(&["load"], &big), (Some(3), String::new()));
    kv.run(&["scan"]).is(0, USED);
    // The first line would have had enough room.
    assert_eq!(limited(&["batch"], &format!("put a 9\n{big}")), (Some(3), String::new()));
    kv.run(&["scan"]).is(0, USED);
    kv.run(&["put", "e", "7"]).is(0, "ok 7\n");
    assert!(fs::metadata(kv.db()).unwrap().len() < before.len() as u64 + 100);

    kv.load(&big).is(0, "ok 8\n");
    let whole = kv.run(&["scan"]).out;
    assert_eq!(limited(&["compact"], ""), (Some(3), String::new()));
    assert!(!kv.dir.join("minikv.db.new").exists());
    kv.run(&["scan"]).is(0, whole);
}

#[test]
fn output_that_can_not_be_written() {
    let kv = used();
    // The second `swap` comes too late and has a `no` to say.
    let swap = &["swap", "a", "1", "2"][..];
    for args in [&["scan"][..], &["count"], &["get", "a"], &["put", "a", "1"], swap, swap] {
        let full = fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
        let done = command(&kv.dir, args).stdout(full).output().unwrap();
        assert_eq!(done.status.code(), Some(3), "{args:?}");
    }
}
