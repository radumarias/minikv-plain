//! Real nodes on this computer, with real connections. What can go wrong between them is played
//! through much more often in `src/raft/sim.rs`.

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{command, Kv, Said};

/// `INTERFACE.md` says that it goes on within 10 seconds.
const SOON: Duration = Duration::from_secs(10);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Ports that no outgoing connection gets by chance, and no other test.
fn free_port() -> u16 {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static FREE: OnceLock<Vec<u16>> = OnceLock::new();
    // All are tried before the first program is started. A program that starts at the same moment
    // would hold the port for a bit longer, and then a node can't listen there.
    let free = FREE.get_or_init(|| {
        let first = (std::process::id() as u16).wrapping_mul(97) % 20_000;
        let ports = (0..500).map(|next| 10_000 + (first + next) % 20_000);
        ports.filter(|&port| TcpListener::bind(("127.0.0.1", port)).is_ok()).collect()
    });
    free[NEXT.fetch_add(1, Ordering::Relaxed)]
}

struct Group {
    kv: Kv,
    addresses: Vec<String>,
    nodes: Vec<Mutex<Option<Child>>>,
}

impl Drop for Group {
    fn drop(&mut self) {
        (0..self.nodes.len()).for_each(|i| self.kill(i));
    }
}

impl Group {
    /// Nobody runs yet.
    fn new(n: usize) -> Group {
        let kv = Kv::new();
        fs::create_dir(&kv.dir).unwrap();
        let addresses = (0..n).map(|_| format!("127.0.0.1:{}", free_port())).collect();
        Group { kv, addresses, nodes: (0..n).map(|_| Mutex::new(None)).collect() }
    }

    fn running(n: usize) -> Group {
        let group = Group::new(n);
        (0..n).for_each(|i| group.start(i));
        group
    }

    fn dir(&self, i: usize) -> PathBuf {
        self.kv.dir.join(i.to_string())
    }

    fn command(&self, i: usize) -> Command {
        command(&self.dir(i), &["node", &i.to_string(), &self.addresses.join(",")])
    }

    fn start(&self, i: usize) {
        let mut command = self.command(i);
        let child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        *self.nodes[i].lock().unwrap() = Some(child.spawn().unwrap());
    }

    /// Like `kill -9`.
    fn kill(&self, i: usize) {
        if let Some(mut child) = self.nodes[i].lock().unwrap().take() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    fn signal(&self, i: usize, signal: &str) {
        if let Some(child) = &*self.nodes[i].lock().unwrap() {
            let done = Command::new("kill").args([signal, &child.id().to_string()]).status();
            assert!(done.unwrap().success());
        }
    }

    /// It ends by itself.
    #[track_caller]
    fn ends(&self, i: usize) -> (Option<i32>, String) {
        let mut child = self.nodes[i].lock().unwrap().take().unwrap();
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < SOON, "node {i} still runs");
            sleep(ms(20));
        }
        let done = child.wait_with_output().unwrap();
        (done.status.code(), String::from_utf8(done.stderr).unwrap())
    }

    fn client(&self, i: usize) -> Client {
        self.try_client(i).unwrap()
    }

    fn try_client(&self, i: usize) -> std::io::Result<Client> {
        let stream = TcpStream::connect(&self.addresses[i])?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(ms(15_000)))?;
        Ok(Client { input: BufReader::new(stream.try_clone()?), stream })
    }

    /// Asks these nodes, one after the other, until one of them can say something.
    #[track_caller]
    fn ask(&self, nodes: &[usize], line: &str) -> String {
        let start = Instant::now();
        loop {
            for &i in nodes {
                let answer = self.try_client(i).and_then(|mut client| client.try_ask(line));
                if let Some(answer) = answer.ok().filter(|answer| answer != "retry") {
                    return answer;
                }
            }
            assert!(start.elapsed() < SOON, "no answer to {line:.50}");
            sleep(ms(10));
        }
    }

    #[track_caller]
    fn put(&self, nodes: &[usize], key: &str, value: &str) -> u64 {
        let answer = self.ask(nodes, &format!("put {key} {value}"));
        answer.strip_prefix("ok ").unwrap_or_else(|| panic!("{answer}")).parse().unwrap()
    }

    fn run(&self, i: usize, args: &[&str]) -> Said {
        self.run_with(i, args, "")
    }

    fn run_with(&self, i: usize, args: &[&str], input: &str) -> Said {
        let mut child = command(&self.dir(i), args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let done = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&done.stderr).into();
        Said { code: done.status.code().unwrap(), out: done.stdout, err }
    }
}

struct Client {
    stream: TcpStream,
    input: BufReader<TcpStream>,
}

impl Client {
    fn send(&mut self, bytes: impl AsRef<[u8]>) {
        self.stream.write_all(bytes.as_ref()).unwrap();
    }

    fn try_line(&mut self) -> std::io::Result<Vec<u8>> {
        let mut line = Vec::new();
        self.input.read_until(b'\n', &mut line)?;
        match line.pop() {
            Some(b'\n') => Ok(line),
            _ => Err(std::io::ErrorKind::UnexpectedEof.into()),
        }
    }

    #[track_caller]
    fn line(&mut self) -> String {
        String::from_utf8(self.try_line().unwrap()).unwrap()
    }

    fn try_ask(&mut self, line: &str) -> std::io::Result<String> {
        self.stream.write_all(format!("{line}\n").as_bytes())?;
        Ok(String::from_utf8_lossy(&self.try_line()?).into())
    }

    #[track_caller]
    fn ask(&mut self, line: &str) -> String {
        self.try_ask(line).unwrap()
    }
}

// ---------------------------------------------------------------- what clients see

#[test]
fn the_example_of_the_user() {
    let group = Group::running(3);
    assert_eq!(group.ask(&[0], "put milk 2"), "ok 1");
    group.kill(0);
    assert_eq!(group.ask(&[1], "get milk"), "value 2");
    assert_eq!(group.ask(&[2], "get milk"), "value 2");
}

#[test]
fn every_node_answers_everything() {
    let group = Group::running(3);
    let mut n = 0;
    for i in 0..3 {
        n = group.put(&[i], "a", "0").max(n);
        let mut client = group.client(i);
        assert_eq!(client.ask("put a  two words "), format!("ok {}", n + 1));
        assert_eq!(client.ask("get a"), "value  two words ");
        assert_eq!(client.ask("put a "), format!("ok {}", n + 2));
        assert_eq!(client.ask("get a"), "value ");
        assert_eq!(client.ask("del a"), format!("ok {}", n + 3));
        assert_eq!(client.ask("del a"), format!("ok {}", n + 4));
        assert_eq!(client.ask("get a"), "none");
        // Many lines at once, wrong ones too, come back in their order.
        client.send("put a 1\nget a\nput a 2\nput b 3\nfoo\nget a\nget b\nget c\ndel b\nget b\n");
        let expected = [
            format!("ok {}", n + 5), "value 1".into(), format!("ok {}", n + 6), format!("ok {}", n + 7),
            "error".into(), "value 2".into(), "value 3".into(), "none".into(), format!("ok {}", n + 8),
            "none".into(),
        ];
        for expected in expected {
            let line = client.line();
            assert_eq!(if line.starts_with("error") { "error" } else { &line }, expected);
        }
        n += 8;
    }
}

#[test]
fn wrong_lines_change_nothing_and_the_connection_goes_on() {
    let group = Group::running(1);
    assert_eq!(group.ask(&[0], "put a 1"), "ok 1");
    let mut client = group.client(0);
    let (long_key, long_value) = ("k".repeat(1025), "v".repeat(1_000_001));
    for wrong in [
        "", " ", "put", "put a", "put  b", "del", "del ", "del a b", "get", "get ", "get a b", "Get a",
        "swap", "swap a", "swap a 1", "swap  1 2", "swap a1 ", "Swap a 1 2",
        &format!("swap {long_key} 1 2"), &format!("swap a {long_value} 2"), &format!("swap a 1 {long_value}"),
        "compact", "scan", "batch", "put a 2 ttl 0", "put a 2 ttl 1000000001",
        "put a 2 ttl 99999999999999999999",
        " put a 2", &format!("put {long_key} 2"), &format!("get {long_key}"), &format!("del {long_key}"),
        &format!("put a {long_value}"), &format!("get {}", long_value.repeat(5)), "\0", "\0minikv node 2",
    ] {
        let answer = client.ask(wrong);
        assert!(answer.starts_with("error"), "{wrong:.30} got {answer:.80}");
        assert_eq!(client.ask("get a"), "value 1");
    }
    // Also as the first line of a connection.
    for wrong in ["", "\0", "\0minikv", "\u{1}\u{2}"] {
        assert!(group.client(0).ask(wrong).starts_with("error"));
    }
    // This one has no time.
    assert_eq!(client.ask("put a ttl 5"), "ok 2");
    assert_eq!(client.ask("get a"), "value ttl 5");

    // The largest ones that are right, and bytes that are no text.
    let key: Vec<u8> = (0..1024u32).map(|i| (i % 200 + 33) as u8).collect();
    let value: Vec<u8> = (0..1_000_000u32).map(|i| (i % 245 + 11) as u8).collect();
    client.send([&b"put "[..], &key, b" ", &value, b"\nget ", &key, b"\n"].concat());
    assert_eq!(client.line(), "ok 3");
    assert!(client.try_line().unwrap() == [&b"value "[..], &value].concat());
}

#[test]
fn swap_only_replaces_the_old_value() {
    let group = Group::running(3);
    let mut n = 0;
    for i in 0..3 {
        n = group.put(&[i], "a", "1").max(n);
        let mut client = group.client(i);
        let lines = [
            ("swap a 2 3", None), ("swap a  3", None), ("swap b 1 3", None), ("swap b  3", None),
            ("swap a 1 two words ttl 5", Some("two words ttl 5")), ("swap a two words", None),
            ("swap a 1 3", None), ("put a 1", Some("1")), ("swap a 1 ", Some("")), ("swap a 1 2", None),
            ("swap a  3", Some("3")), ("swap a 3  4", Some(" 4")), ("del a", None), ("swap a 3 4", None),
        ];
        let mut value = "value 1".to_string();
        let mut expected = Vec::new();
        for (line, new) in lines {
            n += (new.is_some() || line == "del a") as u64;
            match new {
                Some(new) => { value = format!("value {new}"); expected.push(format!("ok {n}")) }
                None if line == "del a" => { value = "none".into(); expected.push(format!("ok {n}")) }
                None => expected.push("no".into()),
            }
            expected.push(value.clone());
        }
        for (k, (line, _)) in lines.iter().enumerate() {
            assert_eq!(client.ask(line), expected[2 * k], "{line}");
            assert_eq!(client.ask("get a"), expected[2 * k + 1], "{line}");
        }
        // The same all at once, and many in a row, which one leader decides together.
        client.send("put a 1\nput a x\nswap a x 0\n");
        client.send((0..1000).map(|i| format!("swap a {i} {}\nswap a {i} no\n", i + 1)).collect::<String>());
        client.send("put a 5\nswap a 5 6\ndel a\nswap a 6 7\nget a\n");
        (1..4).for_each(|k| assert_eq!(client.line(), format!("ok {}", n + k)));
        for k in 0..1000 {
            assert_eq!(client.line(), format!("ok {}", n + 4 + k));
            assert_eq!(client.line(), "no");
        }
        n += 1006;
        for expected in [format!("ok {}", n - 2), format!("ok {}", n - 1), format!("ok {n}"), "no".into(), "none".into()] {
            assert_eq!(client.line(), expected);
        }
    }
    // The largest ones.
    let (old, new) = ("o".repeat(1_000_000), "n".repeat(1_000_000));
    group.put(&[1], "big", &old);
    let mut client = group.client(1);
    assert_eq!(client.ask(&format!("swap big {}x {new}", &old[1..])), "no");
    assert_eq!(client.ask(&format!("swap big {old} {new}")), format!("ok {}", n + 2));
    assert!(client.ask("get big")[6..] == new);
}

fn all_get(group: &Group, key: &str, expected: &str) {
    for i in 0..group.nodes.len() {
        assert_eq!(group.ask(&[i], &format!("get {key}")), expected, "{key} at node {i}");
    }
}

#[test]
fn keys_end_on_all_nodes() {
    let group = Group::running(3);
    group.put(&[0], "lock", "0");
    let (mut client, start) = (group.client(0), Instant::now());
    // `ttl` means the same as in a line for `load`.
    client.send("put a two words ttl 3\nput b x\nput b x ttl 3\nput c x ttl 3\nput c y\nput d ttl 3\n\
        put e  ttl 3\nput f x ttl 0009\nput lock anna ttl 3\nput g x ttl 1000000000\nswap lock ben eve\n");
    let first: u64 = client.line()[3..].parse().unwrap();
    (1..10).for_each(|k| assert_eq!(client.line(), format!("ok {}", first + k)));
    assert_eq!(client.line(), "no");
    // By now the time of all of them has started.
    let started = Instant::now();
    let forever = [("c", "value y"), ("d", "value ttl 3"), ("g", "value x")];
    for (key, value) in [("a", "value two words"), ("b", "value x"), ("e", "value "), ("lock", "value anna")] {
        all_get(&group, key, value);
    }
    assert_eq!(group.ask(&[1], "put h x ttl 3"), format!("ok {}", first + 10));
    assert_eq!(group.ask(&[2], "swap h x y"), format!("ok {}", first + 11));
    let swapped = Instant::now();
    // Only a very slow machine is too late for this.
    assert!(start.elapsed() < ms(2900));
    sleep(ms(3050).saturating_sub(started.elapsed()));

    // Whichever is asked first.
    assert_eq!(group.ask(&[2], "swap lock anna bert"), "no");
    assert_eq!(group.ask(&[1], "get a"), "none");
    for key in ["a", "b", "e", "lock"] {
        all_get(&group, key, "none");
        assert_eq!(group.ask(&[0], &format!("swap {key}  z")), "no");
    }
    for (key, value) in forever {
        all_get(&group, key, value);
    }
    // What came with `swap` has no time.
    sleep(ms(3050).saturating_sub(swapped.elapsed()));
    all_get(&group, "h", "value y");
    // That a key ends is no write.
    assert_eq!(group.put(&[0], "a", "new"), first + 12);
    all_get(&group, "a", "value new");
}

/// The key ends when it should, also if nobody was there who could have noticed.
#[test]
fn keys_end_whoever_is_there() {
    let group = Group::running(3);
    let put = |line: &str| assert!(group.ask(&[0, 1, 2], line).starts_with("ok"));
    put("put short x ttl 4");
    let start = Instant::now();
    put("put long x ttl 1800");
    // Each of them is gone for a while, so the leader too.
    for i in 0..3 {
        group.kill(i);
        let others = [(i + 1) % 3, (i + 2) % 3];
        group.ask(&others, "get long");
        let answer = group.ask(&others, "get short");
        if start.elapsed() < ms(3500) {
            assert_eq!(answer, "value x");
        }
        group.start(i);
        all_get(&group, "long", "value x");
    }
    sleep(ms(4100).saturating_sub(start.elapsed()));
    all_get(&group, "short", "none");

    // All are gone while it ends.
    put("put short y ttl 2");
    (0..3).for_each(|i| group.kill(i));
    sleep(ms(2100));
    (0..3).for_each(|i| group.start(i));
    all_get(&group, "short", "none");
    all_get(&group, "long", "value x");
    // The one who leads stands still while it ends, whoever that is.
    for i in 0..3 {
        put("put short z ttl 1");
        group.signal(i, "-STOP");
        sleep(ms(1100));
        group.signal(i, "-CONT");
        all_get(&group, "short", "none");
    }
}

/// Everybody who sees that a key has ended is right for good, also for those who ask other nodes.
#[test]
fn what_has_ended_stays_so() {
    let group = Group::running(3);
    group.put(&[0, 1, 2], "a", "start");
    for round in 0..3 {
        let from = Instant::now();
        assert!(group.ask(&[round], &format!("put a {round} ttl 1")).starts_with("ok"));
        let carried_out = Instant::now();
        // For each answer: when it was asked, when it came, and whether the key was still there.
        let answers: Vec<(Instant, Instant, bool)> = std::thread::scope(|s| {
            let clients: Vec<_> = (0..9)
                .map(|t| {
                    let mut client = group.client(t % 3);
                    s.spawn(move || {
                        let mut answers = Vec::new();
                        while from.elapsed() < ms(1300) {
                            let asked = Instant::now();
                            let line = if t < 6 { "get a".into() } else { format!("swap a x{round} y") };
                            let there = match &client.ask(&line)[..] {
                                "none" => false,
                                "retry" | "no" => continue,
                                answer => { assert_eq!(answer, format!("value {round}")); true }
                            };
                            answers.push((asked, Instant::now(), there));
                        }
                        answers
                    })
                })
                .collect();
            clients.into_iter().flat_map(|client| client.join().unwrap()).collect()
        });
        let gone = answers.iter().filter(|answer| !answer.2).map(|answer| answer.1).min().unwrap();
        let there = answers.iter().filter(|answer| answer.2).map(|answer| answer.0).max().unwrap();
        assert!(there <= gone);
        // All have the same clock here.
        assert!(gone - from >= ms(1000) && there - carried_out <= ms(1000));
    }
}

/// The other example of the user, again and again, and each time one of the nodes dies.
#[test]
fn only_one_gets_the_seat() {
    // Three groups side by side, because it takes a while until there is a new leader.
    let taken: u32 = std::thread::scope(|s| {
        let groups: Vec<_> = (0..3).map(|first| s.spawn(move || seats(first..first + 4))).collect();
        groups.into_iter().map(|group| group.join().unwrap()).sum()
    });
    assert!(taken > 0);
}

/// Returns how often somebody heard that the seat is his.
fn seats(rounds: std::ops::Range<usize>) -> u32 {
    let group = Group::running(3);
    let mut taken = 0;
    for round in rounds {
        group.put(&[0, 1, 2], "seat", "free");
        let answers: Vec<(String, String)> = std::thread::scope(|s| {
            let clients: Vec<_> = (0..10usize)
                .map(|t| {
                    let group = &group;
                    s.spawn(move || {
                        let line = format!("swap seat free {round}-{t}");
                        let answer = group.try_client(t % 3).and_then(|mut c| c.try_ask(&line));
                        (format!("{round}-{t}"), answer.unwrap_or("gone".into()))
                    })
                })
                .collect();
            sleep(Duration::from_micros(round as u64 % 5 * 700));
            group.kill(round % 3);
            clients.into_iter().map(|client| client.join().unwrap()).collect()
        });
        let mut others = [(round + 1) % 3, (round + 2) % 3];
        others.rotate_left(round % 2);
        let seat = group.ask(&others, "get seat");
        let winners: Vec<_> = answers.iter().filter(|(_, answer)| answer.starts_with("ok ")).collect();
        assert!(winners.len() <= 1, "{answers:?}");
        for (name, _) in &winners {
            assert_eq!(seat, format!("value {name}"), "{answers:?}");
        }
        taken += winners.len() as u32;
        if winners.is_empty() {
            // Whoever has it, if anybody, didn't hear `no`.
            let unsure = |(name, answer): &(String, String)| answer != "no" && seat == format!("value {name}");
            assert!(seat == "value free" || answers.iter().any(unsure), "{seat}: {answers:?}");
        }
        if answers.iter().any(|(_, answer)| answer == "no") {
            assert_ne!(seat, "value free");
        }
        group.start(round % 3);
        // So that the next one may die.
        group.ask(&[round % 3], "get seat");
    }
    taken
}

/// Many count up the same number, while nodes are killed and stand still.
#[test]
fn nobody_overwrites_what_another_has_written() {
    let group = Group::running(3);
    group.put(&[0, 1, 2], "count", "start");
    let stop = AtomicBool::new(false);
    // The old and the new value of each `swap`, and the answer.
    let swaps: Vec<(String, String, String)> = std::thread::scope(|s| {
        let clients: Vec<_> = (0..12usize)
            .map(|t| {
                let (group, stop) = (&group, &stop);
                s.spawn(move || {
                    let (mut swaps, mut turn) = (Vec::new(), t);
                    while !stop.load(Ordering::Relaxed) {
                        turn += 1;
                        let Ok(mut client) = group.try_client(turn % 3) else {
                            sleep(ms(5));
                            continue;
                        };
                        client.stream.set_read_timeout(Some(ms(1000))).unwrap();
                        while let Ok(old) = client.try_ask("get count") {
                            let Some(old) = old.strip_prefix("value ") else { break };
                            let new = format!("{t}-{}", swaps.len());
                            let answer = client.try_ask(&format!("swap count {old} {new}"));
                            let answer = answer.unwrap_or("gone".into());
                            let sure = answer == "no" || answer.starts_with("ok ");
                            swaps.push((old.into(), new, answer));
                            if !sure || stop.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                        sleep(ms(5));
                    }
                    swaps
                })
            })
            .collect();
        for round in 0..5 {
            sleep(ms(400));
            let i = round * 2 % 3;
            if round % 3 == 2 {
                group.signal(i, "-STOP");
                sleep(ms(1700));
                group.signal(i, "-CONT");
            } else {
                group.kill(i);
                sleep(ms(700));
                group.start(i);
            }
        }
        sleep(ms(500));
        stop.store(true, Ordering::Relaxed);
        clients.into_iter().flat_map(|client| client.join().unwrap()).collect()
    });

    // From the last value back to the first one: each has exactly one before it.
    let by_new: HashMap<&str, &(String, String, String)> =
        swaps.iter().map(|swap| (&swap.1[..], swap)).collect();
    let last = group.ask(&[0, 1, 2], "get count");
    let (mut value, mut made, mut before) = (&last[6..], 0, u64::MAX);
    while value != "start" {
        let (old, _, answer) = by_new[value];
        assert_ne!(answer, "no");
        if let Some(n) = answer.strip_prefix("ok ") {
            let n = n.parse().unwrap();
            assert!(n < before, "the numbers go up");
            (made, before) = (made + 1, n);
        }
        value = old;
    }
    // And no `ok` is missing there.
    let count = |what: &str| swaps.iter().filter(|swap| swap.2.starts_with(what)).count();
    assert_eq!(made, count("ok "));
    assert!(made > 100 && count("no") > 100, "{made} and {}", count("no"));
}

#[test]
fn a_client_that_has_said_everything_still_gets_its_answers() {
    let group = Group::running(1);
    group.put(&[0], "a", "1");
    let mut client = group.client(0);
    // The last line has no line break, so nobody knows whether it is whole.
    client.send("put a 2\nget a\nput a 33");
    client.stream.shutdown(Shutdown::Write).unwrap();
    let mut all = String::new();
    client.input.read_to_string(&mut all).unwrap();
    assert_eq!(all, "ok 2\nvalue 2\n");
    assert_eq!(group.ask(&[0], "get a"), "value 2");
}

#[test]
fn clients_that_misbehave_hold_up_nobody() {
    let group = Group::running(3);
    let big = "v".repeat(1_000_000);
    group.put(&[0], "big", &big);
    let mut rest = Vec::new();
    for i in 0..3 {
        // One doesn't read its answers, one stops in the middle of a line, and one sends anything.
        for text in ["get big\n".repeat(3000), "put a ".into(), "\u{1}\0\u{7f}\n\n\r".repeat(5000)] {
            let client = group.client(i);
            client.stream.set_nonblocking(true).unwrap();
            let _ = (&client.stream).write(text.as_bytes());
            rest.push(client);
        }
        // Somebody who says he is a node and then talks nonsense.
        let mut client = group.client(i);
        client.send(b"\0minikv node 1\n\0");
        client.send([(i as u8 + 1) % 3, i as u8, 3]);
        client.send([255; 100]);
        rest.push(client);
    }
    // And many who are just there.
    for i in 0..60 {
        rest.push(group.client(i % 3));
    }
    std::thread::scope(|s| {
        for t in 0..50 {
            let group = &group;
            s.spawn(move || {
                for i in 0..10 {
                    group.put(&[t % 3], &format!("{t}-{i}"), "x");
                    assert_eq!(group.ask(&[(t + i) % 3], &format!("get {t}-{i}")), "value x");
                }
            });
        }
    });
    let mut client = group.client(0);
    let start = Instant::now();
    assert!(client.ask("get big").len() == big.len() + 6);
    assert!(start.elapsed() < ms(2000));
}

#[test]
fn more_clients_than_fit() {
    let group = Group::running(1);
    group.put(&[0], "a", "1");
    let mut quiet: Vec<Client> = (0..600).map(|_| group.client(0)).collect();
    assert_eq!(group.client(0).ask("get a"), "value 1");
    assert_eq!(quiet.last_mut().unwrap().ask("get a"), "value 1");
    // The one that was quiet for longest had to go.
    assert!(quiet[0].try_ask("get a").is_err());
}

// ---------------------------------------------------------------- nodes come and go

#[test]
fn groups_of_other_sizes() {
    std::thread::scope(|s| {
        for (n, gone) in [(1, 0), (2, 0), (4, 1), (5, 2), (7, 3)] {
            s.spawn(move || {
                let group = Group::running(n);
                let all: Vec<usize> = (0..n).collect();
                assert_eq!(group.put(&all, "a", "1"), 1);
                (0..gone).for_each(|i| group.kill(i));
                assert_eq!(group.ask(&all[gone..], "get a"), "value 1");
                group.put(&all[gone..], "a", "2");
                (0..gone).for_each(|i| group.start(i));
                for i in 0..n {
                    assert_eq!(group.ask(&[i], "get a"), "value 2");
                }
            });
        }
    });
}

#[test]
fn too_few_say_retry() {
    let group = Group::running(3);
    group.put(&[0], "a", "1");
    group.kill(1);
    group.kill(2);
    let mut client = group.client(0);
    let start = Instant::now();
    while start.elapsed() < ms(4000) {
        for line in ["put a 2", "get a", "del a"] {
            let before = Instant::now();
            assert_eq!(client.ask(line), "retry");
            assert!(before.elapsed() < SOON);
        }
        sleep(ms(20));
    }
    client.send("put a 3\n".repeat(5000));
    (0..5000).for_each(|_| assert_eq!(client.line(), "retry"));
    group.start(1);
    group.put(&[0, 1], "a", "4");
    assert_eq!(group.ask(&[1], "get a"), "value 4");
}

/// Two are enough from the start, and the third one can come for the first time when one of the
/// others is gone.
#[test]
fn one_that_starts_late() {
    let group = Group::new(3);
    group.start(0);
    group.start(1);
    group.put(&[0, 1], "a", "1");
    group.kill(0);
    group.start(2);
    assert_eq!(group.ask(&[1, 2], "get a"), "value 1");
    group.put(&[2], "a", "2");
    group.kill(1);
    group.start(0);
    assert_eq!(group.ask(&[0], "get a"), "value 2");
}

#[test]
fn everything_is_there_after_all_were_killed() {
    let group = Group::running(3);
    for round in 1..4 {
        for i in 0..20 {
            group.put(&[i % 3], &format!("k{i}"), &format!("{round}"));
        }
        (0..3).for_each(|i| group.kill(i));
        (0..3).for_each(|i| group.start(i));
        for i in 0..20 {
            assert_eq!(group.ask(&[i % 3], &format!("get k{i}")), format!("value {round}"));
        }
    }
}

#[test]
fn one_that_was_away_or_lost_its_folder_catches_up() {
    let group = Group::running(3);
    group.put(&[0], "a", "1");
    let value = "v".repeat(100_000);
    for round in 0..3 {
        let away = round % 3;
        let others = [(away + 1) % 3, (away + 2) % 3];
        group.kill(away);
        for i in 0..100 {
            group.put(&others, &format!("k{i}"), &format!("{round} {value}"));
        }
        if round > 0 {
            fs::remove_dir_all(group.dir(away)).unwrap();
        }
        group.start(away);
        for i in [0, 50, 99] {
            let answer = group.ask(&[away], &format!("get k{i}"));
            assert!(answer == format!("value {round} {value}"));
        }
        // Now it counts again.
        group.kill(others[0]);
        assert_eq!(group.ask(&[away, others[1]], "get a"), "value 1");
        group.put(&[away, others[1]], "b", "2");
        group.start(others[0]);
        assert_eq!(group.ask(&[others[0]], "get b"), "value 2");
    }
}

/// Node 2 confirmed a write together with node 0. When it has forgotten that, it must not help
/// node 1, which has never heard of it, to say something else.
#[test]
fn one_that_lost_its_folder_waits_for_all_others() {
    let group = Group::running(3);
    group.put(&[0, 1, 2], "a", "1");
    // So that all have seen each other.
    (0..3).for_each(|i| assert_eq!(group.ask(&[i], "get a"), "value 1"));
    group.kill(1);
    group.put(&[0, 2], "a", "2");
    group.kill(0);
    group.kill(2);
    fs::remove_dir_all(group.dir(2)).unwrap();
    group.start(1);
    group.start(2);
    let start = Instant::now();
    while start.elapsed() < ms(4500) {
        for i in [1, 2] {
            // At first it may not be listening yet.
            let answer = group.try_client(i).and_then(|mut client| client.try_ask("get a"));
            assert!(answer.is_err() || answer.unwrap() == "retry");
        }
        sleep(ms(50));
    }
    group.start(0);
    assert_eq!(group.ask(&[1], "get a"), "value 2");
    assert_eq!(group.ask(&[2], "get a"), "value 2");
}

/// One that stood still for a while still thinks that it leads.
#[test]
fn one_that_stood_still_says_nothing_old() {
    let group = Group::running(3);
    for round in 0..3 {
        for i in 0..3 {
            let others = [(i + 1) % 3, (i + 2) % 3];
            group.put(&[i], "a", &format!("old {round} {i}"));
            let mut client = group.client(i);
            assert!(client.ask("get a").starts_with("value old"));
            group.signal(i, "-STOP");
            // It finds this as soon as it wakes up.
            client.send("get a\n");
            group.put(&others, "a", &format!("new {round} {i}"));
            group.signal(i, "-CONT");
            let answer = client.line();
            assert!(["retry".into(), format!("value new {round} {i}")].contains(&answer), "{answer}");
        }
    }
}

// ---------------------------------------------------------------- one order for all

#[derive(Debug)]
struct Event {
    key: usize,
    /// What was written or read. None: a read that found nothing.
    value: Option<u64>,
    write: bool,
    /// The number of a write that got its `ok`.
    n: Option<u64>,
    from: Instant,
    to: Instant,
}

/// Clients write and read while nodes are killed and stand still. Afterwards all answers have to
/// fit one order.
#[test]
fn all_answers_fit_one_order() {
    let group = Group::running(3);
    group.put(&[0, 1, 2], "start", "1");
    let (stop, next) = (AtomicBool::new(false), AtomicU64::new(1));
    let events: Vec<Event> = std::thread::scope(|s| {
        let clients: Vec<_> = (0..12usize)
            .map(|t| {
                let (group, stop, next) = (&group, &stop, &next);
                s.spawn(move || {
                    let (mut events, mut turn) = (Vec::new(), t);
                    while !stop.load(Ordering::Relaxed) {
                        turn += 1;
                        let Ok(mut client) = group.try_client(turn % 3) else {
                            sleep(ms(5));
                            continue;
                        };
                        client.stream.set_read_timeout(Some(ms(1000))).unwrap();
                        for i in 0..200 {
                            let (key, write) = ((turn + i) % 3, (turn + i) % 5 < 2);
                            let value = next.fetch_add(1, Ordering::Relaxed);
                            let line = match write {
                                true => format!("put k{key} {value}"),
                                false => format!("get k{key}"),
                            };
                            let from = Instant::now();
                            let answer = client.try_ask(&line);
                            let to = Instant::now();
                            let answer = answer.unwrap_or("gone".into());
                            let number = answer.split(' ').nth(1).map(|n| n.parse().unwrap());
                            let mut event = Event { key, value: number, write, n: None, from, to };
                            if write {
                                (event.value, event.n) = (Some(value), number);
                            }
                            // A read that got no answer says nothing.
                            if write || number.is_some() || answer == "none" {
                                events.push(event);
                            }
                            if number.is_none() && answer != "none" {
                                sleep(ms(5));
                                break;
                            }
                        }
                    }
                    events
                })
            })
            .collect();
        for round in 0..6 {
            sleep(ms(500));
            let i = round * 2 % 3;
            if round % 3 == 2 {
                group.signal(i, "-STOP");
                sleep(ms(1700));
                group.signal(i, "-CONT");
            } else {
                group.kill(i);
                sleep(ms(700));
                group.start(i);
            }
        }
        sleep(ms(500));
        stop.store(true, Ordering::Relaxed);
        clients.into_iter().flat_map(|client| client.join().unwrap()).collect()
    });

    let wrote: HashMap<u64, &Event> =
        events.iter().filter(|e| e.write).map(|e| (e.value.unwrap(), e)).collect();
    // For each event of which it is known, the place in the order.
    let known: Vec<(usize, u64, &Event)> = events
        .iter()
        .filter_map(|e| match (e.write, e.value) {
            (true, _) => e.n.map(|n| (e.key, n, e)),
            (false, Some(value)) => {
                let write = wrote[&value];
                assert!(write.key == e.key && write.from < e.to, "{e:?}");
                write.n.map(|n| (e.key, n, e))
            }
            (false, None) => Some((e.key, 0, e)),
        })
        .collect();
    let writes = known.iter().filter(|(.., e)| e.write).count();
    assert!(writes > 500 && known.len() > 2 * writes, "{writes} of {}", known.len());
    let mut numbers: Vec<u64> = known.iter().filter(|k| k.2.write).map(|k| k.1).collect();
    numbers.sort();
    assert!(numbers.windows(2).all(|pair| pair[0] < pair[1]), "a number came twice");

    // Nobody who asked later got something older, and later writes have greater numbers.
    for only_writes in [false, true] {
        for key in 0..3 {
            let mut by_end: Vec<_> = known.iter().filter(|k| only_writes || k.0 == key).collect();
            by_end.retain(|k| !only_writes || k.2.write);
            let mut by_start = by_end.clone();
            by_end.sort_by_key(|k| k.2.to);
            by_start.sort_by_key(|k| k.2.from);
            let (mut ended, mut newest) = (by_end.iter().peekable(), 0);
            for (_, n, event) in by_start {
                while let Some((_, before, _)) = ended.next_if(|k| k.2.to < event.from) {
                    newest = newest.max(*before);
                }
                let fits = if event.write { *n > newest } else { *n >= newest };
                assert!(fits, "{event:?} is {n}, but {newest} was there before");
            }
        }
    }

    // All three have the same in the end.
    for key in 0..3 {
        let answers: Vec<String> =
            (0..3).map(|i| group.ask(&[i], &format!("get k{key}"))).collect();
        assert!(answers.iter().all(|answer| *answer == answers[0]), "{answers:?}");
    }
    sleep(ms(1500));
    (0..3).for_each(|i| group.kill(i));
    let all = group.run(0, &["scan"]).out;
    assert!(!all.is_empty());
    group.run(1, &["scan"]).is(0, &all);
    group.run(2, &["scan"]).is(0, &all);
}

// ---------------------------------------------------------------- the folder

#[test]
fn wrong_ways_to_start_a_node() {
    let group = Group::new(3);
    let list = group.addresses.join(",");
    let twice = format!("{list},{}", group.addresses[0]);
    let eight = (1..9).map(|port| format!("127.0.0.1:{port}")).collect::<Vec<_>>().join(",");
    for args in [
        &["node"][..], &["node", "0"], &["node", "3", &list], &["node", "-1", &list], &["node", "", &list],
        &["node", "a", &list], &["node", "+1", &list], &["node", "0", &list, "x"], &["node", "0", ""],
        &["node", "0", "127.0.0.1"], &["node", "0", ":80"], &["node", "0", "127.0.0.1:0"],
        &["node", "0", "127.0.0.1:99999"], &["node", "0", "127.0.0.1:80,"], &["node", "0", &twice],
        &["node", "0", &eight],
    ] {
        let said = group.run(0, args);
        said.is(2, "");
        assert!(!said.err.is_empty() && !group.dir(0).exists());
    }
    let taken = TcpListener::bind(&group.addresses[0]).unwrap();
    group.run(0, &["node", "0", &list]).is(3, "");
    assert!(!group.dir(0).exists());
    drop(taken);
}

#[test]
fn the_folder_belongs_to_the_node() {
    let group = Group::running(1);
    group.put(&[0], "b", "2 3");
    group.put(&[0], "a", "1");
    group.put(&[0], "c", "1");
    group.ask(&[0], "del c");
    group.ask(&[0], "put d x ttl 1");
    group.ask(&[0], "put e x ttl 1000");
    let writes = [
        &["put", "a", "9"][..], &["put", "a", "9", "ttl", "5"], &["swap", "a", "1", "9"], &["swap", "a", "2", "9"], &["del", "a"], &["load"], &["batch"],
        &["compact"],
        &["repair"],
    ];
    let refused = || {
        for args in writes {
            let said = group.run_with(0, args, if args.len() == 1 { "put a 9\n" } else { "" });
            said.is(3, "");
            assert!(said.err.contains("node"), "{}", said.err);
        }
    };
    refused();
    // While it runs, these are refused, and they don't wait.
    group.run(0, &["get", "a"]).is(3, "");
    group.run(0, &["scan"]).is(3, "");
    group.run(0, &["count"]).is(3, "");
    let copy = group.dir(0).with_file_name("copy");
    let copy = copy.to_str().unwrap().to_string();
    group.run(0, &["backup", &copy]).is(3, "");
    assert!(!Path::new(&copy).exists());
    sleep(ms(1100));
    group.kill(0);
    refused();
    group.run(0, &["get", "b"]).is(0, "2 3\n");
    group.run(0, &["get", "c"]).is(1, "");
    // The clock of the computer says that this one has ended.
    group.run(0, &["get", "d"]).is(1, "");
    let all = "a\t1\nb\t2 3\ne\tx\n";
    group.run(0, &["scan"]).is(0, all);
    group.run(0, &["scan", "limit", "2"]).is(0, "a\t1\nb\t2 3\n");
    // `d` has ended and takes no place.
    group.run(0, &["scan", "after", "b", "limit", "1"]).is(0, "e\tx\n");
    group.run(0, &["scan", "after", "e"]).is(0, "");
    group.run(0, &["count"]).is(0, "3\n");
    group.run(0, &["count", "d"]).is(0, "0\n");
    group.run(0, &["count", "e"]).is(0, "1\n");
    // A copy is an ordinary store, with the numbers of the group.
    group.run(0, &["backup", &copy]).is(0, "ok 6\n");
    let copied = |args: &[&str]| {
        let done = command(Path::new(&copy), args).output().unwrap();
        assert!(done.status.success(), "{args:?}");
        String::from_utf8(done.stdout).unwrap()
    };
    assert_eq!(copied(&["scan"]), all);
    assert_eq!(copied(&["repair"]), "ok 6\n");
    assert_eq!(copied(&["put", "a", "2", "ttl", "5000"]), "ok 7\n");
    assert_eq!(copied(&["compact"]), "ok 7\n");
    group.run(0, &["scan"]).is(0, all);

    // It is that of this node, and no other.
    let two = format!("127.0.0.1:{},127.0.0.1:{}", free_port(), free_port());
    for id in ["0", "1"] {
        let said = group.run(0, &["node", id, &two]);
        said.is(3, "");
        assert!(said.err.contains("belongs to node 0 of 1"), "{}", said.err);
    }
    group.start(0);
    assert_eq!(group.ask(&[0], "get a"), "value 1");

    // Two on the same folder.
    let second = group.run(0, &["node", "0", &format!("127.0.0.1:{}", free_port())]);
    second.is(3, "");

    // A store isn't turned into a node.
    let group = Group::new(1);
    group.run(0, &["put", "a", "1"]).is(0, "ok 1\n");
    let said = group.run(0, &["node", "0", &group.addresses[0]]);
    said.is(3, "");
    assert!(said.err.contains("ordinary store"));
    fs::remove_file(group.dir(0).join("minikv.db")).unwrap();
    group.run(0, &["node", "0", &group.addresses[0]]).is(3, "");
}

/// A node alone, that has written something and was killed. Returns its file.
fn used(group: &Group) -> Vec<u8> {
    group.start(0);
    for (key, value) in [("a", "1"), ("b", "2"), ("a", "3")] {
        group.put(&[0], key, value);
    }
    sleep(ms(1000));
    group.kill(0);
    group.run(0, &["scan"]).is(0, "a\t3\nb\t2\n");
    fs::read(group.dir(0).join("node.db")).unwrap()
}

#[test]
fn a_damaged_file_is_never_a_wrong_answer() {
    let group = Group::new(1);
    let good = used(&group);
    let db = group.dir(0).join("node.db");
    let mut told = 0;
    for at in (0..good.len()).filter(|&i| i >= 8192 || i % 4096 < 42 || i % 4096 > 4084 || i % 511 == 0) {
        let mut bad = good.clone();
        bad[at] ^= 0x40;
        fs::write(&db, &bad).unwrap();
        let said = group.run(0, &["scan"]);
        if said.code == 3 {
            said.is(3, "");
            told += 1;
        } else {
            assert!(at < 8192, "byte {at}");
            said.is(0, "a\t3\nb\t2\n");
        }
    }
    assert!(told > 300);
    let start = |bytes: Option<&[u8]>, what: &str| {
        match bytes {
            Some(bytes) => fs::write(&db, bytes).unwrap(),
            None => fs::remove_file(&db).unwrap(),
        }
        group.start(0);
        let (code, err) = group.ends(0);
        assert_eq!(code, Some(3), "{what}: {err}");
        assert!(!err.is_empty());
        assert_eq!(fs::read(&db).ok().as_deref(), bytes, "{what}");
        group.run(0, &["get", "a"]).is(3, "");
    };
    let mut bad = good.clone();
    bad[8300] ^= 1;
    start(Some(&bad), "a changed byte");
    start(Some(&good[..good.len() - 1]), "one byte is missing");
    start(Some(&good[..8192]), "the log is gone");
    start(Some(b""), "empty");
    start(None, "no file");

    // What the power cut off had no `ok`.
    fs::write(&db, [&good[..], b"half a record"].concat()).unwrap();
    group.run(0, &["scan"]).is(0, "a\t3\nb\t2\n");
    group.start(0);
    assert_eq!(group.ask(&[0], "get a"), "value 3");
    assert_eq!(group.put(&[0], "c", "4"), 4);
}

#[test]
fn trouble_with_the_file_while_it_runs() {
    let group = Group::running(3);
    group.put(&[0], "a", "1");
    for (i, trouble) in ["cut", "gone", "changed"].iter().enumerate() {
        let value = format!("{trouble} {}", "v".repeat(10_000));
        let others = [(i + 1) % 3, (i + 2) % 3];
        group.put(&[i], "a", &value);
        group.ask(&[i], "get a");
        let folder = group.dir(i);
        let db = folder.join("node.db");
        let whole = fs::read(&db).unwrap();
        match *trouble {
            "cut" => fs::OpenOptions::new().write(true).open(&db).unwrap().set_len(9000).unwrap(),
            "gone" => fs::remove_dir_all(&folder).unwrap(),
            _ => {
                let at = whole.windows(9).rposition(|w| w == b"changed v").unwrap();
                let mut file = fs::OpenOptions::new().write(true).open(&db).unwrap();
                std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(at as u64)).unwrap();
                file.write_all(b"C").unwrap();
                let _ = group.client(i).try_ask("get a");
            }
        }
        let (code, err) = group.ends(i);
        assert_eq!(code, Some(3), "{trouble}: {err}");
        assert!(group.ask(&others, "get a") == format!("value {value}"));
        // With an empty folder it can start again.
        if folder.exists() {
            fs::remove_dir_all(&folder).unwrap();
        }
        group.start(i);
        assert!(group.ask(&[i], "get a") == format!("value {value}"));
    }
}

#[test]
fn a_full_disk_ends_only_this_node() {
    let group = Group::new(3);
    group.start(0);
    group.start(1);
    // A limit on the size of files, in blocks of 1024 bytes, stands in for it.
    let limited = Command::new("bash")
        .args(["-c", "trap '' XFSZ; ulimit -f 100; exec \"$@\"", "bash"])
        .args([env!("CARGO_BIN_EXE_minikv").as_ref(), group.dir(2).as_os_str()])
        .args(["node", "2", &group.addresses.join(",")])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    *group.nodes[2].lock().unwrap() = Some(limited);
    group.put(&[2], "a", "1");
    let value = "v".repeat(50_000);
    for i in 0..4 {
        group.put(&[0, 1], &format!("k{i}"), &value);
    }
    let (code, err) = group.ends(2);
    assert_eq!(code, Some(3), "{err}");
    group.put(&[0, 1], "a", "2");
    // With room again, it goes on from where it was.
    group.start(2);
    assert_eq!(group.ask(&[2], "get a"), "value 2");
    assert!(group.ask(&[2], "get k3") == format!("value {value}"));
}
