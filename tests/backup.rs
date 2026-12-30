//! `backup` makes a whole copy or none.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{command, Kv, Said};

/// The folder that the stores of a test are in, and a path for a copy.
fn beside(kv: &Kv, name: &str) -> (PathBuf, String) {
    let path = kv.dir.parent().unwrap().join(name);
    let text = path.to_str().unwrap().to_string();
    (path, text)
}

fn run(dir: &Path, args: &[&str]) -> Said {
    let done = command(dir, args).output().unwrap();
    Said { code: done.status.code().unwrap(), out: done.stdout, err: String::from_utf8(done.stderr).unwrap() }
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = fs::read_dir(dir).unwrap().map(|file| file.unwrap().path());
    files.map(|path| (path.clone(), fs::read(path).unwrap())).collect()
}

fn names(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

#[test]
fn the_example_of_the_user() {
    let kv = Kv::new();
    for i in 1..=10 {
        kv.run(&["put", &format!("k{i}"), &format!("value {i}")]).is(0, format!("ok {i}\n"));
    }
    let before = files(&kv.dir);
    let (monday, name) = beside(&kv, "monday");
    kv.run(&["backup", &name]).is(0, "ok 10\n");
    assert!(files(&kv.dir) == before);
    assert_eq!(names(kv.dir.parent().unwrap()), ["monday", "shop"]);
    run(&monday, &["get", "k3"]).is(0, "value 3\n");

    // Each goes its own way from here.
    let all = kv.run(&["scan"]).out;
    kv.run(&["del", "k3"]).is(0, "ok 11\n");
    run(&monday, &["scan"]).is(0, &all);
    run(&monday, &["put", "k3", "new"]).is(0, "ok 11\n");
    run(&monday, &["swap", "k3", "new", "newer"]).is(0, "ok 12\n");
    run(&monday, &["compact"]).is(0, "ok 12\n");
    kv.run(&["get", "k3"]).is(1, "");
    // A copy of a copy, and with a slash at the end.
    let (tuesday, name) = beside(&kv, "tuesday/");
    run(&monday, &["backup", &name]).is(0, "ok 12\n");
    run(&tuesday, &["get", "k3"]).is(0, "newer\n");
    // From where one is.
    let mut here = command(Path::new("shop"), &["backup", "here"]);
    assert!(here.current_dir(kv.dir.parent().unwrap()).output().unwrap().status.success());
    run(&beside(&kv, "here").0, &["get", "k4"]).is(0, "value 4\n");
}

#[test]
fn whatever_the_store_looks_like() {
    let kv = Kv::new();
    let mut i = 0;
    let mut same = |n: u32| {
        i += 1;
        let (copy, name) = beside(&kv, &i.to_string());
        let before = files(&kv.dir);
        kv.run(&["backup", &name]).is(0, format!("ok {n}\n"));
        assert!(files(&kv.dir) == before);
        run(&copy, &["scan"]).is(0, kv.run(&["scan"]).out);
        run(&copy, &["repair"]).is(0, format!("ok {n}\n"));
        run(&copy, &["put", "z", "1"]).is(0, format!("ok {}\n", n + 1));
        copy
    };
    kv.run(&["compact"]).is(0, "ok 0\n");
    same(0);
    kv.load("put a 1\nput b 2\nput a 3\nput c 4\ndel c\n");
    same(5);
    kv.batch("put d 6\nput e 7\n");
    same(7);
    kv.run(&["compact"]).is(0, "ok 7\n");
    same(7);
    kv.run(&["put", "f", "eight"]);
    // What `compact` left still belongs together in the copy.
    let copy = same(8);
    let db = copy.join("minikv.db");
    let mut bytes = fs::read(&db).unwrap();
    let at = bytes.windows(5).position(|part| part == b"eight").unwrap();
    bytes[at] = b'x';
    fs::write(&db, &bytes).unwrap();
    run(&copy, &["repair"]).is(0, "ok 7\n");
    // The rest of a write that was killed, and a head that was.
    let good = fs::read(kv.db()).unwrap();
    fs::write(kv.db(), [&good[..], b"half"].concat()).unwrap();
    same(8);
    let newest = if good[16] > good[4096 + 16] { 0 } else { 4096 };
    let mut bytes = good.clone();
    bytes[newest..newest + 4096].fill(0);
    fs::write(kv.db(), bytes).unwrap();
    same(8);
    kv.load("del a\ndel b\ndel d\ndel e\ndel f\ncompact\n");
    same(13);
}

#[test]
fn keys_end_at_the_same_moment() {
    let kv = Kv::new();
    let start = Instant::now();
    kv.load("put a 1 ttl 3\nput b 1\nput b 2 ttl 3\nput c 1 ttl 5000\n");
    std::thread::sleep(Duration::from_millis(1500));
    let (copy, name) = beside(&kv, "copy");
    kv.run(&["backup", &name]).is(0, "ok 4\n");
    let said = run(&copy, &["scan"]);
    if start.elapsed() < Duration::from_secs(3) {
        said.is(0, "a\t1\nb\t2\nc\t1\n");
    }
    std::thread::sleep(Duration::from_millis(3100).saturating_sub(start.elapsed()));
    run(&copy, &["scan"]).is(0, "c\t1\n");
}

#[test]
fn nothing_is_overwritten() {
    let kv = Kv::new();
    kv.run(&["put", "a", "1"]);
    let parent = kv.dir.parent().unwrap();
    fs::create_dir(parent.join("empty")).unwrap();
    fs::write(parent.join("file"), "mine").unwrap();
    symlink("nowhere", parent.join("link")).unwrap();
    symlink("empty", parent.join("other")).unwrap();
    let before = names(parent);
    for name in ["empty", "empty/", "file", "link", "link/", "other", "shop", "shop/minikv.db", ".", "/", "empty/..", "nowhere/copy", "file/copy"] {
        let (_, name) = beside(&kv, name);
        let said = kv.run(&["backup", &name]);
        said.is(3, "");
        assert!(!said.err.is_empty());
        assert_eq!(names(parent), before, "{name}");
    }
    assert_eq!(fs::read(parent.join("file")).unwrap(), b"mine");
    assert!(names(&parent.join("empty")).is_empty());
    kv.run(&["get", "a"]).is(0, "1\n");
    kv.run(&["backup", ""]).is(2, "");
}

#[test]
fn only_from_a_store_that_is_fine() {
    let kv = Kv::new();
    let parent = kv.dir.parent().unwrap();
    let (_, copy) = beside(&kv, "copy");
    kv.run(&["backup", &copy]).is(3, "");
    assert!(names(parent).is_empty());
    fs::create_dir(&kv.dir).unwrap();
    kv.run(&["backup", &copy]).is(3, "");
    kv.load("put a one\nput b 2\n");
    let mut bytes = fs::read(kv.db()).unwrap();
    bytes[8192 + 24] ^= 1;
    fs::write(kv.db(), &bytes).unwrap();
    kv.run(&["backup", &copy]).is(3, "");
    fs::remove_file(kv.db()).unwrap();
    kv.run(&["backup", &copy]).is(3, "");
    assert_eq!(names(parent), ["shop"]);
}

#[test]
fn nobody_else_may_read_the_copy() {
    let kv = Kv::new();
    kv.run(&["put", "a", "1"]);
    for (i, (dir, file, new_dir, new_file)) in
        [(0o700, 0o644, 0o700, 0o644), (0o750, 0o600, 0o750, 0o600), (0o500, 0o444, 0o700, 0o644)].iter().enumerate()
    {
        fs::set_permissions(kv.db(), fs::Permissions::from_mode(*file)).unwrap();
        fs::set_permissions(&kv.dir, fs::Permissions::from_mode(*dir)).unwrap();
        let (copy, name) = beside(&kv, &i.to_string());
        kv.run(&["backup", &name]).is(0, "ok 1\n");
        fs::set_permissions(&kv.dir, fs::Permissions::from_mode(0o700)).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&copy), mode(&copy.join("minikv.db"))), (*new_dir, *new_file));
        run(&copy, &["put", "a", "2"]).is(0, "ok 2\n");
    }
}

#[test]
fn a_full_disk() {
    let kv = Kv::new();
    kv.load(format!("put a {}\nput b 2\n", "x".repeat(30_000)));
    let (_, copy) = beside(&kv, "copy");
    let mut limited = Command::new("bash");
    limited.args(["-c", "trap '' XFSZ; ulimit -f 20; exec \"$@\"", "bash", env!("CARGO_BIN_EXE_minikv")]);
    let done = limited.arg(&kv.dir).args(["backup", &copy]).output().unwrap();
    assert_eq!((done.status.code(), &done.stdout[..]), (Some(3), &b""[..]));
    assert_eq!(names(kv.dir.parent().unwrap()), ["shop"]);
}

/// The copy is there as a whole or not at all, and what is left under another name is no store.
#[test]
fn killed_while_it_copies() {
    let kv = Kv::new();
    let lines: String = (1..=300).map(|i| format!("put k{i:03} {i} {}\n", "v".repeat(30_000))).collect();
    assert_eq!(kv.load(lines).code, 0);
    let all = kv.run(&["scan"]).out;
    let start = Instant::now();
    kv.run(&["backup", &beside(&kv, "first").1]).is(0, "ok 300\n");
    let usual = start.elapsed();
    let (copy, name) = beside(&kv, "copy");
    let (mut without, mut with, mut parts) = (0, 0, 0);
    for round in 0..60 {
        let mut child = kv.start(&["backup", &name]);
        std::thread::sleep(usual * round / 50);
        let _ = child.kill();
        let said = child.wait_with_output().unwrap().stdout;
        if copy.exists() {
            assert!(run(&copy, &["scan"]).out == all);
            fs::remove_dir_all(&copy).unwrap();
            with += 1;
        } else {
            assert!(said.is_empty());
            without += 1;
        }
        let part = beside(&kv, "copy.part-1").0;
        if part.exists() {
            // Either whole, or nobody can use it. If it was stopped at once, there is nothing in it.
            let said = run(&part, &["scan"]);
            assert!(said.code == 3 || said.out == all || names(&part).is_empty());
            parts += 1;
            if round % 2 == 0 {
                // It is in nobody's way.
                kv.run(&["backup", &name]).is(0, "ok 300\n");
                fs::remove_dir_all(&copy).unwrap();
            }
            fs::remove_dir_all(&part).unwrap();
        }
    }
    assert!(without > 0 && with > 0 && parts > 0, "{without} {with} {parts}");
}

#[test]
fn while_others_write() {
    let kv = Kv::new();
    kv.run(&["put", "n", "1"]).is(0, "ok 1\n");
    let mut load = kv.start(&["load"]);
    let mut stdin = load.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        for i in 2..=4000 {
            // So much that the files are made small meanwhile.
            writeln!(stdin, "put n {i}\nput big {}", "v".repeat(3000)).unwrap();
        }
    });
    let reader = std::thread::spawn(move || load.wait_with_output().unwrap());
    let mut copies = 0;
    while !reader.is_finished() {
        let (copy, name) = beside(&kv, &format!("copy{copies}"));
        let said = kv.run(&["backup", &name]);
        assert_eq!(said.code, 0, "{}", said.err);
        // `n` is written with each second number.
        let n: u64 = String::from_utf8(said.out).unwrap()[3..].trim().parse().unwrap();
        run(&copy, &["get", "n"]).is(0, format!("{}\n", n / 2 + 1));
        run(&copy, &["del", "n"]).is(0, format!("ok {}\n", n + 1));
        copies += 1;
    }
    writer.join().unwrap();
    let done = reader.join().unwrap();
    assert!(done.status.success() && done.stdout.ends_with(b"\nok 7999\n"));
    assert!(copies > 3, "{copies}");
}

#[test]
fn two_with_the_same_name_at_the_same_time() {
    let kv = Kv::new();
    kv.load(format!("put a {}\n", "x".repeat(900_000)));
    for round in 0..10 {
        let (copy, name) = beside(&kv, &round.to_string());
        let children: Vec<_> = (0..4).map(|_| kv.start(&["backup", &name])).collect();
        let codes: Vec<_> = children.into_iter().map(|child| child.wait_with_output().unwrap().status.code()).collect();
        assert_eq!(codes.iter().filter(|&&code| code == Some(0)).count(), 1, "{codes:?}");
        assert_eq!(codes.iter().filter(|&&code| code == Some(3)).count(), 3, "{codes:?}");
        assert!(run(&copy, &["scan"]).out == kv.run(&["scan"]).out);
        assert_eq!(names(kv.dir.parent().unwrap()).len(), round + 2);
    }
}
