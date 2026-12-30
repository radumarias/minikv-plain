//! A node of a group: connections, the disk and the clock around what `raft` decides.
//!
//! One thread does all the thinking and all the writing (`Core`). It takes everything that has come
//! in meanwhile together, so many writes share one sync. The others only move bytes:
//! * one for each client, which has at most one group of its lines under way,
//! * two for each other node, for the connection that this one opened. Requests go out on it, and
//!   the responses come back on the same one. If it breaks, both ends know that nothing is under way
//!   any more,
//! * two for each connection that another node has opened.
//!
//! Clients and nodes come in at the same address. A node starts with `HELLO`, and no line of a
//! client starts with a zero byte.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::iter::Peekable;
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::mem::take;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::journal::{Journal, Place, Reader};
use crate::line::{check_sizes, parse, parse_swap, Line, MAX_LINE, MAX_SWAP};
use crate::log::{Moment, Trouble};
use crate::raft::{Done, Message, Raft, Request, Response, Swap, Swapped};
use crate::store::Change;
use crate::wire::{self, Data};

pub const MAX_NODES: usize = 7;

const HELLO: &[u8; 16] = b"\0minikv node 1\n\0";
/// The other end of a connection between nodes says something at least this often.
const PING: Duration = Duration::from_secs(1);
/// And if nothing came for this long, it is gone.
const SILENCE: Duration = Duration::from_secs(5);
const CONNECT: Duration = Duration::from_secs(1);
const CONNECT_AGAIN: Duration = Duration::from_millis(200);

/// With more clients, the one that has been quiet for the longest time has to go.
const MAX_CLIENTS: usize = 500;
const READ_SIZE: usize = 1 << 18;
/// The most lines of a client that are carried out together.
const LINES_AT_ONCE: usize = 4000;
/// How much the core takes in before it carries it out.
const EVENTS_AT_ONCE: usize = 2000;
const BYTES_AT_ONCE: usize = 8 << 20;
const STACK: usize = 1 << 20;

enum Event {
    /// The connection to another node is there. What is sent to it goes in here.
    LinkUp { node: usize, session: u64, to: Sender<Vec<u8>> },
    LinkDown { node: usize, session: u64 },
    Response { node: usize, session: u64, response: Response },
    /// Another node has opened a connection.
    ConnUp { conn: u64, to: Sender<Vec<u8>> },
    ConnDown { conn: u64 },
    Request { node: usize, conn: u64, request: Request },
    Write { data: Vec<Vec<u8>>, answer: Sender<Answer> },
    Swap { swaps: Vec<Swap>, answer: Sender<Answer> },
    Read { keys: Vec<Vec<u8>>, answer: Sender<Answer> },
    /// Something is wrong with the file.
    Broken(Trouble),
}

impl Event {
    fn bytes(&self) -> usize {
        match self {
            Event::Write { data, .. } | Event::Request { request: Request::Write { data, .. }, .. } => {
                data.iter().map(Vec::len).sum()
            }
            Event::Swap { swaps, .. } | Event::Request { request: Request::Swap { swaps, .. }, .. } => {
                swaps.iter().map(|swap| swap.old.len() + swap.data.len()).sum()
            }
            Event::Request { request: Request::Append { entries, .. }, .. } => {
                entries.iter().map(|entry| entry.data.len()).sum()
            }
            _ => 0,
        }
    }
}

enum Answer {
    /// The number of the first write. The others follow.
    Wrote(u64),
    Swapped(Swapped),
    Found(Vec<Option<Place>>),
    Retry,
}

/// Runs the node until something goes wrong.
pub fn run(dir: &Path, me: usize, addresses: Vec<String>) -> Result<(), Trouble> {
    let listen_here = || {
        TcpListener::bind(&addresses[me])
            .map_err(|e| Trouble(format!("cannot listen on {}: {e}", addresses[me])))
    };
    // If this can't work, nothing gets made. But as long as a large file is read, clients are better
    // turned away than kept waiting.
    drop(listen_here()?);
    let n = addresses.len();
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let random = (time.as_nanos() as u64 ^ (std::process::id() as u64) << 32) + me as u64;
    let mut raft = Raft::new(me, n, random);
    let journal = Journal::open(dir, (me as u8, n as u8), |record| raft.remember(record))?;

    let listener = listen_here()?;
    let (events, incoming) = channel();
    let start = |e: io::Error| Trouble(format!("cannot start a thread: {e}"));
    let door = Arc::new(Door {
        me,
        n,
        events: events.clone(),
        reader: journal.reader(),
        clients: Mutex::default(),
    });
    spawn(move || listen(&listener, &door)).map_err(start)?;
    for (node, address) in addresses.iter().enumerate().filter(|&(node, _)| node != me) {
        let link = Link { me, n, node, address: address.clone(), events: events.clone() };
        spawn(move || link.keep_up()).map_err(start)?;
    }
    tell(&format!("node {me} of {n} listens on {}", addresses[me]));

    let core = Core {
        raft,
        journal,
        started: Instant::now(),
        links: (0..n).map(|_| None).collect(),
        conns: HashMap::new(),
        clients: HashMap::new(),
        last_client: 0,
    };
    core.run(&incoming)
}

/// Messages are rare, so that nobody has to read them.
fn tell(message: &str) {
    let _ = writeln!(io::stderr(), "minikv: {message}");
}

fn spawn(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().stack_size(STACK).spawn(work).map(drop)
}

// ---------------------------------------------------------------- the core

struct Client {
    answer: Sender<Answer>,
    /// What it wants to read.
    keys: Vec<Vec<u8>>,
}

struct Core {
    raft: Raft,
    journal: Journal,
    started: Instant,
    links: Vec<Option<(u64, Sender<Vec<u8>>)>>,
    conns: HashMap<u64, Sender<Vec<u8>>>,
    clients: HashMap<u64, Client>,
    last_client: u64,
}

impl Core {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn run(mut self, incoming: &Receiver<Event>) -> Result<(), Trouble> {
        self.raft.start(self.now(), Moment::now());
        self.work()?;
        let mut looked = self.now();
        let mut told = false;
        loop {
            let wait = self.raft.wake_at().saturating_sub(self.now());
            let mut next = match incoming.recv_timeout(Duration::from_millis(wait)) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Trouble("nobody listens any more".into()))
                }
            };
            let (mut count, mut bytes) = (0, 0);
            while let Some(event) = next {
                count += 1;
                bytes += event.bytes();
                self.raft.clock(self.now(), Moment::now());
                self.take_in(event)?;
                let more = count < EVENTS_AT_ONCE && bytes < BYTES_AT_ONCE;
                next = if more { incoming.try_recv().ok() } else { None };
            }
            self.raft.clock(self.now(), Moment::now());
            self.raft.tick();
            self.work()?;

            if self.now() >= looked + 1000 {
                looked = self.now();
                self.journal.look_after()?;
            }
            if self.raft.waits_for_all() && !told {
                told = true;
                tell(&format!(
                    "{} is empty, but this node has been part of the group before. It takes part \
                     again when all other nodes are there",
                    self.journal.dir().display()
                ));
            }
        }
    }

    fn take_in(&mut self, event: Event) -> Result<(), Trouble> {
        match event {
            Event::LinkUp { node, session, to } => {
                self.links[node] = Some((session, to));
                self.raft.link_up(node);
            }
            Event::LinkDown { node, session } if self.is_up(node, session) => {
                self.links[node] = None;
                self.raft.link_down(node);
            }
            Event::Response { node, session, response } if self.is_up(node, session) => {
                self.raft.response(node, response);
            }
            Event::LinkDown { .. } | Event::Response { .. } => {}
            Event::ConnUp { conn, to } => drop(self.conns.insert(conn, to)),
            Event::ConnDown { conn } => drop(self.conns.remove(&conn)),
            Event::Request { node, conn, request } => self.raft.request(node, conn, request),
            Event::Write { data, answer } => {
                let client = self.new_client(answer, Vec::new());
                self.raft.write(client, data);
            }
            Event::Swap { swaps, answer } => {
                let client = self.new_client(answer, Vec::new());
                self.raft.swap(client, swaps);
            }
            Event::Read { keys, answer } => {
                let client = self.new_client(answer, keys);
                self.raft.read(client);
            }
            Event::Broken(trouble) => return Err(trouble),
        }
        Ok(())
    }

    fn is_up(&self, node: usize, session: u64) -> bool {
        self.links[node].as_ref().is_some_and(|link| link.0 == session)
    }

    fn new_client(&mut self, answer: Sender<Answer>, keys: Vec<Vec<u8>>) -> u64 {
        self.last_client += 1;
        self.clients.insert(self.last_client, Client { answer, keys });
        self.last_client
    }

    /// Carries out what `raft` wants, until it wants nothing more.
    fn work(&mut self) -> Result<(), Trouble> {
        loop {
            let written = self.decide()?;
            self.raft.pump();
            let out = self.raft.take();
            if out.is_empty() {
                return Ok(());
            }
            if let Some(why) = out.fatal {
                return Err(Trouble(format!("{}: {why}", self.journal.dir().display())));
            }
            if !out.records.is_empty() {
                self.journal.write(&out.records)?;
            }
            for message in out.early {
                self.send(message)?;
            }
            if written || !out.records.is_empty() {
                self.journal.sync()?;
                self.raft.synced();
            }
            self.journal.count(self.raft.commit());
            for message in out.sends {
                self.send(message)?;
            }
            for (conn, response) in out.responses {
                if let Some(to) = self.conns.get(&conn) {
                    let _ = to.send(wire::encode_response(&response));
                }
            }
            for (client, done) in out.done {
                let Some(client) = self.clients.remove(&client) else { continue };
                let _ = client.answer.send(match done {
                    Done::Wrote(first) => Answer::Wrote(first),
                    Done::Swapped(swapped) => Answer::Swapped(swapped),
                    Done::Read => {
                        Answer::Found(client.keys.iter().map(|key| self.journal.contents().find(key)).collect())
                    }
                    Done::Retry => Answer::Retry,
                });
            }
        }
    }

    /// Returns whether it has written something, which has to be synced with the rest.
    fn decide(&mut self) -> Result<bool, Trouble> {
        if !self.raft.has_questions() {
            return Ok(false);
        }
        // What came in just before has to be in the journal, so that it knows what there is now.
        let records = self.raft.take_records();
        if !records.is_empty() {
            self.journal.write(&records)?;
        }
        let (contents, reader) = (self.journal.contents(), self.journal.reader());
        // Only `swap`s need this, and it takes a moment if many writes are under way.
        let mut newest = None;
        // What the ones that win here leave behind.
        let mut swapped: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
        let any_ends = |after, upto| contents.any_ends(after, upto);
        self.raft.decide(any_ends, |Swap { old, data }, now| {
            let Some((Data::Put { key, value: new, .. }, _)) = wire::decode_data(data) else {
                return Ok(false);
            };
            let fits = match swapped.get(key) {
                Some(value) => value == old,
                None => match newest.get_or_insert_with(|| contents.newest()).find(key, old, now) {
                    Some(place) => reader.value(place)? == *old,
                    None => false,
                },
            };
            if fits {
                swapped.insert(key.to_vec(), new.to_vec());
            }
            Ok::<_, Trouble>(fits)
        })?;
        Ok(!records.is_empty())
    }

    fn send(&self, Message { to, mut request, fetch }: Message) -> Result<(), Trouble> {
        let Some((_, link)) = &self.links[to] else { return Ok(()) };
        if let Request::Append { entries, .. } = &mut request {
            *entries = fetch.map(|index| self.journal.entry(index)).collect::<Result<_, _>>()?;
        }
        let _ = link.send(wire::encode_request(&request));
        Ok(())
    }
}

// ---------------------------------------------------------------- to another node

/// Sends what comes in, and an empty frame if nothing does. Ends when nobody can send any more.
fn send_all(stream: &TcpStream, frames: &Receiver<Vec<u8>>, ping: bool) {
    let mut out = stream;
    loop {
        let frame = match frames.recv_timeout(PING) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) if ping => wire::frame(|_| {}),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if out.write_all(&frame).is_err() {
            break;
        }
    }
    // Whoever reads from it finds out this way.
    let _ = stream.shutdown(Shutdown::Both);
}

fn between_nodes(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(SILENCE))?;
    stream.set_write_timeout(Some(SILENCE))
}

/// The connection that this node opens to another one.
struct Link {
    me: usize,
    n: usize,
    node: usize,
    address: String,
    events: Sender<Event>,
}

impl Link {
    fn keep_up(self) {
        let mut told = false;
        for session in 1..=u64::MAX {
            match self.connect() {
                Ok(Some(stream)) => {
                    told = false;
                    if self.serve(stream, session).is_err() {
                        return;
                    }
                }
                Ok(None) if !told => {
                    told = true;
                    tell(&format!(
                        "at {} is no node {} of {}. Is the list the same on all of them?",
                        self.address, self.node, self.n
                    ));
                }
                _ => {}
            }
            thread::sleep(CONNECT_AGAIN);
        }
    }

    /// None: somebody else is there.
    fn connect(&self) -> io::Result<Option<TcpStream>> {
        let mut last = io::ErrorKind::NotFound.into();
        for address in self.address.to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(mut stream) => {
                    between_nodes(&stream)?;
                    stream.write_all(HELLO)?;
                    stream.write_all(&[self.me as u8, self.node as u8, self.n as u8])?;
                    let mut answer = [0];
                    stream.read_exact(&mut answer)?;
                    return Ok((answer == [1]).then_some(stream));
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Fails if the node ends.
    fn serve(&self, stream: TcpStream, session: u64) -> Result<(), ()> {
        let (node, stream) = (self.node, Arc::new(stream));
        let (to, frames) = channel();
        let writer = stream.clone();
        if spawn(move || send_all(&writer, &frames, true)).is_err() {
            return Ok(());
        }
        let event = |event| self.events.send(event).map_err(|_| ());
        event(Event::LinkUp { node, session, to })?;
        let mut input = io::BufReader::with_capacity(1 << 16, &*stream);
        while let Ok(frame) = wire::read_frame(&mut input) {
            if frame.is_empty() {
                continue;
            }
            let Some(response) = wire::decode_response(&frame) else { break };
            event(Event::Response { node, session, response })?;
        }
        let _ = stream.shutdown(Shutdown::Both);
        event(Event::LinkDown { node, session })
    }
}

// ---------------------------------------------------------------- who comes in

/// What every connection that comes in needs.
struct Door {
    me: usize,
    n: usize,
    events: Sender<Event>,
    reader: Reader,
    /// When each client was last active.
    clients: Mutex<HashMap<u64, (Arc<TcpStream>, Instant)>>,
}

fn listen(listener: &TcpListener, door: &Arc<Door>) {
    for conn in 1..=u64::MAX {
        let result = listener.accept().and_then(|(stream, _)| {
            let (stream, door) = (Arc::new(stream), door.clone());
            door.enter(conn, &stream);
            spawn(move || {
                let _ = door.serve(conn, &stream);
                door.leave(conn);
                let _ = stream.shutdown(Shutdown::Both);
            })
        });
        if result.is_err() {
            // Too many files or threads, perhaps. That gets better when somebody leaves.
            door.leave(conn);
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Door {
    fn enter(&self, conn: u64, stream: &Arc<TcpStream>) {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        if clients.len() >= MAX_CLIENTS {
            let quiet = clients.iter().min_by_key(|(_, (_, active))| *active).map(|(&id, _)| id);
            if let Some((stream, _)) = quiet.and_then(|id| clients.remove(&id)) {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
        clients.insert(conn, (stream.clone(), Instant::now()));
    }

    fn active(&self, conn: u64) {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, active)) = clients.get_mut(&conn) {
            *active = Instant::now();
        }
    }

    fn leave(&self, conn: u64) {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner).remove(&conn);
    }

    fn serve(&self, conn: u64, stream: &Arc<TcpStream>) -> io::Result<()> {
        // One byte after the other, because a client may wait for an answer after any of them.
        let mut text = Vec::new();
        while HELLO.starts_with(&text) {
            if text.len() == HELLO.len() {
                self.leave(conn);
                return self.serve_node(conn, stream);
            }
            let mut next = [0];
            (&**stream).read_exact(&mut next)?;
            text.extend(next);
        }
        stream.set_nodelay(true)?;
        let (answer, answers) = channel();
        Session { door: self, conn, stream, text, answer, answers }.run()
    }

    fn serve_node(&self, conn: u64, stream: &Arc<TcpStream>) -> io::Result<()> {
        between_nodes(stream)?;
        let mut input = io::BufReader::with_capacity(1 << 16, &**stream);
        let mut who = [0; 3];
        input.read_exact(&mut who)?;
        let [from, to, n] = who.map(usize::from);
        let good = n == self.n && to == self.me && from < n && from != to;
        (&**stream).write_all(&[good as u8])?;
        if !good {
            return Ok(());
        }
        let (to, frames) = channel();
        let writer = stream.clone();
        spawn(move || send_all(&writer, &frames, false))?;
        let gone = |_| io::Error::from(io::ErrorKind::BrokenPipe);
        self.events.send(Event::ConnUp { conn, to: to.clone() }).map_err(gone)?;
        while let Ok(frame) = wire::read_frame(&mut input) {
            if frame.is_empty() {
                let _ = to.send(wire::frame(|_| {}));
                continue;
            }
            let Some(request) = wire::decode_request(&frame) else { break };
            self.events.send(Event::Request { node: from, conn, request }).map_err(gone)?;
        }
        self.events.send(Event::ConnDown { conn }).map_err(gone)
    }
}

// ---------------------------------------------------------------- a client

/// What a line of a client wants.
enum Want {
    Write(Vec<u8>),
    Swap(Swap),
    Read(Vec<u8>),
    /// It is wrong, and this is why.
    Nothing(String),
}

const TOO_LONG: &str = "the line is too long";

fn want(line: &[u8]) -> Want {
    if let Some(key) = line.strip_prefix(b"get ").filter(|key| !key.contains(&b' ')) {
        return match check_sizes(key, b"") {
            Ok(()) => Want::Read(key.to_vec()),
            Err(why) => Want::Nothing(why),
        };
    }
    if let Some(swap) = parse_swap(line) {
        return match swap {
            Ok([key, old, new]) => {
                let data = wire::encode_change(&Change { key, value: Some(new), seconds: None });
                Want::Swap(Swap { old: old.to_vec(), data })
            }
            Err(why) => Want::Nothing(why),
        };
    }
    if line.len() > MAX_LINE {
        return Want::Nothing(TOO_LONG.into());
    }
    match parse(line) {
        Ok(Line::Change(change)) => Want::Write(wire::encode_change(&change)),
        // What it says of `load` would only confuse here.
        Err(why) if !why.contains("compact") => Want::Nothing(why),
        _ => Want::Nothing("this is not `put K V`, `put K V ttl SECONDS`, `swap K OLD NEW`, `del K` or `get K`".into()),
    }
}

/// The first one, and those of the same kind right behind it.
fn gather<T>(
    wants: &mut Peekable<impl Iterator<Item = Want>>,
    first: T,
    same: impl Fn(&mut Want) -> Option<T>,
) -> Vec<T> {
    let mut all = vec![first];
    while all.len() < LINES_AT_ONCE {
        let Some(next) = wants.peek_mut().and_then(&same) else { break };
        wants.next();
        all.push(next);
    }
    all
}

struct Session<'a> {
    door: &'a Door,
    conn: u64,
    stream: &'a TcpStream,
    /// What came and isn't carried out yet.
    text: Vec<u8>,
    answer: Sender<Answer>,
    answers: Receiver<Answer>,
}

impl Session<'_> {
    /// Carries out lines that have come together together, as far as they are of the same kind.
    /// Only then it reads on, so a client can't fill the memory.
    fn run(mut self) -> io::Result<()> {
        // The rest of a line that is too long is thrown away as it comes.
        let mut too_long = false;
        let mut searched = 0;
        loop {
            let mut start = 0;
            let mut wants = Vec::new();
            while let Some(i) = self.text[searched..].iter().position(|&b| b == b'\n') {
                wants.push(match too_long {
                    true => Want::Nothing(TOO_LONG.into()),
                    false => want(&self.text[start..searched + i]),
                });
                too_long = false;
                start = searched + i + 1;
                searched = start;
            }
            self.text.drain(..start);
            if too_long || self.text.len() > MAX_SWAP {
                too_long = true;
                self.text.clear();
            }
            self.carry_out(wants)?;

            searched = self.text.len();
            self.text.resize(searched + READ_SIZE, 0);
            let n = loop {
                match self.stream.read(&mut self.text[searched..]) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    result => break result?,
                }
            };
            self.text.truncate(searched + n);
            if n == 0 {
                // What has no line break may be only the start of a line, so it doesn't count.
                return Ok(());
            }
            self.door.active(self.conn);
        }
    }

    fn carry_out(&mut self, wants: Vec<Want>) -> io::Result<()> {
        let mut wants = wants.into_iter().peekable();
        while let Some(want) = wants.next() {
            match want {
                Want::Nothing(why) => self.say(format!("error: {why}\n").as_bytes())?,
                Want::Write(data) => {
                    self.write(gather(&mut wants, data, |want| match want {
                        Want::Write(data) => Some(take(data)),
                        _ => None,
                    }))?;
                }
                Want::Read(key) => {
                    self.read(gather(&mut wants, key, |want| match want {
                        Want::Read(key) => Some(take(key)),
                        _ => None,
                    }))?;
                }
                Want::Swap(swap) => {
                    self.swap(gather(&mut wants, swap, |want| match want {
                        Want::Swap(Swap { old, data }) => {
                            Some(Swap { old: take(old), data: take(data) })
                        }
                        _ => None,
                    }))?;
                }
            }
        }
        Ok(())
    }

    fn say(&self, bytes: &[u8]) -> io::Result<()> {
        let mut out = self.stream;
        out.write_all(bytes)?;
        self.door.active(self.conn);
        Ok(())
    }

    fn ask(&self, event: Event) -> io::Result<Answer> {
        let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
        self.door.events.send(event).map_err(|_| gone())?;
        self.answers.recv().map_err(|_| gone())
    }

    fn write(&self, data: Vec<Vec<u8>>) -> io::Result<()> {
        let count = data.len() as u64;
        let answer = self.ask(Event::Write { data, answer: self.answer.clone() })?;
        let lines: String = match answer {
            Answer::Wrote(first) => (first..first + count).map(|n| format!("ok {n}\n")).collect(),
            _ => "retry\n".repeat(count as usize),
        };
        self.say(lines.as_bytes())
    }

    fn swap(&self, swaps: Vec<Swap>) -> io::Result<()> {
        let count = swaps.len();
        let answer = self.ask(Event::Swap { swaps, answer: self.answer.clone() })?;
        let Answer::Swapped(swapped) = answer else {
            return self.say("retry\n".repeat(count).as_bytes());
        };
        let lines = swapped.iter().map(|n| n.map_or("no\n".into(), |n| format!("ok {n}\n")));
        self.say(lines.collect::<String>().as_bytes())
    }

    fn read(&self, keys: Vec<Vec<u8>>) -> io::Result<()> {
        let count = keys.len();
        let answer = self.ask(Event::Read { keys, answer: self.answer.clone() })?;
        let Answer::Found(places) = answer else {
            return self.say("retry\n".repeat(count).as_bytes());
        };
        let mut out = Vec::new();
        for place in places {
            match place {
                None => out.extend(b"none\n"),
                Some(place) => match self.door.reader.value(place) {
                    Ok(value) => {
                        out.extend(b"value ");
                        out.extend(value);
                        out.push(b'\n');
                    }
                    Err(trouble) => {
                        let _ = self.door.events.send(Event::Broken(trouble));
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                },
            }
            if out.len() > 1 << 16 {
                self.say(&out)?;
                out.clear();
            }
        }
        self.say(&out)
    }
}
