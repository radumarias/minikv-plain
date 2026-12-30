//! How the nodes of a group agree. This is Raft, with what a node needs around it, and without any
//! input or output: `node` feeds it with what happened and carries out what stands in `Output`, and
//! `sim` does the same with a whole group in memory.
//!
//! * One node leads. All writes go through its log, and one counts (is committed) when it is on the
//!   disks of more than half of the nodes. `put`s and `del`s get their number N when they enter the
//!   log. The empty entry that starts each leader's time has none.
//! * A node that doesn't lead passes on what its clients want. For a `get` it only asks the leader
//!   how far the log counts, waits until it has got that far itself, and answers then. The leader
//!   says so only after more than half of the nodes have confirmed that it still leads.
//! * A `swap` is decided by the leader alone, by what its whole log says at that moment, also the
//!   part that doesn't count yet. If the old value fits, an ordinary `put` goes into the log right
//!   there. It can only count together with all that stands before it, so whoever wins has really
//!   replaced that value. A `no` says something about the log too: it leaves when the log up to there
//!   counts and, as for a `get`, more than half have confirmed the leader.
//! * **When a key ends** isn't up to anybody's clock alone, or two nodes could say different things.
//!   The group has a time of its own, and it is what the log says: a `put` with a time brings along
//!   how late it is, and an entry can say nothing but that. A key has ended when an entry that counts
//!   says that it is late enough, for everybody and for good. The leader looks at its clock. If a key
//!   should have ended by now and the log doesn't say so yet, it adds such an entry before it answers
//!   anything. The time never goes back: a new leader starts from what the log says, or from its own
//!   clock if that is later, and goes on from there.
//! * Before a node asks for votes, it asks whether it would get them. So one that was away doesn't
//!   disturb the others.
//! * **After `retry` a write can't turn up later**, over one that was answered with `ok` meanwhile.
//!   Once a write is in a leader's log this comes by itself: later ones stand behind it, or it is
//!   lost. For one on its way to the leader, there are tickets. The leader keeps sending them, takes
//!   no write whose ticket is older than `TICKET`, and the other node doesn't say `retry` before
//!   that time is over, unless the leader has said no.
//! * **An empty folder** can be that of a new node, or one that has lost what it had promised: votes,
//!   and writes that it had confirmed. So a node without a past first looks around. If nobody has
//!   ever heard of it, it is new. The others remember that before they count on anything it says. If
//!   it isn't new, it needs an answer from all others. Then it votes in none of the times that they
//!   know of, and for nobody whose log is behind the best one that it has seen (`floor`). Nodes keep
//!   telling each other whom they know, so usually it is enough that anybody is there.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;

use crate::log::Moment;
use crate::wire::{decode_data, encode_time, is_write, stamp};

/// All times are in milliseconds.
const BEAT: u64 = 100;
/// A node that hasn't heard from the leader for this long, and up to twice as long, wants to lead.
const PATIENCE: u64 = 1000;
/// A leader that hasn't heard from more than half for this long stops.
const ALONE: u64 = 2000;
const TICKET: u64 = 1000;
/// Clocks don't run at quite the same speed.
const TICKET_IS_OVER: u64 = TICKET + 250;
/// How long a node without a past waits for all others, if those that are there don't know it.
const LOOK_AROUND: u64 = 3000;
/// How often it asks them meanwhile. They may just have heard of it from somebody else.
const HELLO_AGAIN: u64 = 500;
/// How long a client waits if the leader is there but doesn't answer.
const GIVE_UP: u64 = 4000;
/// And how long for a node that still has to catch up. Another one may know more.
const CATCH_UP: u64 = 2000;
/// How long the disk may be behind with what counts, if nothing else is written.
const SAVE_COMMIT: u64 = 500;
/// How many bytes go to another node at once, if it isn't a single entry.
const BYTES_AT_ONCE: u64 = 500_000;
const ENTRIES_AT_ONCE: u64 = 4000;

/// The term and the index of the last entry of a log. The greater one knows more.
pub type Last = (u64, u64);

/// An entry of the log as it goes from node to node.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub term: u64,
    /// The number of the last write up to here.
    pub n: u64,
    /// Empty for the first entry of a leader. `wire` knows what else stands there.
    pub data: Vec<u8>,
}

/// What a node has to remember. The state on the disk is what all of them, one after the other, say.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    /// It has looked around and takes part from now on.
    Born { term: u64, spent: bool, floor: Last },
    /// These nodes have taken part, one bit for each.
    Known(u8),
    Vote { term: u64, vote: Option<u8> },
    /// Takes the place of an earlier one with this index and of all behind that.
    Entry { index: u64, commit: u64, entry: Entry },
    /// So many entries count.
    Commit(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Hello,
    Vote { term: u64, trial: bool, last: Last, known: u8 },
    /// The entries follow the one that `prev` names.
    Append { term: u64, round: u64, prev: Last, commit: u64, ticket: u64, known: u8, entries: Vec<Entry> },
    Write { id: u64, term: u64, ticket: u64, data: Vec<Vec<u8>> },
    Read { id: u64, term: u64 },
    Swap { id: u64, term: u64, ticket: u64, swaps: Vec<Swap> },
}

/// A write that is only made if its key has the value `old`.
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub old: Vec<u8>,
    pub data: Vec<u8>,
}

/// What became of several `swap`s: the number of the write, or none if the value was another one.
pub type Swapped = Vec<Option<u64>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Response {
    Hello { born: bool, known: u8, term: u64, last: Last },
    /// It is still looking around.
    NotReady,
    Vote { asked: u64, trial: bool, term: u64, granted: bool },
    /// `upto`: its log is the same as the leader's up to here, or if not `fits`, may be.
    Append { asked: u64, term: u64, round: u64, fits: bool, more: bool, upto: u64, known: u8 },
    /// The number of the first of the writes. None: they weren't or may not have been made.
    Write { id: u64, first: Option<u64> },
    /// So many entries have to count before the answer is right.
    Read { id: u64, index: Option<u64> },
    /// None: as for `Write`.
    Swap { id: u64, swapped: Option<Swapped> },
}

/// What became of something that a client wanted.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    /// The number of the first of the writes. The others follow.
    Wrote(u64),
    Swapped(Swapped),
    /// Now it can be read what this node has.
    Read,
    Retry,
}

#[derive(Debug, PartialEq)]
pub struct Message {
    pub to: usize,
    pub request: Request,
    /// An `Append` leaves without its entries. Whoever sends it puts these in.
    pub fetch: Range<u64>,
}

/// What has to be done, in this order.
#[derive(Default, Debug)]
pub struct Output {
    /// To be written.
    pub records: Vec<Record>,
    /// Can leave as soon as the records are written, and before they are safe.
    pub early: Vec<Message>,
    /// All others only when they are safe.
    pub sends: Vec<Message>,
    /// With the connection that the request came from.
    pub responses: Vec<(u64, Response)>,
    pub done: Vec<(u64, Done)>,
    /// The node can't go on.
    pub fatal: Option<String>,
}

impl Output {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
            && self.early.is_empty()
            && self.sends.is_empty()
            && self.responses.is_empty()
            && self.done.is_empty()
            && self.fatal.is_none()
    }
}

#[derive(Clone, Copy)]
struct Meta {
    term: u64,
    n: u64,
    len: u32,
    /// How late it was in the group.
    time: Moment,
}

/// Who wants something of the leader.
#[derive(Clone, Copy)]
enum Asker {
    Client(u64),
    Node { conn: u64, id: u64 },
}

struct Write {
    index: u64,
    first: u64,
    from: Asker,
}

struct Read {
    index: u64,
    round: u64,
    from: Asker,
}

/// `swap`s that are decided.
struct Decided {
    /// Has to count, and `round` has to be confirmed, before the answer is right.
    index: u64,
    round: u64,
    swapped: Swapped,
    from: Asker,
}

#[derive(Default)]
struct Leading {
    /// Where its own time starts.
    start: u64,
    round: u64,
    /// Somebody waits for a new round.
    hurry: bool,
    next_beat: u64,
    writes: VecDeque<Write>,
    reads: VecDeque<Read>,
    /// What waits for `decide`, and the `swap`s that wait for their answer.
    new_reads: Vec<Asker>,
    new_swaps: Vec<(Vec<Swap>, Asker)>,
    decided: VecDeque<Decided>,
    /// How late it is.
    time: Moment,
}

enum Role {
    Follower,
    /// Wants to lead, and has these votes. In a trial it only asks whether it would get them.
    Candidate { trial: bool, votes: u8 },
    Leader(Leading),
}

/// Something of a client that the leader was asked for.
struct Ask {
    client: u64,
    to: usize,
    write: bool,
    /// The leader won't take it any more after this.
    over: u64,
    until: u64,
}

/// A `get` that waits until this node has got as far as the leader was.
struct Wait {
    client: u64,
    index: u64,
    until: u64,
}

#[derive(Default)]
struct Peer {
    up: bool,
    hello: Option<Response>,
    // What a leader knows of it.
    next: u64,
    same: u64,
    /// Entries are on their way.
    sent: bool,
    /// It takes no entries yet.
    not_ready: bool,
    round: u64,
    heard: u64,
}

pub struct Raft {
    me: usize,
    n: usize,
    random: u64,
    now: u64,
    time: Moment,

    // What the records say.
    born: bool,
    known: u8,
    term: u64,
    vote: Option<u8>,
    floor: Last,
    log: Vec<Meta>,
    commit: u64,

    started: u64,
    next_hello: u64,
    role: Role,
    leader: Option<usize>,
    /// When it last heard from a leader.
    heard: Option<u64>,
    deadline: u64,
    /// The newest ticket of this leader, and when it came.
    ticket: Option<(u64, u64)>,
    /// Up to here the log is the same as that of the leader.
    verified: u64,
    leader_commit: u64,
    /// So much of the log is safe on the own disk.
    synced: u64,
    /// What the disk says of `commit`, and by when it has to say more.
    saved_commit: u64,
    save_by: Option<u64>,
    peers: Vec<Peer>,
    asks: BTreeMap<u64, Ask>,
    last_id: u64,
    waits: Vec<Wait>,
    /// Nothing may leave early.
    hold: bool,
    out: Output,
}

impl Raft {
    pub fn new(me: usize, n: usize, random: u64) -> Raft {
        Raft {
            me,
            n,
            random: random | 1,
            now: 0,
            time: Moment(0),
            born: false,
            known: 0,
            term: 0,
            vote: None,
            floor: (0, 0),
            log: Vec::new(),
            commit: 0,
            started: 0,
            next_hello: 0,
            role: Role::Follower,
            leader: None,
            heard: None,
            deadline: 0,
            ticket: None,
            verified: 0,
            leader_commit: 0,
            synced: 0,
            saved_commit: 0,
            save_by: None,
            peers: (0..n).map(|_| Peer::default()).collect(),
            asks: BTreeMap::new(),
            last_id: 0,
            waits: Vec::new(),
            hold: false,
            out: Output::default(),
        }
    }

    // ------------------------------------------------------------ the past

    /// Takes in what the disk remembers. Fails if this can't have been written by a node.
    pub fn remember(&mut self, record: &Record) -> Result<(), &'static str> {
        match record {
            Record::Entry { index, commit, entry } => {
                if *index == 0 || *index > self.last_index() + 1 || *index <= self.commit {
                    return Err("an entry is in the wrong place");
                }
                self.log.truncate(*index as usize - 1);
                self.push(entry);
                self.commit = self.commit.max(*commit);
            }
            Record::Commit(commit) => self.commit = self.commit.max(*commit),
            Record::Born { term, spent, floor } => {
                self.born = true;
                self.term = *term;
                // Nobody has this number, so nobody gets this vote.
                self.vote = spent.then_some(u8::MAX);
                self.floor = *floor;
            }
            Record::Known(bits) => self.known |= bits,
            Record::Vote { term, vote } => (self.term, self.vote) = (*term, *vote),
        }
        if self.commit > self.last_index() {
            return Err("more counts than there is");
        }
        Ok(())
    }

    /// Everything is remembered. The time starts.
    pub fn start(&mut self, now: u64, time: Moment) {
        self.clock(now, time);
        self.started = self.now;
        self.synced = self.last_index();
        self.saved_commit = self.commit;
        self.wait_a_bit();
        self.look_around();
    }

    fn save(&mut self, record: Record) {
        self.out.records.push(record);
    }

    // ------------------------------------------------------------ small things

    pub fn commit(&self) -> u64 {
        self.commit
    }

    pub fn leads(&self) -> bool {
        matches!(self.role, Role::Leader(_))
    }

    /// It has a past that it lost, and not all others are there to tell it.
    pub fn waits_for_all(&self) -> bool {
        !self.born
            && self.now >= self.started + LOOK_AROUND
            && self.hellos().any(|(known, ..)| known & self.bit(self.me) != 0)
    }

    fn bit(&self, node: usize) -> u8 {
        1 << node
    }

    fn majority(&self) -> usize {
        self.n / 2 + 1
    }

    fn others(&self) -> impl Iterator<Item = usize> + use<> {
        let me = self.me;
        (0..self.n).filter(move |&p| p != me)
    }

    fn last_index(&self) -> u64 {
        self.log.len() as u64
    }

    fn term_at(&self, index: u64) -> u64 {
        if index == 0 { 0 } else { self.log[index as usize - 1].term }
    }

    fn last_n(&self) -> u64 {
        self.log.last().map_or(0, |meta| meta.n)
    }

    fn time_at(&self, index: u64) -> Moment {
        if index == 0 { Moment(0) } else { self.log[index as usize - 1].time }
    }

    fn last_time(&self) -> Moment {
        self.time_at(self.last_index())
    }

    fn push(&mut self, entry: &Entry) {
        let time = decode_data(&entry.data).and_then(|(_, time)| time).unwrap_or_default();
        let time = time.max(self.last_time());
        self.log.push(Meta { term: entry.term, n: entry.n, len: entry.data.len() as u32, time });
    }

    fn last(&self) -> Last {
        (self.term_at(self.last_index()), self.last_index())
    }

    fn random(&mut self, below: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % below
    }

    /// After a start nobody may be leading, so that goes fast. If somebody is, the others say no.
    fn wait_a_bit(&mut self) {
        self.deadline = self.now + BEAT + self.random(4 * BEAT);
    }

    fn be_patient(&mut self) {
        self.deadline = self.now + PATIENCE + self.random(PATIENCE);
    }

    fn send(&mut self, to: usize, request: Request) {
        if self.peers[to].up {
            self.out.sends.push(Message { to, request, fetch: 0..0 });
        }
    }

    fn done(&mut self, client: u64, done: Done) {
        self.out.done.push((client, done));
    }

    // ------------------------------------------------------------ the first start

    fn hellos(&self) -> impl Iterator<Item = (u8, bool, u64, Last)> + '_ {
        self.peers.iter().filter_map(|peer| match peer.hello {
            Some(Response::Hello { born, known, term, last }) => Some((known, born, term, last)),
            _ => None,
        })
    }

    /// Finds out whether a node without a past is new, or has lost it.
    fn look_around(&mut self) {
        if self.born {
            return;
        }
        let count = self.hellos().count() + 1;
        let known = self.hellos().fold(0, |sum, (known, ..)| sum | known);
        let is_known = known & self.bit(self.me) != 0;
        let all = count == self.n;
        let enough = count >= self.majority() && self.now >= self.started + LOOK_AROUND;
        let born = if is_known && all {
            Record::Born {
                term: self.hellos().map(|(_, _, term, _)| term).max().unwrap_or(0),
                spent: true,
                floor: self.hellos().map(|(.., last)| last).max().unwrap_or((0, 0)),
            }
        } else if !is_known && (all || enough) {
            Record::Born { term: 0, spent: false, floor: (0, 0) }
        } else {
            return;
        };
        self.remember(&born).expect("it fits to nothing");
        self.save(born);
        let there = (0..self.n)
            .filter(|&p| matches!(self.peers[p].hello, Some(Response::Hello { born: true, .. })))
            .fold(known, |sum, p| sum | self.bit(p));
        self.now_known(there);
        self.wait_a_bit();
    }

    /// Remembers who has taken part, before it counts on what they say.
    fn now_known(&mut self, bits: u8) {
        if self.known | bits != self.known {
            self.known |= bits;
            self.save(Record::Known(self.known));
            self.hold = true;
        }
    }

    // ------------------------------------------------------------ who leads

    /// Leads no more, or follows another one, or none.
    fn follow(&mut self, term: u64, leader: Option<usize>) {
        if term > self.term {
            (self.term, self.vote) = (term, None);
            self.save(Record::Vote { term, vote: None });
            (self.ticket, self.verified, self.leader_commit) = (None, 0, 0);
        }
        if let Role::Leader(leading) = std::mem::replace(&mut self.role, Role::Follower) {
            for write in leading.writes {
                self.answer_write(write.from, None);
            }
            for read in leading.reads {
                self.answer_read(read.from, None);
            }
            for from in leading.new_reads {
                self.answer_read(from, None);
            }
            let decided = leading.decided.into_iter().map(|decided| decided.from);
            for from in leading.new_swaps.into_iter().map(|(_, from)| from).chain(decided) {
                self.answer_swap(from, None);
            }
            self.be_patient();
        }
        self.set_leader(leader);
    }

    fn set_leader(&mut self, leader: Option<usize>) {
        if self.leader != leader {
            if let Some(old) = self.leader {
                self.no_answer_from(old);
            }
            self.leader = leader;
        }
    }

    /// Asks for votes, or in a trial whether it would get them.
    fn stand(&mut self, trial: bool) {
        self.set_leader(None);
        self.be_patient();
        if self.last() < self.floor {
            return;
        }
        if !trial {
            self.term += 1;
            self.vote = Some(self.me as u8);
            self.save(Record::Vote { term: self.term, vote: self.vote });
            (self.ticket, self.verified, self.leader_commit) = (None, 0, 0);
        }
        self.role = Role::Candidate { trial, votes: self.bit(self.me) };
        for to in self.others() {
            self.ask_for_vote(to);
        }
        self.count_votes();
    }

    fn ask_for_vote(&mut self, to: usize) {
        if let Role::Candidate { trial, .. } = self.role {
            let term = self.term + trial as u64;
            self.send(to, Request::Vote { term, trial, last: self.last(), known: self.known });
        }
    }

    fn count_votes(&mut self) {
        match self.role {
            Role::Candidate { trial, votes } if votes.count_ones() as usize >= self.majority() => {
                if trial { self.stand(false) } else { self.lead() }
            }
            _ => {}
        }
    }

    fn lead(&mut self) {
        let start = self.last_index() + 1;
        for peer in &mut self.peers {
            (peer.next, peer.same, peer.round) = (start, 0, 0);
            (peer.sent, peer.not_ready, peer.heard) = (false, false, self.now);
        }
        let (next_beat, time) = (self.now, self.time.max(self.last_time()));
        self.role = Role::Leader(Leading { start, next_beat, time, ..Leading::default() });
        self.leader = Some(self.me);
        self.add(self.term, Vec::new());
    }

    fn vote(&mut self, from: usize, term: u64, trial: bool, last: Last) -> Response {
        let knows_enough = last >= self.last().max(self.floor);
        let granted = if trial {
            let hears_one = self.heard.is_some_and(|at| self.now < at + PATIENCE);
            term > self.term && knows_enough && !hears_one && !self.leads()
        } else {
            if term > self.term {
                self.follow(term, None);
            }
            let free = self.vote.is_none() || self.vote == Some(from as u8);
            let granted = term == self.term && free && knows_enough;
            if granted {
                if self.vote.is_none() {
                    self.vote = Some(from as u8);
                    self.save(Record::Vote { term, vote: self.vote });
                }
                self.be_patient();
            }
            granted
        };
        Response::Vote { asked: term, trial, term: self.term, granted }
    }

    // ------------------------------------------------------------ the log

    /// Adds an entry of its own, or as a follower one of the leader.
    fn add(&mut self, term: u64, data: Vec<u8>) {
        let n = self.last_n() + is_write(&data) as u64;
        self.put(self.last_index() + 1, Entry { term, n, data });
    }

    fn put(&mut self, index: u64, entry: Entry) {
        self.log.truncate(index as usize - 1);
        self.push(&entry);
        self.saved_commit = self.commit;
        self.save(Record::Entry { index, commit: self.commit, entry });
    }

    /// The records of the last output are safe on the disk.
    pub fn synced(&mut self) {
        self.synced = self.last_index();
        self.count_copies();
    }

    /// As a leader, finds out what is on more than half of the disks.
    fn count_copies(&mut self) {
        if !self.leads() {
            return;
        }
        let mut same: Vec<u64> = self.others().map(|p| self.peers[p].same).collect();
        same.push(self.synced);
        same.sort_unstable();
        let index = same[self.n - self.majority()];
        // An older entry can still be replaced, even if it is on more than half of them.
        if index > self.commit && self.term_at(index) == self.term {
            self.now_counts(index);
        }
        self.answer_reads();
    }

    fn now_counts(&mut self, index: u64) {
        if index <= self.commit {
            return;
        }
        self.commit = index;
        if let Role::Leader(leading) = &mut self.role {
            let ready = leading.writes.partition_point(|write| write.index <= index);
            let ready: Vec<Write> = leading.writes.drain(..ready).collect();
            for write in ready {
                self.answer_write(write.from, Some(write.first));
            }
        }
        let (ready, waits) = std::mem::take(&mut self.waits)
            .into_iter()
            .partition::<Vec<_>, _>(|wait| wait.index <= index);
        self.waits = waits;
        for wait in ready {
            self.done(wait.client, Done::Read);
        }
    }

    /// Whether more than half have said in this round, or a later one, that this one leads.
    fn is_confirmed(&self, round: u64) -> bool {
        let others = self.others().filter(|&p| self.peers[p].round >= round).count();
        others + 1 >= self.majority()
    }

    fn answer_reads(&mut self) {
        loop {
            let Role::Leader(leading) = &self.role else { return };
            let Some(read) = leading.reads.front() else { break };
            if !self.is_confirmed(read.round) || self.commit < read.index {
                break;
            }
            let (from, index) = (read.from, read.index);
            if let Role::Leader(leading) = &mut self.role {
                leading.reads.pop_front();
            }
            self.answer_read(from, Some(index));
        }
        loop {
            let Role::Leader(leading) = &self.role else { return };
            let Some(decided) = leading.decided.front() else { return };
            if !self.is_confirmed(decided.round) || self.commit < decided.index {
                return;
            }
            if let Role::Leader(leading) = &mut self.role {
                if let Some(Decided { from, swapped, .. }) = leading.decided.pop_front() {
                    self.answer_swap(from, Some(swapped));
                }
            }
        }
    }

    /// As a leader, sends what is due.
    pub fn pump(&mut self) {
        let Role::Leader(leading) = &mut self.role else { return };
        let beat = self.now >= leading.next_beat || leading.hurry;
        if leading.hurry {
            leading.round += 1;
            leading.hurry = false;
        }
        if beat {
            leading.next_beat = self.now + BEAT;
        }
        let round = leading.round;
        for to in self.others() {
            let peer = &self.peers[to];
            if !peer.up {
                continue;
            }
            let more = !peer.sent && !peer.not_ready && peer.next <= self.last_index();
            if !more && !beat {
                continue;
            }
            // While entries are on their way, it is only sure that the log is the same up to `same`.
            let prev = if peer.sent { peer.same } else { peer.next - 1 };
            let fetch = if more { self.fetch(peer.next) } else { 0..0 };
            let request = Request::Append {
                term: self.term,
                round,
                prev: (self.term_at(prev), prev),
                commit: self.commit,
                ticket: self.now,
                known: self.known,
                entries: Vec::new(),
            };
            self.peers[to].sent |= more;
            let message = Message { to, request, fetch };
            if self.hold { self.out.sends.push(message) } else { self.out.early.push(message) }
        }
        // Alone, it needs nobody to confirm anything.
        self.answer_reads();
    }

    fn fetch(&self, first: u64) -> Range<u64> {
        let mut bytes = 0;
        let mut end = first;
        while end <= self.last_index() && end - first < ENTRIES_AT_ONCE {
            bytes += self.log[end as usize - 1].len as u64;
            if bytes > BYTES_AT_ONCE && end > first {
                break;
            }
            end += 1;
        }
        first..end
    }

    fn append(&mut self, from: usize, request: Request) -> Response {
        let Request::Append { term, round, prev, commit, ticket, known, entries } = request else {
            return Response::NotReady;
        };
        let more = !entries.is_empty();
        if term < self.term || (term == self.term && self.leads()) {
            return Response::Append {
                asked: term,
                term: self.term,
                round,
                fits: false,
                more,
                upto: 0,
                known: self.known,
            };
        }
        self.follow(term, Some(from));
        self.now_known(known);
        self.heard = Some(self.now);
        self.ticket = Some((ticket, self.now));
        self.be_patient();

        let (prev_term, prev) = prev;
        let known = self.known;
        let answer =
            |fits, upto| Response::Append { asked: term, term, round, fits, more, upto, known };
        if prev > self.last_index() {
            return answer(false, self.last_index());
        }
        if prev > self.commit && self.term_at(prev) != prev_term {
            // Go back over all entries of this term at once.
            let wrong = self.term_at(prev);
            let mut upto = prev - 1;
            while upto > self.commit && self.term_at(upto) == wrong {
                upto -= 1;
            }
            return answer(false, upto);
        }
        let mut index = prev;
        for entry in entries {
            index += 1;
            if index <= self.last_index() && self.term_at(index) == entry.term {
                continue;
            }
            if index <= self.commit {
                let why = "another node has something else where this one has a safe write";
                self.out.fatal = Some(why.into());
                return Response::NotReady;
            }
            self.put(index, entry);
        }
        self.verified = self.verified.max(index);
        self.leader_counts(commit);
        answer(true, index)
    }

    fn leader_counts(&mut self, commit: u64) {
        self.leader_commit = self.leader_commit.max(commit);
        self.now_counts(self.leader_commit.min(self.verified));
    }

    // ------------------------------------------------------------ what clients want

    pub fn write(&mut self, client: u64, data: Vec<Vec<u8>>) {
        if self.leads() {
            return self.propose(data, Asker::Client(client));
        }
        let (Some(to), Some((ticket, came))) = (self.leader, self.ticket) else {
            return self.done(client, Done::Retry);
        };
        let term = self.term;
        self.ask(client, to, came + TICKET_IS_OVER, |id| Request::Write { id, term, ticket, data });
    }

    pub fn swap(&mut self, client: u64, swaps: Vec<Swap>) {
        if let Role::Leader(leading) = &mut self.role {
            return leading.new_swaps.push((swaps, Asker::Client(client)));
        }
        let (Some(to), Some((ticket, came))) = (self.leader, self.ticket) else {
            return self.done(client, Done::Retry);
        };
        let term = self.term;
        self.ask(client, to, came + TICKET_IS_OVER, |id| Request::Swap { id, term, ticket, swaps });
    }

    pub fn read(&mut self, client: u64) {
        if let Role::Leader(leading) = &mut self.role {
            return leading.new_reads.push(Asker::Client(client));
        }
        let Some(to) = self.leader else {
            return self.done(client, Done::Retry);
        };
        let term = self.term;
        self.ask(client, to, 0, |id| Request::Read { id, term });
    }

    fn ask(&mut self, client: u64, to: usize, over: u64, request: impl FnOnce(u64) -> Request) {
        if !self.peers[to].up {
            return self.done(client, Done::Retry);
        }
        self.last_id += 1;
        let request = request(self.last_id);
        let write = !matches!(request, Request::Read { .. });
        let until = self.now + GIVE_UP;
        self.asks.insert(self.last_id, Ask { client, to, write, over, until });
        self.send(to, request);
    }

    /// Nobody waits longer than necessary for this one.
    fn no_answer_from(&mut self, node: usize) {
        for ask in self.asks.values_mut().filter(|ask| ask.to == node) {
            ask.until = ask.until.min(ask.over.max(self.now));
        }
    }

    fn propose(&mut self, data: Vec<Vec<u8>>, from: Asker) {
        let first = self.last_n() + 1;
        let time = self.leading_time();
        for mut data in data {
            stamp(&mut data, time);
            self.add(self.term, data);
        }
        let index = self.last_index();
        if let Role::Leader(leading) = &mut self.role {
            leading.writes.push_back(Write { index, first, from });
        }
    }

    /// Whether this node leads and has something for `decide`.
    pub fn has_questions(&self) -> bool {
        let Role::Leader(leading) = &self.role else { return false };
        let some = !leading.new_reads.is_empty() || !leading.new_swaps.is_empty();
        some && self.out.fatal.is_none()
    }

    fn leading_time(&self) -> Moment {
        match &self.role {
            Role::Leader(leading) => leading.time,
            _ => Moment(0),
        }
    }

    /// The records so far, if they have to be written before the rest of the output.
    pub fn take_records(&mut self) -> Vec<Record> {
        std::mem::take(&mut self.out.records)
    }

    /// Decides what the `get`s and `swap`s that have come in are about. The records so far have to be
    /// taken before.
    ///
    /// * `any_ends` says whether any key ends after the first moment and not after the second one,
    /// * `fits` whether a key has the old value, at the moment that it is given. This is after all
    ///   entries of the log, the ones that don't count yet too, and after the `swap`s for which it
    ///   has said yes here.
    pub fn decide<E>(
        &mut self,
        any_ends: impl Fn(Moment, Moment) -> bool,
        mut fits: impl FnMut(&Swap, Moment) -> Result<bool, E>,
    ) -> Result<(), E> {
        let Role::Leader(leading) = &mut self.role else { return Ok(()) };
        let time = leading.time;
        let reads = std::mem::take(&mut leading.new_reads);
        let swaps = std::mem::take(&mut leading.new_swaps);
        if any_ends(self.last_time(), time) {
            self.add(self.term, encode_time(time));
        }
        // A key can also have ended with an entry that doesn't count yet.
        let new_end = any_ends(self.time_at(self.commit), time).then(|| self.last_index());
        for (swaps, from) in swaps {
            let mut swapped = Vec::with_capacity(swaps.len());
            for swap in swaps {
                swapped.push(if fits(&swap, self.last_time())? {
                    self.add(self.term, swap.data);
                    Some(self.last_n())
                } else {
                    None
                });
            }
            // This is never before `start`, so it says how far the log counts.
            let index = self.last_index();
            if let Role::Leader(leading) = &mut self.role {
                // A write that counts needs nobody to confirm anything more.
                let round = if swapped.contains(&None) { leading.round + 1 } else { 0 };
                leading.hurry |= round > 0;
                leading.decided.push_back(Decided { index, round, swapped, from });
            }
        }
        if let Role::Leader(leading) = &mut self.role {
            // Only what this leader has written itself says how far the log counts.
            let index = self.commit.max(leading.start).max(new_end.unwrap_or(0));
            let round = leading.round + 1;
            leading.hurry |= !reads.is_empty();
            leading.reads.extend(reads.into_iter().map(|from| Read { index, round, from }));
        }
        Ok(())
    }

    fn answer_write(&mut self, from: Asker, first: Option<u64>) {
        match from {
            Asker::Client(client) => self.done(client, first.map_or(Done::Retry, Done::Wrote)),
            Asker::Node { conn, id } => self.out.responses.push((conn, Response::Write { id, first })),
        }
    }

    fn answer_swap(&mut self, from: Asker, swapped: Option<Swapped>) {
        match from {
            Asker::Client(client) => self.done(client, swapped.map_or(Done::Retry, Done::Swapped)),
            Asker::Node { conn, id } => self.out.responses.push((conn, Response::Swap { id, swapped })),
        }
    }

    fn answer_read(&mut self, from: Asker, index: Option<u64>) {
        match from {
            Asker::Client(client) => self.done(client, index.map_or(Done::Retry, |_| Done::Read)),
            Asker::Node { conn, id } => self.out.responses.push((conn, Response::Read { id, index })),
        }
    }

    // ------------------------------------------------------------ what happens

    pub fn link_up(&mut self, node: usize) {
        let next = self.last_index() + 1;
        let peer = &mut self.peers[node];
        // What was on its way is lost, and at the other end can be a node that starts from nothing.
        (peer.up, peer.next, peer.same, peer.sent, peer.not_ready) = (true, next, 0, false, false);
        if !self.born {
            self.send(node, Request::Hello);
        }
        self.ask_for_vote(node);
        if let Role::Leader(leading) = &mut self.role {
            leading.next_beat = self.now;
        }
    }

    pub fn link_down(&mut self, node: usize) {
        self.peers[node].up = false;
        self.no_answer_from(node);
    }

    /// `conn` says where the answer has to go.
    pub fn request(&mut self, from: usize, conn: u64, request: Request) {
        if request == Request::Hello {
            let (born, known, term, last) = (self.born, self.known, self.term, self.last());
            return self.out.responses.push((conn, Response::Hello { born, known, term, last }));
        }
        if !self.born {
            return self.out.responses.push((conn, Response::NotReady));
        }
        self.now_known(self.bit(from));
        let response = match request {
            Request::Hello => return,
            Request::Vote { term, trial, last, known } => {
                self.now_known(known);
                self.vote(from, term, trial, last)
            }
            Request::Append { .. } => self.append(from, request),
            Request::Write { id, term, ticket, data } => {
                if self.leads() && term == self.term && self.now <= ticket + TICKET {
                    return self.propose(data, Asker::Node { conn, id });
                }
                Response::Write { id, first: None }
            }
            Request::Read { id, term } => {
                if term == self.term {
                    if let Role::Leader(leading) = &mut self.role {
                        return leading.new_reads.push(Asker::Node { conn, id });
                    }
                }
                Response::Read { id, index: None }
            }
            Request::Swap { id, term, ticket, swaps } => {
                if term == self.term && self.now <= ticket + TICKET {
                    if let Role::Leader(leading) = &mut self.role {
                        return leading.new_swaps.push((swaps, Asker::Node { conn, id }));
                    }
                }
                Response::Swap { id, swapped: None }
            }
        };
        self.out.responses.push((conn, response));
    }

    /// Only from the connection that is up, and only what came after `link_up`.
    pub fn response(&mut self, from: usize, response: Response) {
        match response {
            Response::Hello { .. } => {
                self.peers[from].hello = Some(response);
                return self.look_around();
            }
            Response::NotReady => {
                (self.peers[from].not_ready, self.peers[from].sent) = (true, false);
                return;
            }
            _ => self.now_known(self.bit(from)),
        }
        match response {
            Response::Vote { asked, trial, term, granted } => {
                if term > self.term {
                    return self.follow(term, None);
                }
                let bit = self.bit(from);
                let mine = self.term;
                match &mut self.role {
                    Role::Candidate { trial: t, votes }
                        if granted && *t == trial && asked == mine + trial as u64 =>
                    {
                        *votes |= bit;
                        self.count_votes();
                    }
                    _ => {}
                }
            }
            Response::Append { asked, term, round, fits, more, upto, known } => {
                self.now_known(known);
                if term > self.term {
                    return self.follow(term, None);
                }
                if !self.leads() || asked != self.term || term != self.term {
                    return;
                }
                let last = self.last_index();
                let peer = &mut self.peers[from];
                peer.heard = self.now;
                peer.not_ready = false;
                peer.round = peer.round.max(round);
                if more {
                    peer.sent = false;
                }
                if fits {
                    peer.same = peer.same.max(upto.min(last));
                    peer.next = peer.next.max(peer.same + 1);
                    if more {
                        peer.next = peer.same + 1;
                    }
                } else if !peer.sent {
                    peer.next = peer.next.min(upto + 1).max(peer.same + 1);
                }
                self.count_copies();
            }
            Response::Write { id, first } => {
                if let Some(ask) = self.asks.remove(&id) {
                    self.done(ask.client, first.map_or(Done::Retry, Done::Wrote));
                }
            }
            Response::Swap { id, swapped } => {
                if let Some(ask) = self.asks.remove(&id) {
                    self.done(ask.client, swapped.map_or(Done::Retry, Done::Swapped));
                }
            }
            Response::Read { id, index } => {
                let Some(ask) = self.asks.remove(&id) else { return };
                match index {
                    Some(index) if index > self.commit => {
                        // The round that the leader made for this has already said how far the log
                        // counts, so usually there is nothing to wait for.
                        let until = self.now + CATCH_UP;
                        self.waits.push(Wait { client: ask.client, index, until });
                    }
                    Some(_) => self.done(ask.client, Done::Read),
                    None => self.done(ask.client, Done::Retry),
                }
            }
            Response::Hello { .. } | Response::NotReady => {}
        }
    }

    /// Has to be called before anything that happens, because tickets are looked at then. `now` never
    /// goes back and has nothing to do with the clocks of the others. `time` is what the clock of the
    /// computer says, and somebody may set it.
    pub fn clock(&mut self, now: u64, time: Moment) {
        let passed = now.saturating_sub(self.now);
        self.now += passed;
        self.time = time;
        if let Role::Leader(leading) = &mut self.role {
            // It goes on even if the clock is behind the group or was set back.
            leading.time = Moment(leading.time.0.saturating_add(passed * 1000)).max(time);
        }
    }

    /// Does what is due by the time that `clock` was told. What has already come from others has to
    /// be told before.
    pub fn tick(&mut self) {
        let now = self.now;
        if !self.born {
            self.look_around();
        }
        if !self.born && now >= self.next_hello {
            self.next_hello = now + HELLO_AGAIN;
            self.others().for_each(|to| self.send(to, Request::Hello));
        }
        if self.leads() {
            let there = self.others().filter(|&p| now < self.peers[p].heard + ALONE).count() + 1;
            if there < self.majority() {
                self.follow(self.term, None);
            }
        } else if self.born && now >= self.deadline {
            self.stand(true);
        }

        let over: Vec<u64> =
            self.asks.iter().filter(|(_, ask)| now >= ask.until).map(|(&id, _)| id).collect();
        for id in over {
            if let Some(ask) = self.asks.remove(&id) {
                debug_assert!(!ask.write || now >= ask.over);
                self.done(ask.client, Done::Retry);
            }
        }
        let (over, waits) = std::mem::take(&mut self.waits)
            .into_iter()
            .partition::<Vec<_>, _>(|wait| now >= wait.until);
        self.waits = waits;
        for wait in over {
            self.done(wait.client, Done::Retry);
        }

        if self.commit == self.saved_commit {
            self.save_by = None;
        } else if now >= *self.save_by.get_or_insert(now + SAVE_COMMIT) {
            self.saved_commit = self.commit;
            self.save(Record::Commit(self.commit));
            self.save_by = None;
        }
    }

    /// When `tick` has to be called again, if nothing happens before.
    pub fn wake_at(&self) -> u64 {
        let next = match &self.role {
            Role::Leader(leading) => leading.next_beat,
            _ if self.born => self.deadline,
            _ => self.now + BEAT,
        };
        let asks = self.asks.values().map(|ask| ask.until);
        let waits = self.waits.iter().map(|wait| wait.until);
        let save = (self.commit != self.saved_commit).then(|| self.save_by.unwrap_or(self.now));
        asks.chain(waits).chain(save).fold(next, u64::min)
    }

    /// What has to be done now.
    pub fn take(&mut self) -> Output {
        self.hold = false;
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod sim;
