//! A whole group in memory, with its own clock. Connections break, computers stop, lose power, are
//! slow or come back with an empty folder, and all the time clients write and read. Each run can be
//! repeated with its seed.

use std::collections::{BTreeMap, HashMap};

use super::*;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

enum Event {
    LinkUp { from: usize, to: usize },
    /// One end has noticed that the connection is gone.
    LinkDown { from: usize, to: usize, session: u64 },
    Request { from: usize, to: usize, session: u64, life: u64, request: Request },
    Response { from: usize, to: usize, session: u64, response: Response },
    Wake { node: usize, life: u64 },
    Client(usize),
    Trouble,
}

#[derive(Default)]
struct Node {
    raft: Option<Raft>,
    /// Counts its starts.
    life: u64,
    disk: Vec<Record>,
    /// How many of the records are safe.
    safe: usize,
    entries: Vec<Entry>,
    checked: u64,
    /// It does nothing until then, but its clock goes on.
    asleep: u64,
    wake: u64,
}

#[derive(Clone, Copy, Default)]
struct Link {
    /// 0: there is none.
    session: u64,
    /// Nothing gets through.
    cut: bool,
    /// When the last request and the last response arrive. The next ones come after them.
    busy: (u64, u64),
}

/// What a client waits for.
struct Op {
    node: usize,
    life: u64,
    /// Its writes, or none if it reads.
    writes: Vec<Vec<u8>>,
    /// For `swap`s, the old value of each.
    old: Vec<Vec<u8>>,
    /// Everybody could know that this many entries count when it began.
    seen: u64,
    began: u64,
}

struct Sim {
    seed: u64,
    rng: Rng,
    n: usize,
    now: u64,
    events: BTreeMap<(u64, u64), Event>,
    count: u64,
    nodes: Vec<Node>,
    links: Vec<Vec<Link>>,
    clients: Vec<Option<Op>>,
    /// Requests of clients under way.
    ops: HashMap<u64, usize>,
    /// What counts, as the first node said that got there.
    truth: Vec<Entry>,
    seen: u64,
    /// The entries of writes that got `ok`, with the time when they began.
    ok: Vec<(u64, u64)>,
    /// The writes that got `retry`, and when.
    retried: HashMap<Vec<u8>, u64>,
    reads: u64,
    /// The `swap`s that got `ok` and `no`.
    won: u64,
    refused: u64,
    calm: bool,
    /// This one lost its folder and hasn't caught up yet.
    lost: Option<usize>,
    lost_count: u32,
}

impl Sim {
    fn new(seed: u64) -> Sim {
        let mut rng = Rng(seed);
        let n = [3, 3, 3, 3, 5, 5, 1, 2, 4, 7][rng.below(10) as usize];
        Sim::with(seed, n, 4)
    }

    fn with(seed: u64, n: usize, clients: usize) -> Sim {
        Sim {
            seed,
            rng: Rng(seed ^ 0xABCD),
            n,
            now: 0,
            events: BTreeMap::new(),
            count: 0,
            nodes: (0..n).map(|_| Node::default()).collect(),
            links: vec![vec![Link::default(); n]; n],
            clients: (0..clients).map(|_| None).collect(),
            ops: HashMap::new(),
            truth: Vec::new(),
            seen: 0,
            ok: Vec::new(),
            retried: HashMap::new(),
            reads: 0,
            won: 0,
            refused: 0,
            calm: false,
            lost: None,
            lost_count: 0,
        }
    }

    fn at(&mut self, time: u64, event: Event) {
        self.count += 1;
        self.events.insert((time, self.count), event);
    }

    fn after(&mut self, wait: u64, event: Event) {
        self.at(self.now + wait, event);
    }

    // ------------------------------------------------------------ nodes

    fn start(&mut self, i: usize) {
        if self.nodes[i].raft.is_some() {
            return;
        }
        let mut raft = Raft::new(i, self.n, self.rng.below(u64::MAX));
        let node = &mut self.nodes[i];
        (node.life, node.asleep, node.wake) = (node.life + 1, 0, 0);
        node.entries.clear();
        for record in &node.disk {
            raft.remember(record).unwrap();
            keep(&mut node.entries, record);
        }
        raft.start(self.now);
        node.checked = 0;
        node.raft = Some(raft);
        for j in 0..self.n {
            if j != i {
                self.after(1, Event::LinkUp { from: i, to: j });
                self.after(1, Event::LinkUp { from: j, to: i });
            }
        }
        self.work(i);
    }

    /// The power goes. What wasn't safe may be on the disk or not.
    fn stop(&mut self, i: usize) {
        let node = &mut self.nodes[i];
        if node.raft.take().is_none() {
            return;
        }
        let unsafe_ones = (node.disk.len() - node.safe) as u64;
        node.disk.truncate(node.safe + self.rng.below(unsafe_ones + 1) as usize);
        node.safe = node.disk.len();
        for j in 0..self.n {
            self.links[i][j].session = 0;
            self.break_link(j, i);
        }
        for client in 0..self.clients.len() {
            if self.clients[client].as_ref().is_some_and(|op| op.node == i) {
                self.clients[client] = None;
            }
        }
    }

    /// The end that has opened it notices this at once, or only later.
    fn break_link(&mut self, from: usize, to: usize) {
        let session = self.links[from][to].session;
        if session != 0 {
            let wait = if self.rng.one_in(3) { self.rng.below(5000) } else { 1 };
            self.after(wait, Event::LinkDown { from, to, session });
        }
    }

    fn raft(&mut self, i: usize) -> Option<&mut Raft> {
        let now = self.now;
        let raft = self.nodes[i].raft.as_mut()?;
        raft.clock(now);
        Some(raft)
    }

    /// Carries out what the node wants, as `node::Core` does it.
    fn work(&mut self, i: usize) {
        let now = self.now;
        if let Some(raft) = self.raft(i) {
            raft.tick(now);
        }
        loop {
            let node = &mut self.nodes[i];
            let Some(raft) = &mut node.raft else { return };
            if raft.has_swaps() {
                for record in raft.take_records() {
                    keep(&mut node.entries, &record);
                    node.disk.push(record);
                }
                let mut value = newest(&node.entries).map(<[u8]>::to_vec);
                let decided = raft.decide_swaps(|swap| -> Result<bool, ()> {
                    let fits = value.as_ref() == Some(&swap.old);
                    if fits {
                        value = Some(swap.data.clone());
                    }
                    Ok(fits)
                });
                decided.unwrap();
            }
            raft.pump();
            let out = raft.take();
            if out.is_empty() {
                break;
            }
            assert_eq!(out.fatal, None, "seed {}", self.seed);
            for record in &out.records {
                keep(&mut node.entries, record);
            }
            node.disk.extend(out.records);
            for message in out.early {
                self.send(i, message);
            }
            if !self.calm && self.lost.is_none() && self.rng.one_in(3000) {
                self.stop(i);
                return;
            }
            let node = &mut self.nodes[i];
            if node.safe < node.disk.len() {
                node.safe = node.disk.len();
                node.raft.as_mut().unwrap().synced();
            }
            self.compare(i);
            for message in out.sends {
                self.send(i, message);
            }
            for (session, response) in out.responses {
                self.respond(i, session, response);
            }
            for (client, done) in out.done {
                self.done(i, client, done);
            }
        }
        let node = &self.nodes[i];
        let raft = node.raft.as_ref().unwrap();
        let (life, wake) = (node.life, raft.wake_at().max(now + 1));
        if wake < node.wake || node.wake <= now {
            self.nodes[i].wake = wake;
            self.at(wake, Event::Wake { node: i, life });
        }
    }

    /// All nodes have to agree on what counts.
    fn compare(&mut self, i: usize) {
        let node = &mut self.nodes[i];
        let commit = node.raft.as_ref().unwrap().commit();
        for index in node.checked..commit {
            let entry = &node.entries[index as usize];
            match self.truth.get(index as usize) {
                Some(known) => assert_eq!(known, entry, "seed {}: entry {index}", self.seed),
                None => {
                    // What counts has to be safe on more than half of the disks.
                    self.truth.push(entry.clone());
                }
            }
        }
        node.checked = node.checked.max(commit);
    }

    // ------------------------------------------------------------ messages

    fn delay(&mut self) -> u64 {
        match self.rng.below(100) {
            0 if !self.calm => self.rng.below(3000),
            1..10 => self.rng.below(100),
            _ => 1 + self.rng.below(5),
        }
    }

    fn send(&mut self, from: usize, Message { to, mut request, fetch }: Message) {
        if let Request::Append { entries, .. } = &mut request {
            let all = &self.nodes[from].entries;
            *entries = fetch.map(|index| all[index as usize - 1].clone()).collect();
        }
        let delay = self.delay();
        let link = &mut self.links[from][to];
        // Some of what is under way when the connection breaks still arrives.
        if link.session == 0 || (link.cut && !self.rng.one_in(4)) {
            return;
        }
        link.busy.0 = link.busy.0.max(self.now + delay);
        let (time, session) = (link.busy.0, link.session);
        let life = self.nodes[to].life;
        self.at(time, Event::Request { from, to, session, life, request });
    }

    fn respond(&mut self, from: usize, session: u64, response: Response) {
        let delay = self.delay();
        for to in 0..self.n {
            let link = &mut self.links[to][from];
            if link.session == session && !link.cut {
                link.busy.1 = link.busy.1.max(self.now + delay);
                let time = link.busy.1;
                self.at(time, Event::Response { from, to, session, response });
                return;
            }
        }
    }

    // ------------------------------------------------------------ clients

    fn ask(&mut self, client: usize) {
        if self.clients[client].is_some() {
            return;
        }
        let i = self.rng.below(self.n as u64) as usize;
        if self.nodes[i].raft.is_none() {
            return;
        }
        self.count += 1;
        let id = self.count;
        let mut writes = Vec::new();
        if self.rng.one_in(2) {
            for part in 0..=self.rng.below(3) {
                writes.push(format!("{id} {part}").into_bytes());
            }
        }
        let mut old: Vec<Vec<u8>> = Vec::new();
        if !writes.is_empty() && self.rng.one_in(2) {
            // Mostly what the client can know as the newest value, and then what it has just written.
            for part in 0..writes.len() {
                old.push(match self.rng.below(5) {
                    0 => b"something else".to_vec(),
                    1..4 if part > 0 => writes[part - 1].clone(),
                    _ => newest(&self.truth).unwrap_or_default().to_vec(),
                });
            }
        }
        let life = self.nodes[i].life;
        let (seen, began) = (self.seen, self.now);
        let op = Op { node: i, life, writes: writes.clone(), old: old.clone(), seen, began };
        self.clients[client] = Some(op);
        self.ops.insert(id, client);
        let raft = self.raft(i).unwrap();
        if writes.is_empty() {
            raft.read(id);
        } else if old.is_empty() {
            raft.write(id, writes);
        } else {
            let swaps = old.into_iter().zip(writes).map(|(old, data)| Swap { old, data });
            raft.swap(id, swaps.collect());
        }
        self.work(i);
    }

    fn done(&mut self, i: usize, id: u64, done: Done) {
        let client = self.ops.remove(&id).expect("only one answer");
        let Some(op) = self.clients[client].take() else { return };
        assert_eq!((op.node, op.life), (i, self.nodes[i].life));
        assert!(self.now <= op.began + 2 * GIVE_UP + ALONE + 3000, "seed {}: it took too long", self.seed);
        let commit = self.nodes[i].raft.as_ref().unwrap().commit();
        match done {
            Done::Read => {
                assert!(op.writes.is_empty());
                assert!(commit >= op.seen, "seed {}: an old answer", self.seed);
                self.seen = self.seen.max(commit);
                self.reads += 1;
            }
            Done::Wrote(first) => {
                assert!(op.old.is_empty());
                for (n, data) in (first..).zip(&op.writes) {
                    self.wrote(&op, n, data);
                }
            }
            Done::Swapped(swapped) => {
                assert_eq!(swapped.len(), op.old.len());
                for ((n, data), old) in swapped.into_iter().zip(&op.writes).zip(&op.old) {
                    if let Some(n) = n {
                        let at = self.wrote(&op, n, data);
                        // Nobody came in between.
                        assert_eq!(newest(&self.truth[..at]), Some(&old[..]), "seed {}", self.seed);
                        self.won += 1;
                    } else {
                        // At some moment since it was asked, there was something else.
                        let mut then = op.seen as usize..=self.truth.len();
                        let other = then.any(|len| newest(&self.truth[..len]) != Some(old));
                        assert!(other, "seed {}: a wrong `no`", self.seed);
                        assert!(self.truth.iter().all(|entry| entry.data != *data));
                        self.refused += 1;
                    }
                }
            }
            Done::Retry => {
                for data in op.writes {
                    self.retried.insert(data, self.now);
                }
            }
        }
    }

    /// Looks at a write that got `ok`, and returns how many entries are before it.
    fn wrote(&mut self, op: &Op, n: u64, data: &[u8]) -> usize {
        let at = self.truth.iter().rposition(|e| e.n == n && !e.data.is_empty());
        let at = at.expect("it counts");
        assert_eq!(self.truth[at].data, data);
        let index = at as u64 + 1;
        assert!(index > op.seen, "seed {}: a write in the past", self.seed);
        self.ok.push((index, op.began));
        self.seen = self.seen.max(index);
        let copies = self.nodes.iter().filter(|node| {
            let safe = &node.disk[..node.safe];
            safe.iter().any(|r| matches!(r, Record::Entry { entry, .. } if entry.data == data))
        });
        // One that has just lost its folder may have had it.
        let copies = copies.count() + self.lost.is_some() as usize;
        assert!(copies > self.n / 2, "seed {}: not safe", self.seed);
        at
    }

    /// A write that got `retry` may be there, but not behind one that began later and got `ok`.
    fn nothing_turned_up_late(&self) {
        for (i, entry) in self.truth.iter().enumerate() {
            if let Some(&time) = self.retried.get(&entry.data) {
                let index = i as u64 + 1;
                let late = self.ok.iter().any(|&(ok, began)| began >= time && ok < index);
                assert!(!late, "seed {}: entry {index} came after its `retry`", self.seed);
            }
        }
    }

    // ------------------------------------------------------------ trouble

    fn trouble(&mut self) {
        let i = self.rng.below(self.n as u64) as usize;
        if let Some(lost) = self.lost {
            // While somebody has lost its folder, all others have to be there.
            let raft = self.nodes[lost].raft.as_ref().unwrap();
            if raft.born && raft.last() >= raft.floor {
                self.lost = None;
            }
            return;
        }
        match self.rng.below(12) {
            0 | 1 => self.stop(i),
            2..5 => self.start(i),
            5 => {
                let all = self.rng.one_in(2);
                for j in 0..self.n {
                    if all || self.rng.one_in(2) {
                        self.cut(i, j, true);
                        // Sometimes only one direction.
                        if !self.rng.one_in(4) {
                            self.cut(j, i, true);
                        }
                    }
                }
            }
            6 | 7 => self.heal(),
            8 | 9 => {
                let wait = self.rng.below(4000);
                self.nodes[i].asleep = self.now + wait;
            }
            10 if self.nodes.iter().all(|node| node.life > 0) => {
                self.heal();
                (0..self.n).for_each(|j| self.nodes[j].asleep = 0);
                (0..self.n).for_each(|j| self.start(j));
                if self.n > 1 {
                    self.lose_folder(i);
                }
            }
            _ => {}
        }
    }

    fn lose_folder(&mut self, i: usize) {
        self.stop(i);
        self.nodes[i].disk.clear();
        self.nodes[i].safe = 0;
        self.start(i);
        self.lost = Some(i);
        self.lost_count += 1;
    }

    fn cut(&mut self, i: usize, j: usize, cut: bool) {
        self.links[i][j].cut = cut;
        if cut {
            self.break_link(i, j);
        }
    }

    fn heal(&mut self) {
        for i in 0..self.n {
            for j in 0..self.n {
                self.cut(i, j, false);
            }
        }
    }

    // ------------------------------------------------------------ time

    fn step(&mut self) {
        let ((time, _), event) = self.events.pop_first().expect("there is always something");
        self.now = time;
        // A node that sleeps gets everything when it wakes up, in the same order.
        let who = match event {
            Event::LinkUp { from, .. } | Event::LinkDown { from, .. } => Some(from),
            Event::Request { to, .. } | Event::Response { to, .. } => Some(to),
            Event::Wake { node, .. } => Some(node),
            _ => None,
        };
        if let Some(wake) = who.map(|i| self.nodes[i].asleep).filter(|&wake| wake > time) {
            return self.at(wake, event);
        }
        match event {
            Event::LinkUp { from, to } => {
                let both = [from, to].iter().all(|&i| self.nodes[i].raft.is_some());
                if !both || self.links[from][to].session != 0 {
                    return;
                }
                if self.links[from][to].cut {
                    return self.after(200, Event::LinkUp { from, to });
                }
                self.count += 1;
                self.links[from][to] = Link { session: self.count, cut: false, busy: (time, time) };
                self.raft(from).unwrap().link_up(to);
                self.work(from);
            }
            Event::LinkDown { from, to, session } => {
                if self.links[from][to].session == session {
                    self.links[from][to].session = 0;
                    self.after(200, Event::LinkUp { from, to });
                    if let Some(raft) = self.raft(from) {
                        raft.link_down(to);
                        self.work(from);
                    }
                }
            }
            Event::Request { from, to, session, life, request } => {
                if self.nodes[to].life == life {
                    if let Some(raft) = self.raft(to) {
                        raft.request(from, session, request);
                        self.work(to);
                    }
                }
            }
            Event::Response { from, to, session, response } => {
                if self.links[to][from].session == session {
                    self.raft(to).unwrap().response(from, response);
                    self.work(to);
                }
            }
            Event::Wake { node, life } => {
                if self.nodes[node].life == life && self.nodes[node].wake <= time {
                    self.work(node);
                }
            }
            Event::Client(client) => {
                self.ask(client);
                let wait = 1 + self.rng.below(60);
                self.after(wait, Event::Client(client));
            }
            Event::Trouble => {
                if !self.calm {
                    self.trouble();
                    let wait = self.rng.below(1500);
                    self.after(wait, Event::Trouble);
                }
            }
        }
    }

    fn run(&mut self, time: u64) {
        let end = self.now + time;
        while self.events.first_key_value().is_some_and(|(&(at, _), _)| at <= end) {
            self.step();
        }
        self.now = end;
    }

    /// Runs until something was written and something was read, and says how long it took.
    fn until_it_answers(&mut self, most: u64) -> u64 {
        let (began, ok, reads) = (self.now, self.ok.len(), self.reads);
        // What is under way may have begun long ago.
        while !(self.ok[ok..].iter().any(|&(_, at)| at >= began) && self.reads > reads) {
            assert!(self.now < began + most, "seed {}: no answer", self.seed);
            self.run(10);
        }
        self.now - began
    }
}

fn keep(entries: &mut Vec<Entry>, record: &Record) {
    if let Record::Entry { index, entry, .. } = record {
        entries.truncate(*index as usize - 1);
        entries.push(entry.clone());
    }
}

/// All writes go to the same key here.
fn newest(entries: &[Entry]) -> Option<&[u8]> {
    entries.iter().rev().map(|entry| &entry.data[..]).find(|data| !data.is_empty())
}

/// How many writes, reads and lost folders there were, and `swap`s that got `ok` and `no`.
fn a_bad_day(seed: u64) -> [u64; 5] {
    let mut sim = Sim::new(seed);
    // They don't all start at the same time, and some maybe not at all for now.
    for i in 0..sim.n {
        if i == 0 || !sim.rng.one_in(4) {
            sim.start(i);
        }
    }
    (0..sim.clients.len()).for_each(|client| sim.after(1, Event::Client(client)));
    sim.after(100, Event::Trouble);
    sim.run(30_000);

    // Now more than half are there and reach each other, and the rest is gone or cut off.
    while sim.lost.is_some() {
        sim.run(100);
        sim.trouble();
    }
    sim.calm = true;
    sim.heal();
    let mut order: Vec<usize> = (0..sim.n).collect();
    for i in 1..sim.n {
        let j = sim.rng.below(i as u64 + 1) as usize;
        order.swap(i, j);
    }
    let gone = sim.rng.below(sim.n.div_ceil(2) as u64) as usize;
    for (k, &i) in order.iter().enumerate() {
        sim.nodes[i].asleep = 0;
        if k >= gone {
            sim.start(i);
        } else if sim.rng.one_in(2) {
            sim.stop(i);
        } else {
            (0..sim.n).for_each(|j| (sim.cut(i, j, true), sim.cut(j, i, true)).0);
        }
    }
    sim.until_it_answers(10_000);
    // Everybody who is there catches up.
    sim.run(5_000);
    let most = order[gone..].iter().map(|&i| sim.nodes[i].checked).max().unwrap();
    assert!(most as usize + 200 > sim.truth.len());
    for &i in &order[gone..] {
        assert!(sim.nodes[i].checked + 200 > most, "seed {seed}: node {i} is behind");
        // What the disk says about itself isn't far behind either.
        let mut raft = Raft::new(i, sim.n, 1);
        sim.nodes[i].disk.iter().for_each(|record| raft.remember(record).unwrap());
        assert!(raft.commit + 200 > most, "seed {seed}: the disk of node {i} is behind");
    }
    sim.nothing_turned_up_late();
    [sim.ok.len() as u64, sim.reads, sim.lost_count as u64, sim.won, sim.refused]
}

/// For cases that are too rare to rely on chance.
fn node_with(records: &[Record]) -> Raft {
    let mut raft = Raft::new(0, 3, 1);
    records.iter().for_each(|record| raft.remember(record).unwrap());
    raft.start(0);
    raft
}

#[test]
fn a_lost_vote_is_not_given_twice() {
    let mut raft = node_with(&[]);
    for node in [1, 2] {
        raft.link_up(node);
        let hello = Response::Hello { born: true, known: 7, term: 5, last: (4, 9) };
        raft.response(node, hello);
    }
    raft.take();
    let mut ask = |term, last| {
        raft.request(1, 1, Request::Vote { term, trial: false, last, known: 7 });
        let responses = raft.take().responses;
        matches!(responses[..], [(1, Response::Vote { granted: true, .. })])
    };
    // In this term it may have voted already.
    assert!(!ask(5, (4, 9)));
    // And this one may not have what it has confirmed.
    assert!(!ask(6, (4, 8)));
    assert!(ask(6, (4, 9)));
}

#[test]
fn an_entry_of_an_earlier_leader_counts_only_with_one_of_this_one() {
    let old = Entry { term: 2, n: 1, data: b"old".to_vec() };
    let mut raft = node_with(&[
        Record::Born { term: 0, spent: false, floor: (0, 0) },
        Record::Entry { index: 1, commit: 0, entry: old },
        Record::Vote { term: 3, vote: Some(0) },
    ]);
    raft.link_up(1);
    raft.tick(1000);
    for trial in [true, false] {
        raft.response(1, Response::Vote { asked: 4, trial, term: 3 + !trial as u64, granted: true });
    }
    assert!(raft.leads());
    raft.pump();
    raft.take();
    raft.synced();
    // More than half have it, but a node with something newer could still replace it.
    let has = |upto| {
        Response::Append { asked: 4, term: 4, round: 0, fits: true, more: true, upto, known: 7 }
    };
    raft.response(1, has(1));
    assert_eq!(raft.commit(), 0);
    raft.response(1, has(2));
    assert_eq!(raft.commit(), 2);
}

#[test]
fn many_bad_days() {
    let days: u64 = std::env::var("DAYS").map_or(400, |days| days.parse().unwrap());
    let first: u64 = std::env::var("FIRST").map_or(0, |first| first.parse().unwrap());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() as u64);
    let add = |a: [u64; 5], b: [u64; 5]| std::array::from_fn(|i| a[i] + b[i]);
    let sums = std::thread::scope(|s| {
        let threads: Vec<_> = (0..threads)
            .map(|t| {
                s.spawn(move || {
                    let mine = (first..first + days).filter(|seed| seed % threads == t);
                    mine.map(a_bad_day).fold([0; 5], add)
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect::<Vec<_>>()
    });
    // It isn't worth much if hardly anything happened.
    let [ok, reads, lost, won, refused] = sums.into_iter().fold([0; 5], add);
    println!("{ok} writes, {reads} reads, {lost} folders lost, {won} swaps, {refused} refused");
    assert!(ok > 100 * days && reads > 100 * days && lost > days / 4);
    assert!(won > 20 * days && refused > 20 * days);
}
