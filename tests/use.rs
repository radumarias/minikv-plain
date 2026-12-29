//! What `INTERFACE.md` promises, with nothing going wrong.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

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
        &["del"],
        &["del", ""],
        &["get"],
        &["get", &long],
        &["scan", "a"],
        &["compact", "a"],
        &["load", "a"],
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
fn load_stops_at_a_wrong_line() {
    let long_key = format!("put {} v", "k".repeat(1025));
    let long_value = format!("put k {}", "v".repeat(1_000_001));
    let endless = "put k ".to_string() + &"v".repeat(3_000_000);
    for wrong in [
        "", "put", "put a", "put  v", "del", "del ", "del a b", "compact ", "get a", " put a b",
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
    kv.load([&line[..], &line, b"compact\n"].concat()).is(0, "ok 2\nok 3\nok 3\n");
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
fn compact_makes_the_file_small_and_keeps_its_rights() {
    let kv = Kv::new();
    let value = "v".repeat(1000);
    let lines: String = (0..1000).map(|i| format!("put key{} {value}\n", i % 10)).collect();
    kv.load(lines + "del key3\n");
    assert!(fs::metadata(kv.db()).unwrap().len() > 1_000_000);
    fs::set_permissions(kv.db(), fs::Permissions::from_mode(0o600)).unwrap();
    let before = kv.run(&["scan"]).out;
    kv.run(&["compact"]).is(0, "ok 1001\n");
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
    Put(Vec<u8>, Vec<u8>),
    Del(Vec<u8>),
    Compact,
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    // Few different keys, so that they are replaced and deleted often. No NUL: they are arguments.
    let key = || prop::collection::vec(prop::sample::select(&b"ab\xff\x01\t"[..]), 1..3);
    let value = prop::collection::vec(prop::num::u8::ANY.prop_filter("", |&b| b != 0 && b != 10), 0..40);
    let op = prop_oneof![
        6 => (key(), value).prop_map(|(k, v)| Op::Put(k, v)),
        3 => key().prop_map(Op::Del),
        1 => Just(Op::Compact),
    ];
    prop::collection::vec(op, 1..25)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, failure_persistence: None, ..Default::default() })]

    /// The store says the same as a map in memory, command by command and with one `load`.
    #[test]
    fn it_does_what_a_map_does(ops in ops()) {
        let (single, loaded) = (Kv::new(), Kv::new());
        let mut map = BTreeMap::new();
        let (mut n, mut lines, mut oks) = (0, Vec::new(), String::new());
        for op in &ops {
            let args: Vec<&[u8]> = match op {
                Op::Put(k, v) => { map.insert(k, v); vec![b"put", k, v] }
                Op::Del(k) => { map.remove(k); vec![b"del", k] }
                Op::Compact => vec![b"compact"],
            };
            n += (args.len() > 1) as u64;
            oks += &format!("ok {n}\n");
            lines.extend([args.join(&b' '), b"\n".to_vec()].concat());
            single.run(&args).is(0, format!("ok {n}\n"));
            let key = args.get(1).copied().unwrap_or(b"a");
            match map.get(&key.to_vec()) {
                Some(v) => single.run(&[b"get", key]).is(0, [&v[..], b"\n"].concat()),
                None => single.run(&[b"get", key]).is(1, ""),
            }
        }
        loaded.load(lines).is(0, oks);
        let all: Vec<u8> = map.iter().flat_map(|(k, v)| [&k[..], b"\t", v, b"\n"].concat()).collect();
        single.run(&["scan"]).is(0, &all);
        loaded.run(&["scan"]).is(0, &all);
    }
}
