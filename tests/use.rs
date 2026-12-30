//! What `INTERFACE.md` promises, with nothing going wrong.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{command, Kv};
use proptest::prelude::*;

#[test]
fn the_example_of_the_user() {
    let kv = Kv::new();
    kv.run(&["put", "milk", "2"]).is(0, "ok 1\n");
    kv.run(&["get", "milk"]).is(0, "2\n");
}

#[test]
fn put_del_get_scan_compact() {
    let kv = Kv::new();
    kv.run(&["put", "b", "1"]).is(0, "ok 1\n");
    kv.run(&["put", "a b", ""]).is(0, "ok 2\n");
    kv.run(&["put", "b", "two words"]).is(0, "ok 3\n");
    kv.run(&["del", "never there"]).is(0, "ok 4\n");
    kv.run(&["get", "a b"]).is(0, "\n");
    kv.run(&["get", "c"]).is(1, "");
    kv.run(&["scan"]).is(0, "a b\t\nb\ttwo words\n");
    kv.run(&["del", "a b"]).is(0, "ok 5\n");
    kv.run(&["compact"]).is(0, "ok 5\n");
    kv.run(&["get", "a b"]).is(1, "");
    kv.run(&["scan"]).is(0, "b\ttwo words\n");
    kv.run(&["put", "c", "3"]).is(0, "ok 6\n");
}

#[test]
fn scan_in_parts() {
    let kv = Kv::new();
    kv.run(&["scan", "limit", "2"]).is(0, "");
    kv.run(&["scan", "after", "a"]).is(0, "");
    assert!(!kv.dir.exists());
    kv.load("put d 4\nput b 2\nput a 1\nput c 3\n");
    kv.run(&["scan", "limit", "2"]).is(0, "a\t1\nb\t2\n");
    kv.run(&["scan", "after", "b", "limit", "2"]).is(0, "c\t3\nd\t4\n");
    kv.run(&["scan", "after", "d", "limit", "2"]).is(0, "");
    kv.run(&["scan", "after", "b"]).is(0, "c\t3\nd\t4\n");
    kv.run(&["scan", "after", "b", "limit", "0001"]).is(0, "c\t3\n");
    // More than there are, and more than any number here can be.
    for limit in ["4", "5", "18446744073709551616", "99999999999999999999999999"] {
        kv.run(&["scan", "limit", limit]).is(0, "a\t1\nb\t2\nc\t3\nd\t4\n");
    }
    // The key needn't be there, or be one that can be.
    for (after, first) in [("", "a"), ("A", "a"), ("a ", "b"), ("bb", "c"), (&"b".repeat(3000), "c")] {
        let said = kv.run(&["scan", "after", after, "limit", "1"]);
        assert_eq!((said.code, &said.out[..1]), (0, first.as_bytes()), "after {after:.10}");
    }
    // What is gone doesn't take a place, and what comes later has one.
    kv.load("del a\nput b 2 ttl 1\nput bb 5\ncompact\nput aa 0 ttl 1\nput limit x\nput after y\n");
    kv.run(&[&b"put"[..], b"\xff\x01", b"z"]);
    std::thread::sleep(Duration::from_millis(1100));
    kv.run(&["scan", "limit", "2"]).is(0, "after\ty\nbb\t5\n");
    kv.run(&["scan", "after", "aa", "limit", "1"]).is(0, "after\ty\n");
    kv.run(&["scan", "after", "limit", "limit", "1"]).is(0, b"\xff\x01\tz\n");
    kv.run(&["scan", "after", "after", "limit", "1"]).is(0, "bb\t5\n");
    kv.run(&[&b"scan"[..], b"after", b"\xff"]).is(0, b"\xff\x01\tz\n");
    kv.run(&[&b"scan"[..], b"after", b"\xff\x01"]).is(0, "");
}

#[test]
fn count_all_or_those_that_start_alike() {
    let kv = Kv::new();
    let count = |prefix: &[u8], n: u32| {
        kv.run(&[b"count", prefix]).is(0, format!("{n}\n"));
        if prefix.is_empty() {
            kv.run(&["count"]).is(0, format!("{n}\n"));
        }
    };
    count(b"", 0);
    count(b"milk", 0);
    assert!(!kv.dir.exists());
    kv.load("put milk 2\nput milkshake 1\nput eggs 6\n");
    count(b"", 3);
    count(b"milk", 2);
    count(b"milks", 1);
    // Byte for byte, only from the start, and only in the keys.
    for prefix in [&b"Milk"[..], b"ilk", b"milk ", b"milkshakes", b"2", b"mi*", &[b'm'; 2000]] {
        count(prefix, 0);
    }
    // What was replaced counts once, and what is gone doesn't.
    kv.load("put milk 3\ndel eggs\ndel never\nput milk2 x ttl 1\nput milk3 x\nput milk3 y ttl 1\nput milk4 x ttl 5000\n");
    kv.run(&[&b"put"[..], b"\xff\xfe\n", b"x"]);
    std::thread::sleep(Duration::from_millis(1100));
    for _ in 0..2 {
        count(b"", 4);
        count(b"milk", 3);
        count(b"\xff", 1);
        count(b"\xfe", 0);
        assert_eq!(kv.run(&["compact"]).code, 0);
    }
}

#[test]
fn a_folder_that_is_not_there() {
    let kv = Kv::new();
    kv.run(&["get", "a"]).is(1, "");
    kv.run(&["scan"]).is(0, "");
    assert!(!kv.dir.exists());
    kv.run(&["del", "a"]).is(0, "ok 1\n");
    assert!(kv.dir.exists());

    let kv = Kv::new();
    kv.run(&["compact"]).is(0, "ok 0\n");
    kv.run(&["scan"]).is(0, "");
    let kv = Kv::new();
    kv.load("").is(0, "");
    assert!(kv.dir.exists());
    let mut kv = Kv::new();
    kv.dir.push("deep/down");
    kv.run(&["put", "a", "1"]).is(0, "ok 1\n");
}

#[test]
fn wrong_commands_do_nothing() {
    let kv = Kv::new();
    let long = "k".repeat(1025);
    let wrong: &[&[&str]] = &[
        &[],
        &["put"],
        &["put", "a"],
        &["put", "a", "b", "c"],
        &["put", "", "b"],
        &["put", &long, "b"],
        &["put", "a", "b", "ttl"],
        &["put", "a", "b", "ttl", ""],
        &["put", "a", "b", "ttl", "0"],
        &["put", "a", "b", "ttl", "1000000001"],
        &["put", "a", "b", "ttl", "99999999999999999999999"],
        &["put", "a", "b", "ttl", "+5"],
        &["put", "a", "b", "ttl", "-5"],
        &["put", "a", "b", "ttl", "1.5"],
        &["put", "a", "b", "ttl", " 5"],
        &["put", "a", "b", "TTL", "5"],
        &["put", "a", "b", "ttl", "5", "c"],
        &["put", "", "b", "ttl", "5"],
        &["swap"],
        &["swap", "a", "b"],
        &["swap", "", "b", "c"],
        &["swap", &long, "b", "c"],
        &["swap", "a", "b", "c", "ttl", "5"],
        &["del"],
        &["del", ""],
        &["get"],
        &["get", &long],
        &["scan", "a"],
        &["scan", "limit"],
        &["scan", "limit", ""],
        &["scan", "limit", "0"],
        &["scan", "limit", "00"],
        &["scan", "limit", "+1"],
        &["scan", "limit", "-1"],
        &["scan", "limit", "1.5"],
        &["scan", "limit", " 1"],
        &["scan", "limit", "a"],
        &["scan", "limit", "1", "2"],
        &["scan", "limit", "1", "after", "a"],
        &["scan", "after"],
        &["scan", "after", "a", "1"],
        &["scan", "after", "a", "limit"],
        &["scan", "after", "a", "limit", "0"],
        &["scan", "after", "a", "limit", "1", "2"],
        &["compact", "a"],
        &["count", "a", "b"],
        &["repair", "a"],
        &["backup"],
        &["backup", ""],
        &["backup", "a", "b"],
        &["load", "a"],
        &["batch", "a"],
        &["PUT", "a", "b"],
    ];
    for args in wrong {
        let said = kv.run(args);
        said.is(2, "");
        assert!(!said.err.is_empty());
    }
    assert!(!kv.dir.exists());
    let nothing = Command::new(env!("CARGO_BIN_EXE_minikv")).output().unwrap();
    assert_eq!(nothing.status.code(), Some(2));
}

#[test]
fn load_reads_values_with_spaces() {
    let kv = Kv::new();
    kv.load("put a  1 2 \nput b \ndel a\ncompact\nput a x\ty\r\nput c no line break").is(
        0,
        "ok 1\nok 2\nok 3\nok 3\nok 4\nok 5\n",
    );
    kv.run(&["scan"]).is(0, "a\tx\ty\r\nb\t\nc\tno line break\n");
}

#[test]
fn batch_makes_all_changes_at_once() {
    let kv = Kv::new();
    kv.run(&["put", "old:7", "anna"]).is(0, "ok 1\n");
    kv.batch("del old:7\nput new:7 anna\n").is(0, "ok 3\n");
    kv.run(&["scan"]).is(0, "new:7\tanna\n");
    // One after the other: the last word on a key counts. The last line break may be missing.
    kv.batch("put a 1\nput b  x y \nput a 2\nput c 1\ndel c\nput d 4 ttl 5000\nput e ").is(0, "ok 10\n");
    let all = "a\t2\nb\t x y \nd\t4\ne\t\nnew:7\tanna\n";
    kv.run(&["scan"]).is(0, all);
    kv.run(&["compact"]).is(0, "ok 10\n");
    kv.run(&["scan"]).is(0, all);
    kv.batch("").is(0, "ok 10\n");
    kv.run(&["put", "a", "3"]).is(0, "ok 11\n");

    let kv = Kv::new();
    kv.batch("").is(0, "ok 0\n");
    assert!(kv.dir.exists());
}

#[test]
fn batch_with_a_wrong_line_does_nothing() {
    let kv = Kv::new();
    for wrong in ["", "put a", "compact", "del a b", "put a b ttl 0", "get a", "batch"] {
        let said = kv.batch(format!("put a 1\n{wrong}\nput a 2\n"));
        said.is(2, "");
        assert!(said.err.contains("line 2"), "{}", said.err);
        kv.batch(format!("put a 1\n{wrong}\n")).is(2, "");
        assert!(!kv.dir.exists());
    }
    kv.batch("\n").is(2, "");
    kv.run(&["put", "a", "0"]).is(0, "ok 1\n");
    kv.batch("put a 1\nput b\n").is(2, "");
    kv.run(&["scan"]).is(0, "a\t0\n");
    kv.run(&["del", "a"]).is(0, "ok 2\n");
}

#[test]
fn a_large_batch() {
    let kv = Kv::new();
    let lines: String = (0..1000).map(|i| format!("put key{i:03} {}\n", "v".repeat(988))).collect();
    assert_eq!(lines.len(), 1_000_000);
    kv.batch(lines).is(0, "ok 1000\n");
    let big = format!("put big {}\n", "v".repeat(1_000_000));
    kv.batch(big.repeat(3)).is(0, "ok 1003\n");
    kv.batch("x".repeat(100_000_001)).is(2, "");
    assert_eq!(kv.run(&["scan"]).out.iter().filter(|&&b| b == b'\n').count(), 1001);
}

#[test]
fn a_waiting_batch_holds_up_nobody_and_shows_nothing() {
    let kv = Kv::new();
    let mut child = kv.start(&["batch"]);
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"put a batch\nput b batch\n").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    kv.run(&["scan"]).is(0, "");
    kv.run(&["put", "a", "1"]).is(0, "ok 1\n");
    drop(stdin);
    assert_eq!(child.wait_with_output().unwrap().stdout, b"ok 3\n");
    kv.run(&["scan"]).is(0, "a\tbatch\nb\tbatch\n");
}

#[test]
fn nobody_finds_a_moved_customer_twice_or_not_at_all() {
    let kv = Kv::new();
    kv.run(&["put", "old:7", "anna"]).is(0, "ok 1\n");
    std::thread::scope(|s| {
        let mover = s.spawn(|| {
            for _ in 0..40 {
                assert_eq!(kv.batch("del old:7\nput new:7 anna\n").code, 0);
                assert_eq!(kv.batch("del new:7\nput old:7 anna\n").code, 0);
            }
        });
        while !mover.is_finished() {
            let said = kv.run(&["scan"]);
            assert_eq!(said.code, 0, "{}", said.err);
            let out = String::from_utf8(said.out).unwrap();
            assert!(["old:7\tanna\n", "new:7\tanna\n"].contains(&&out[..]), "{out:?}");
        }
    });
}

#[test]
fn keys_that_end_by_themselves() {
    let kv = Kv::new();
    let start = Instant::now();
    kv.run(&["put", "old", "1"]).is(0, "ok 1\n");
    kv.run(&["put", "session", "anna", "ttl", "2"]).is(0, "ok 2\n");
    kv.load("put old 2 ttl 2\nput empty  ttl 2\nput kept x ttl 1\nput kept y\nput long z ttl 1000000000\n")
        .is(0, "ok 3\nok 4\nok 5\nok 6\nok 7\n");
    // Compacting takes the time along.
    kv.run(&["compact"]).is(0, "ok 7\n");
    let there = kv.run(&["scan"]);
    let session = kv.run(&["get", "session"]);
    let small = fs::metadata(kv.db()).unwrap().len();
    // Only a very slow machine gets here too late to say.
    if start.elapsed() < Duration::from_secs(2) {
        session.is(0, "anna\n");
        there.is(0, "empty\t\nkept\ty\nlong\tz\nold\t2\nsession\tanna\n");
    }
    std::thread::sleep(Duration::from_millis(2100));

    for _ in 0..2 {
        // What `old` had before doesn't come back.
        for key in ["session", "old", "empty"] {
            kv.run(&["get", key]).is(1, "");
        }
        kv.run(&["get", "kept"]).is(0, "y\n");
        kv.run(&["scan"]).is(0, "kept\ty\nlong\tz\n");
        kv.run(&["compact"]).is(0, "ok 7\n");
    }
    assert!(fs::metadata(kv.db()).unwrap().len() < small);
    kv.run(&["del", "session"]).is(0, "ok 8\n");
    kv.run(&["put", "old", "3"]).is(0, "ok 9\n");
    kv.run(&["scan"]).is(0, "kept\ty\nlong\tz\nold\t3\n");
}

#[test]
fn which_lines_have_a_time() {
    let kv = Kv::new();
    let lines = "put a two words ttl 5000\nput b x ttl 5 ttl 5000\nput c x ttl 5 \nput d x ttl\n\
        put e x ttl five\nput f xttl 5\nput g ttl 5\nput h x  ttl 0005000\nput ttl ttl ttl 5000\n\
        put i x TTL 5\nput j x ttl  5\nput k x\tttl 5\nput l x ttl 5\r\nput m x ttl -5\n";
    assert_eq!(kv.load(lines).code, 0);
    let expected = "a\ttwo words\nb\tx ttl 5\nc\tx ttl 5 \nd\tx ttl\ne\tx ttl five\nf\txttl 5\n\
        g\tttl 5\nh\tx \ni\tx TTL 5\nj\tx ttl  5\nk\tx\tttl 5\nl\tx ttl 5\r\nm\tx ttl -5\nttl\tttl\n";
    kv.run(&["scan"]).is(0, expected);
    // In a command, the value is what it is.
    kv.run(&["put", "a", "x ttl 1"]).is(0, "ok 15\n");
    kv.run(&["get", "a"]).is(0, "x ttl 1\n");
    kv.run(&["put", "a", "ttl", "ttl", "5000"]).is(0, "ok 16\n");
    kv.run(&["get", "a"]).is(0, "ttl\n");
}

/// `tests/old/store-1` was made before keys could end, with
/// `put a 1`, `put gone x`, `put b  two words `, `compact`, `put login x ttl 1`, `put a 3`,
/// `del gone`, `put empty ` in one `load`, and then one `put`.
#[test]
fn a_store_from_before_keys_could_end() {
    let kv = Kv::new();
    fs::create_dir(&kv.dir).unwrap();
    for name in ["minikv.db", "minikv.made"] {
        let old = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/old/store-1/").to_string() + name;
        fs::copy(old, kv.dir.join(name)).unwrap();
    }
    let all = "a\t3\nb\t two words \nempty\t\nlogin\tx ttl 1\ntab\tkey\tline\nbreak\n";
    kv.run(&["scan"]).is(0, all);
    kv.run(&["get", "login"]).is(0, "x ttl 1\n");
    kv.run(&["put", "z", "new", "ttl", "5000"]).is(0, "ok 9\n");
    kv.run(&["scan"]).is(0, format!("{all}z\tnew\n"));
    kv.run(&["compact"]).is(0, "ok 9\n");
    kv.run(&["scan"]).is(0, format!("{all}z\tnew\n"));
}

#[test]
fn load_stops_at_a_wrong_line() {
    let long_key = format!("put {} v", "k".repeat(1025));
    let long_value = format!("put k {}", "v".repeat(1_000_001));
    let endless = "put k ".to_string() + &"v".repeat(3_000_000);
    for wrong in [
        "", "put a b ttl 0", "put a b ttl 1000000001", "put a b ttl 99999999999999999999999",
        "put  v ttl 5", "put", "put a", "put  v", "del", "del ", "del a b", "compact ", "get a", " put a b",
        &long_key, &long_value, &endless,
    ] {
        let kv = Kv::new();
        let said = kv.load(format!("put a 1\n{wrong}\nput a 2\n"));
        said.is(2, "ok 1\n");
        assert!(said.err.contains("line 2"), "{}", said.err);
        kv.run(&["scan"]).is(0, "a\t1\n");
    }
}

#[test]
fn the_largest_and_strangest_keys_and_values() {
    let kv = Kv::new();
    let key: Vec<u8> = (0..1024u32).map(|i| (i % 255 + 1) as u8).collect();
    kv.run(&[&b"put"[..], &key, b"\xff\n\t"]).is(0, "ok 1\n");
    kv.run(&[&b"get"[..], &key]).is(0, b"\xff\n\t\n");

    let value: Vec<u8> = (0..1_000_000u32).map(|i| (i % 246 + 10) as u8).skip(1).chain([0]).collect();
    let value: Vec<u8> = value.into_iter().map(|b| if b == b'\n' { 0 } else { b }).collect();
    let line = [&b"put \0\xfe "[..], &value, b"\n"].concat();
    let with_time = [&line[..line.len() - 1], b" ttl 1000000000\n"].concat();
    kv.load([&line[..], &with_time, b"compact\n"].concat()).is(0, "ok 2\nok 3\nok 3\n");
    // A NUL can't be in an argument, so look at it through scan.
    let said = kv.run(&["scan"]);
    assert!(said.out.starts_with(&[&b"\0\xfe\t"[..], &value, b"\n"].concat()));
}

#[test]
fn load_answers_each_line_and_lets_others_in_while_it_waits() {
    let kv = Kv::new();
    let mut child = kv.start(&["load"]);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut say = |line: &str, answer: &str| {
        stdin.write_all(line.as_bytes()).unwrap();
        assert_eq!(stdout.next().unwrap().unwrap(), answer);
    };
    say("put a 1\n", "ok 1");
    kv.run(&["get", "a"]).is(0, "1\n");
    kv.run(&["put", "a", "2"]).is(0, "ok 2\n");
    say("put b 1\n", "ok 3");
    kv.run(&["compact"]).is(0, "ok 3\n");
    // The start of the next line has come, but not its end.
    say("del b\nput c", "ok 4");
    kv.run(&["scan"]).is(0, "a\t2\n");
    say(" 5\n", "ok 5");
    say("compact\n", "ok 5");
    kv.run(&["put", "d", "6"]).is(0, "ok 6\n");
    say("put e 7\n", "ok 7");
    drop(stdin);
    assert!(child.wait().unwrap().success());
    kv.run(&["scan"]).is(0, "a\t2\nc\t5\nd\t6\ne\t7\n");
}

#[test]
fn a_script_can_write_while_it_reads_a_scan() {
    let kv = Kv::new();
    let lines: String = (0..3000).map(|i| format!("put key{i:04} {:0100}\n", i)).collect();
    assert_eq!(kv.load(&lines).code, 0);
    // The pipe can't hold all of it, so scan is still running when the put comes.
    let mut child = command(&kv.dir, &["scan"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(out.next().unwrap().unwrap().starts_with("key0000\t"));
    kv.run(&["put", "key2999", "new"]).is(0, "ok 3001\n");
    kv.run(&["compact"]).is(0, "ok 3001\n");
    // It shows the store as it was when it started.
    assert_eq!(out.last().unwrap().unwrap(), format!("key2999\t{:0100}", 2999));
    assert!(child.wait().unwrap().success());
}

#[test]
fn many_at_the_same_time() {
    let kv = Kv::new();
    let mut numbers: Vec<u64> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let kv = &kv;
                s.spawn(move || {
                    (0..10)
                        .map(|i| {
                            if i % 4 == 0 {
                                assert_eq!(kv.run(&["compact"]).code, 0);
                                assert_eq!(kv.run(&["scan"]).code, 0);
                            }
                            let said = kv.run(&["put", &format!("{t}-{i}"), "x"]);
                            assert_eq!(said.code, 0, "{}", said.err);
                            let out = String::from_utf8(said.out).unwrap();
                            out.trim()[3..].parse().unwrap()
                        })
                        .collect::<Vec<u64>>()
                })
            })
            .collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    numbers.sort();
    assert_eq!(numbers, (1..=80).collect::<Vec<u64>>());
    assert_eq!(kv.run(&["scan"]).out.iter().filter(|&&b| b == b'\n').count(), 80);
}

#[test]
fn swap_only_replaces_the_old_value() {
    let kv = Kv::new();
    // Neither a folder nor a store is made for a `no`.
    kv.run(&["swap", "seat", "", "anna"]).is(1, "no\n");
    assert!(!kv.dir.exists());
    fs::create_dir(&kv.dir).unwrap();
    kv.run(&["swap", "seat", "", "anna"]).is(1, "no\n");
    assert_eq!(fs::read_dir(&kv.dir).unwrap().count(), 0);

    kv.run(&["put", "seat", "free"]).is(0, "ok 1\n");
    let before = fs::read(kv.db()).unwrap();
    for (key, old) in [("seat", ""), ("seat", "fre"), ("seat", "free "), ("seat", "Free"), ("sea", "free")] {
        kv.run(&["swap", key, old, "anna"]).is(1, "no\n");
    }
    assert_eq!(fs::read(kv.db()).unwrap()[8192..], before[8192..]);
    kv.run(&["swap", "seat", "free", "anna b"]).is(0, "ok 2\n");
    kv.run(&["swap", "seat", "free", "ben"]).is(1, "no\n");
    kv.run(&["get", "seat"]).is(0, "anna b\n");
    // To an empty value and back, and to the same one.
    kv.run(&["swap", "seat", "anna b", ""]).is(0, "ok 3\n");
    kv.run(&["swap", "seat", "", ""]).is(0, "ok 4\n");
    kv.run(&["compact"]).is(0, "ok 4\n");
    kv.run(&["swap", "seat", "", "x ttl 1"]).is(0, "ok 5\n");
    kv.run(&["get", "seat"]).is(0, "x ttl 1\n");
    kv.run(&["del", "seat"]).is(0, "ok 6\n");
    kv.run(&["swap", "seat", "x ttl 1", "a"]).is(1, "no\n");
    kv.run(&["swap", "seat", "", "a"]).is(1, "no\n");
    kv.run(&["put", "seat", "b"]).is(0, "ok 7\n");
    // They are commands, not lines.
    for how in ["load", "batch"] {
        kv.run_with(&[how], b"swap seat b c\n").is(2, "");
    }
    kv.run(&["scan"]).is(0, "seat\tb\n");
}

#[test]
fn swap_and_keys_that_end() {
    let kv = Kv::new();
    let start = Instant::now();
    kv.load("put a 1 ttl 2\nput b 1\nput b 2 ttl 2\n").is(0, "ok 1\nok 2\nok 3\n");
    let said = kv.run(&["swap", "a", "1", "for good"]);
    if start.elapsed() < Duration::from_secs(2) {
        said.is(0, "ok 4\n");
        std::thread::sleep(Duration::from_millis(2100));
        kv.run(&["scan"]).is(0, "a\tfor good\n");
    }
    std::thread::sleep(Duration::from_millis(2100).saturating_sub(start.elapsed()));
    for old in ["1", "2", ""] {
        kv.run(&["swap", "b", old, "3"]).is(1, "no\n");
    }
}

#[test]
fn many_swap_at_the_same_time() {
    let kv = Kv::new();
    kv.run(&["put", "count", "0"]).is(0, "ok 1\n");
    let refused: u64 = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let kv = &kv;
                s.spawn(move || {
                    let (mut done, mut refused) = (0, 0);
                    while done < 10 {
                        let old = String::from_utf8(kv.run(&["get", "count"]).out).unwrap();
                        let old = old.trim();
                        let new = (old.parse::<u64>().unwrap() + 1).to_string();
                        let said = kv.run(&["swap", "count", old, &new]);
                        match said.code {
                            0 => done += 1,
                            _ => { said.is(1, "no\n"); refused += 1 }
                        }
                    }
                    refused
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).sum()
    });
    // None of them has overwritten what another had just written.
    kv.run(&["get", "count"]).is(0, "80\n");
    kv.run(&["put", "last", "x"]).is(0, "ok 82\n");
    assert!(refused > 0);
}

#[test]
fn compact_makes_the_file_small_and_keeps_its_rights() {
    let kv = Kv::new();
    let value = "v".repeat(1000);
    let lines: String = (0..800).map(|i| format!("put key{} {value}\n", i % 10)).collect();
    kv.load(lines + "del key3\n");
    // Not so much that it gets small without being asked.
    assert!(fs::metadata(kv.db()).unwrap().len() > 800_000);
    fs::set_permissions(kv.db(), fs::Permissions::from_mode(0o600)).unwrap();
    let before = kv.run(&["scan"]).out;
    kv.run(&["compact"]).is(0, "ok 801\n");
    let after = fs::metadata(kv.db()).unwrap();
    assert!(after.len() < 20_000);
    assert_eq!(after.permissions().mode() & 0o777, 0o600);
    kv.run(&["scan"]).is(0, before);
}

#[test]
fn a_hundred_thousand_keys() {
    let kv = Kv::new();
    let lines: String = (0..100_000).map(|i| format!("put key{i:06} value {i}\n")).collect();
    let said = kv.load(lines);
    assert_eq!(said.code, 0);
    assert!(said.out.ends_with(b"\nok 100000\n"));
    kv.run(&["get", "key077777"]).is(0, "value 77777\n");
    kv.run(&["put", "key077777", "x"]).is(0, "ok 100001\n");
    kv.run(&["compact"]).is(0, "ok 100001\n");
    let expected: String = (0..100_000)
        .map(|i| match i {
            77_777 => "key077777\tx\n".into(),
            _ => format!("key{i:06}\tvalue {i}\n"),
        })
        .collect();
    assert!(kv.run(&["scan"]).out == expected.as_bytes());
}

#[derive(Clone, Debug)]
enum Op {
    /// Whether it ends some time, but not during the test.
    Put(Vec<u8>, Vec<u8>, bool),
    Del(Vec<u8>),
    /// Whether it says the right old value.
    Swap(Vec<u8>, Vec<u8>, bool),
    Compact,
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    // Few different keys, so that they are replaced and deleted often. No NUL: they are arguments.
    let key = || prop::collection::vec(prop::sample::select(&b"ab\xff\x01\t"[..]), 1..3);
    let value = prop::collection::vec(prop::num::u8::ANY.prop_filter("", |&b| b != 0 && b != 10), 0..40);
    let op = prop_oneof![
        6 => (key(), value.clone(), any::<bool>()).prop_map(|(k, v, ends)| Op::Put(k, v, ends)),
        3 => (key(), value, any::<bool>()).prop_map(|(k, v, right)| Op::Swap(k, v, right)),
        3 => key().prop_map(Op::Del),
        1 => Just(Op::Compact),
    ];
    prop::collection::vec(op, 1..25)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, failure_persistence: None, ..Default::default() })]

    /// The store says the same as a map in memory, command by command, with one `load` and with one `batch`.
    #[test]
    fn it_does_what_a_map_does(ops in ops()) {
        let (single, loaded, batched) = (Kv::new(), Kv::new(), Kv::new());
        let mut map = BTreeMap::new();
        let (mut n, mut lines, mut oks, mut batch) = (0, Vec::new(), String::new(), Vec::new());
        for op in &ops {
            if let Op::Swap(k, v, right) = op {
                let old = map.get(k).filter(|_| *right).map_or(v.clone(), |&old: &&Vec<u8>| old.clone());
                let said = single.run(&[&b"swap"[..], k, &old, v]);
                if map.get(k) != Some(&&old) {
                    said.is(1, "no\n");
                    continue;
                }
                n += 1;
                said.is(0, format!("ok {n}\n"));
                map.insert(k, v);
                // The others can only do it with `put`.
                let line = [b"put ", &k[..], b" ", v, b"\n"].concat();
                oks += &format!("ok {n}\n");
                lines.extend(&line);
                batch.extend(&line);
                continue;
            }
            let args: Vec<&[u8]> = match op {
                Op::Put(k, v, ends) => {
                    map.insert(k, v);
                    let time: &[&[u8]] = if *ends { &[b"ttl", b"5000"] } else { &[] };
                    [&[&b"put"[..], k, v], time].concat()
                }
                Op::Del(k) => { map.remove(k); vec![b"del", k] }
                Op::Swap(..) => unreachable!(),
                Op::Compact => vec![b"compact"],
            };
            n += (args.len() > 1) as u64;
            oks += &format!("ok {n}\n");
            let line = [args.join(&b' '), b"\n".to_vec()].concat();
            if args.len() > 1 { batch.extend(&line); }
            lines.extend(line);
            single.run(&args).is(0, format!("ok {n}\n"));
            let key = args.get(1).copied().unwrap_or(b"a");
            match map.get(&key.to_vec()) {
                Some(v) => single.run(&[b"get", key]).is(0, [&v[..], b"\n"].concat()),
                None => single.run(&[b"get", key]).is(1, ""),
            }
        }
        loaded.load(lines).is(0, oks);
        batched.batch(batch).is(0, format!("ok {n}\n"));
        let all: Vec<u8> = map.iter().flat_map(|(k, v)| [&k[..], b"\t", v, b"\n"].concat()).collect();
        single.run(&["scan"]).is(0, &all);
        loaded.run(&["scan"]).is(0, &all);
        batched.run(&["scan"]).is(0, &all);
        let (mut parts, mut last) = (Vec::new(), None);
        loop {
            let after = last.as_ref().map_or(vec![], |key: &Vec<u8>| vec![&b"after"[..], key]);
            let said = single.run(&[&[&b"scan"[..]], &after[..], &[b"limit", b"2"]].concat());
            let next: Vec<_> = map.iter().filter(|(k, _)| last.as_ref().is_none_or(|last| **k > last)).take(2).collect();
            said.is(0, next.iter().flat_map(|(k, v)| [&k[..], b"\t", v, b"\n"].concat()).collect::<Vec<u8>>());
            parts.extend(said.out);
            let Some((key, _)) = next.last() else { break };
            last = Some(key.to_vec());
        }
        assert_eq!(parts, all);
        single.run(&["count"]).is(0, format!("{}\n", map.len()));
        let alike = map.keys().filter(|key| key.starts_with(b"a")).count();
        single.run(&["count", "a"]).is(0, format!("{alike}\n"));
    }
}
