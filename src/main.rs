//! `minikv <dir> <command>`: reads the command and says what came of it. The store is in `store`,
//! and a node of a group in `node`.

mod backup;
mod crc;
mod journal;
mod line;
mod log;
mod node;
mod raft;
mod repair;
mod store;
mod wire;

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

use line::{check_sizes, check_swap, parse, parse_seconds, Line, MAX_LINE};
use log::Trouble;
use store::{Change, Part, Writer};

const USAGE: &str = "usage: minikv <dir> put K V [ttl SECONDS]
       minikv <dir> swap K OLD NEW   puts NEW in place of OLD, if K still has that value
       minikv <dir> del K
       minikv <dir> get K
       minikv <dir> scan [after KEY] [limit N]   all keys, or those after KEY, or the first N
       minikv <dir> count [PREFIX]   how many keys there are, or how many start with PREFIX
       minikv <dir> compact
       minikv <dir> backup FOLDER   makes FOLDER, a store with what is in this one now
       minikv <dir> repair      makes a damaged store work again, and keeps the damaged file
       minikv <dir> load        reads lines from stdin: put K V [ttl SECONDS], del K or compact
       minikv <dir> batch       reads such lines, without compact, and does all or nothing
       minikv <dir> node ID ADDR,ADDR,...   runs node ID of a group, counted from 0";

const READ_SIZE: usize = 1 << 18;
/// The most bytes that `batch` takes. They are all kept in memory.
const MAX_BATCH: usize = 100_000_000;

enum Failure {
    /// Exit code 2.
    Typed(String),
    /// Exit code 3.
    Store(String),
    /// Exit code 3 too, but whoever read the output has stopped, and needs no message.
    OutputClosed,
}

impl From<Trouble> for Failure {
    fn from(trouble: Trouble) -> Failure {
        Failure::Store(trouble.0)
    }
}

fn output_failed(e: io::Error) -> Failure {
    match e.kind() {
        ErrorKind::BrokenPipe => Failure::OutputClosed,
        _ => Failure::Store(format!("cannot write the output: {e}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(Failure::Typed(message)) => {
            tell(&message);
            ExitCode::from(2)
        }
        Err(Failure::Store(message)) => {
            tell(&message);
            ExitCode::from(3)
        }
        Err(Failure::OutputClosed) => ExitCode::from(3),
    }
}

/// If stderr is closed, there is no one to tell. The exit code still says it.
fn tell(message: &str) {
    let _ = writeln!(io::stderr(), "minikv: {message}");
}

fn run(args: &[OsString]) -> Result<ExitCode, Failure> {
    let wrong = || Failure::Typed(format!("this is not a command\n{USAGE}"));
    let (dir, command) = args.split_first().ok_or_else(wrong)?;
    if dir.is_empty() {
        return Err(wrong());
    }
    let dir = Path::new(dir);
    let command: Vec<&[u8]> = command.iter().map(|arg| arg.as_bytes()).collect();
    match command[..] {
        [b"put", key, value] => {
            check_sizes(key, value).map_err(Failure::Typed)?;
            write(dir, &[Change { key, value: Some(value), seconds: None }])?;
        }
        [b"put", key, value, b"ttl", seconds] => {
            check_sizes(key, value).map_err(Failure::Typed)?;
            let seconds = Some(parse_seconds(seconds).map_err(Failure::Typed)?);
            write(dir, &[Change { key, value: Some(value), seconds }])?;
        }
        [b"swap", key, old, new] => {
            check_swap(key, old, new).map_err(Failure::Typed)?;
            let Some(seq) = store::swap(dir, key, old, new)? else {
                print(b"no\n")?;
                return Ok(ExitCode::from(1));
            };
            print(format!("ok {seq}\n").as_bytes())?;
        }
        [b"del", key] => {
            check_sizes(key, b"").map_err(Failure::Typed)?;
            write(dir, &[Change { key, value: None, seconds: None }])?;
        }
        [b"get", key] => {
            check_sizes(key, b"").map_err(Failure::Typed)?;
            let found = match journal::is_node(dir)? {
                true => journal::read_stopped(dir)?.get(key)?,
                false => store::get(dir, key)?,
            };
            let Some(mut value) = found else {
                return Ok(ExitCode::from(1));
            };
            value.push(b'\n');
            print(&value)?;
        }
        [b"scan"] => scan(dir, None, None)?,
        [b"scan", b"limit", limit] => scan(dir, None, Some(limit))?,
        [b"scan", b"after", key] => scan(dir, Some(key), None)?,
        [b"scan", b"after", key, b"limit", limit] => scan(dir, Some(key), Some(limit))?,
        [b"count"] => count(dir, b"")?,
        [b"count", prefix] => count(dir, prefix)?,
        [b"compact"] => {
            let seq = Writer::new(dir)?.compact()?;
            print(format!("ok {seq}\n").as_bytes())?;
        }
        [b"backup", folder] if !folder.is_empty() => {
            let seq = backup::backup(dir, Path::new(OsStr::from_bytes(folder)))?;
            print(format!("ok {seq}\n").as_bytes())?;
        }
        [b"repair"] => {
            let (seq, damaged) = repair::repair(dir)?;
            if let Some(path) = damaged {
                tell(&format!("every write up to {seq} is kept. The damaged file is now {}", path.display()));
            }
            print(format!("ok {seq}\n").as_bytes())?;
        }
        [b"load"] => load(dir)?,
        [b"batch"] => batch(dir)?,
        [b"node", id, addresses] => {
            let (id, addresses) = parse_group(id, addresses).map_err(Failure::Typed)?;
            node::run(dir, id, addresses)?;
        }
        _ => return Err(wrong()),
    }
    Ok(ExitCode::SUCCESS)
}

fn parse_group(id: &[u8], addresses: &[u8]) -> Result<(usize, Vec<String>), String> {
    let addresses: Vec<String> = std::str::from_utf8(addresses)
        .map_err(|_| "the addresses are not text")?
        .split(',')
        .map(String::from)
        .collect();
    for (i, address) in addresses.iter().enumerate() {
        let good = address.rsplit_once(':').is_some_and(|(host, port)| {
            !host.is_empty() && port.parse::<u16>().is_ok_and(|port| port > 0)
        });
        if !good {
            return Err(format!("`{address}` is not an address like host:port"));
        }
        if addresses[..i].contains(address) {
            return Err(format!("`{address}` is in the list twice"));
        }
    }
    if addresses.len() > node::MAX_NODES {
        return Err(format!("a group has at most {} nodes", node::MAX_NODES));
    }
    let id = std::str::from_utf8(id)
        .ok()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|id| id.parse().ok())
        .filter(|&id| id < addresses.len())
        .ok_or_else(|| format!("the ID is not a number from 0 to {}", addresses.len() - 1))?;
    Ok((id, addresses))
}

fn print(bytes: &[u8]) -> Result<(), Failure> {
    let mut out = io::stdout().lock();
    out.write_all(bytes).and_then(|()| out.flush()).map_err(output_failed)
}

fn scan(dir: &Path, after: Option<&[u8]>, limit: Option<&[u8]>) -> Result<(), Failure> {
    let limit = limit.map(parse_limit).transpose().map_err(Failure::Typed)?;
    let part = Part { after, limit: limit.unwrap_or(usize::MAX) };
    let mut out = BufWriter::with_capacity(1 << 16, io::stdout().lock());
    let print = |key: &[u8], value: &[u8]| {
        [key, b"\t", value, b"\n"].iter().try_for_each(|part| out.write_all(part)).map_err(output_failed)
    };
    match journal::is_node(dir)? {
        true => journal::read_stopped(dir)?.each(part, print)?,
        false => store::scan(dir)?.each(part, print)?,
    }
    out.flush().map_err(output_failed)
}

/// More than there can be is fine too.
fn parse_limit(limit: &[u8]) -> Result<usize, String> {
    if limit.is_empty() || !limit.iter().all(u8::is_ascii_digit) || limit.iter().all(|&b| b == b'0') {
        return Err("the limit is not a whole number from 1 on".into());
    }
    let digits = std::str::from_utf8(limit).unwrap_or_default();
    Ok(digits.parse().unwrap_or(usize::MAX))
}

fn count(dir: &Path, prefix: &[u8]) -> Result<(), Failure> {
    let count = match journal::is_node(dir)? {
        true => journal::read_stopped(dir)?.count(prefix),
        false => store::count(dir, prefix)?,
    };
    print(format!("{count}\n").as_bytes())
}

fn write(dir: &Path, changes: &[Change]) -> Result<(), Failure> {
    let mut writer = Writer::new(dir)?;
    let seq = writer.change(changes)?;
    writer.commit()?;
    print(format!("ok {seq}\n").as_bytes())
}

/// Takes all lines before it does anything, so a wrong one, or an input that fails, changes nothing.
fn batch(dir: &Path) -> Result<(), Failure> {
    let mut text = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_BATCH as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|e| Failure::Store(format!("cannot read the input: {e}. Nothing was changed")))?;
    if text.len() > MAX_BATCH {
        let why = format!("the batch has more than {MAX_BATCH} bytes. Nothing was changed");
        return Err(Failure::Typed(why));
    }
    let lines = text.strip_suffix(b"\n").unwrap_or(&text);
    let mut changes = Vec::new();
    if !text.is_empty() {
        for (i, line) in lines.split(|&b| b == b'\n').enumerate() {
            let why = match parse(line) {
                Ok(Line::Change(change)) => {
                    changes.push(change);
                    continue;
                }
                Ok(Line::Compact) => "`compact` can't be part of a batch".into(),
                Err(why) => why,
            };
            return Err(Failure::Typed(format!("line {}: {why}. Nothing was changed", i + 1)));
        }
    }
    write(dir, &changes)
}

/// Lines that are there already go to the disk together. Before it reads on, and so maybe waits,
/// everything before is on the disk and reported, and others can use the store.
fn load(dir: &Path) -> Result<(), Failure> {
    let mut loader = Loader { writer: Writer::new(dir)?, oks: Vec::new(), lines: 0 };
    let mut input = io::stdin().lock();
    let mut text: Vec<u8> = Vec::new();
    loop {
        // What is left in `text` is the start of a line.
        let searched = text.len();
        text.resize(searched + READ_SIZE, 0);
        let n = loop {
            match input.read(&mut text[searched..]) {
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                result => break result,
            }
        };
        let n = n.map_err(|e| Failure::Store(format!("cannot read the input: {e}")))?;
        text.truncate(searched + n);
        if n == 0 {
            if !text.is_empty() {
                loader.line(&text)?;
            }
            return loader.finish();
        }

        let mut start = 0;
        let mut from = searched;
        while let Some(i) = text[from..].iter().position(|&b| b == b'\n') {
            loader.line(&text[start..from + i])?;
            start = from + i + 1;
            from = start;
        }
        text.drain(..start);
        if text.len() > MAX_LINE {
            loader.lines += 1;
            return loader.stop("it is too long");
        }
        loader.finish()?;
    }
}

struct Loader {
    writer: Writer,
    /// What to say once the changes are on the disk.
    oks: Vec<u8>,
    lines: u64,
}

impl Loader {
    fn line(&mut self, line: &[u8]) -> Result<(), Failure> {
        self.lines += 1;
        let seq = match parse(line) {
            Ok(Line::Change(change)) => self.writer.change(&[change])?,
            Ok(Line::Compact) => {
                self.finish()?;
                self.writer.compact()?
            }
            Err(why) => return self.stop(&why),
        };
        writeln!(self.oks, "ok {seq}").map_err(output_failed)
    }

    fn finish(&mut self) -> Result<(), Failure> {
        self.writer.commit()?;
        if !self.oks.is_empty() {
            print(&self.oks)?;
            self.oks.clear();
        }
        Ok(())
    }

    /// The lines before the wrong one count.
    fn stop(&mut self, why: &str) -> Result<(), Failure> {
        self.finish()?;
        Err(Failure::Typed(format!("line {}: {why}. Stopped there", self.lines)))
    }
}
