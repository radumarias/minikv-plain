//! `minikv <dir> <command>`: reads the command and says what came of it. The store is in `store`.

mod crc;
mod store;

use std::env;
use std::ffi::OsString;
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

use store::{Trouble, Writer, MAX_KEY, MAX_VALUE};

const USAGE: &str = "usage: minikv <dir> put K V [ttl SECONDS]
       minikv <dir> del K
       minikv <dir> get K
       minikv <dir> scan
       minikv <dir> compact
       minikv <dir> load        reads lines from stdin: put K V [ttl SECONDS], del K or compact";

/// The longest line that `load` can carry out.
const MAX_LINE: usize = "put ".len() + MAX_KEY + 1 + MAX_VALUE + " ttl ".len() + 10;
const MAX_SECONDS: u64 = 1_000_000_000;
const READ_SIZE: usize = 1 << 18;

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
    // If stderr is closed, there is no one to tell. The exit code still says it.
    let tell = |message: &str| {
        let _ = writeln!(io::stderr(), "minikv: {message}");
    };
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
            write_one(dir, |writer| writer.put(key, value, None))?;
        }
        [b"put", key, value, b"ttl", seconds] => {
            check_sizes(key, value).map_err(Failure::Typed)?;
            let seconds = parse_seconds(seconds).map_err(Failure::Typed)?;
            write_one(dir, |writer| writer.put(key, value, Some(seconds)))?;
        }
        [b"del", key] => {
            check_sizes(key, b"").map_err(Failure::Typed)?;
            write_one(dir, |writer| writer.del(key))?;
        }
        [b"get", key] => {
            check_sizes(key, b"").map_err(Failure::Typed)?;
            let Some(mut value) = store::get(dir, key)? else {
                return Ok(ExitCode::from(1));
            };
            value.push(b'\n');
            print(&value)?;
        }
        [b"scan"] => {
            let mut out = BufWriter::with_capacity(1 << 16, io::stdout().lock());
            store::scan(dir)?.each(|key, value| {
                [key, b"\t", value, b"\n"]
                    .iter()
                    .try_for_each(|part| out.write_all(part))
                    .map_err(output_failed)
            })?;
            out.flush().map_err(output_failed)?;
        }
        [b"compact"] => {
            let seq = Writer::new(dir)?.compact()?;
            print(format!("ok {seq}\n").as_bytes())?;
        }
        [b"load"] => load(dir)?,
        _ => return Err(wrong()),
    }
    Ok(ExitCode::SUCCESS)
}

fn check_sizes(key: &[u8], value: &[u8]) -> Result<(), String> {
    if key.is_empty() {
        return Err("the key is empty".into());
    }
    if key.len() > MAX_KEY {
        return Err(format!("the key has {} bytes, more than {MAX_KEY}", key.len()));
    }
    if value.len() > MAX_VALUE {
        return Err(format!("the value has {} bytes, more than {MAX_VALUE}", value.len()));
    }
    Ok(())
}

fn parse_seconds(seconds: &[u8]) -> Result<u64, String> {
    std::str::from_utf8(seconds)
        .ok()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|s| (1..=MAX_SECONDS).contains(s))
        .ok_or_else(|| format!("the seconds are not a whole number from 1 to {MAX_SECONDS}"))
}

fn print(bytes: &[u8]) -> Result<(), Failure> {
    let mut out = io::stdout().lock();
    out.write_all(bytes).and_then(|()| out.flush()).map_err(output_failed)
}

fn write_one(
    dir: &Path,
    change: impl FnOnce(&mut Writer) -> Result<u64, Trouble>,
) -> Result<(), Failure> {
    let mut writer = Writer::new(dir)?;
    let seq = change(&mut writer)?;
    writer.commit()?;
    print(format!("ok {seq}\n").as_bytes())
}

enum Line<'a> {
    Put(&'a [u8], &'a [u8], Option<u64>),
    Del(&'a [u8]),
    Compact,
}

/// Takes the value and the seconds apart, if the text ends like `V ttl SECONDS`.
fn split_seconds(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let space = text.iter().rposition(|&b| b == b' ')?;
    let seconds = &text[space + 1..];
    let value = text[..space].strip_suffix(b" ttl")?;
    (!seconds.is_empty() && seconds.iter().all(u8::is_ascii_digit)).then_some((value, seconds))
}

fn parse(line: &[u8]) -> Result<Line<'_>, String> {
    if line.len() > MAX_LINE {
        return Err("it is too long".into());
    }
    if line == b"compact" {
        return Ok(Line::Compact);
    }
    if let Some(rest) = line.strip_prefix(b"put ") {
        if let Some(space) = rest.iter().position(|&b| b == b' ') {
            let (key, rest) = (&rest[..space], &rest[space + 1..]);
            let (value, seconds) = match split_seconds(rest) {
                Some((value, seconds)) => (value, Some(parse_seconds(seconds)?)),
                None => (rest, None),
            };
            check_sizes(key, value)?;
            return Ok(Line::Put(key, value, seconds));
        }
    } else if let Some(key) = line.strip_prefix(b"del ") {
        if !key.contains(&b' ') {
            check_sizes(key, b"")?;
            return Ok(Line::Del(key));
        }
    }
    Err("this is not `put K V`, `put K V ttl SECONDS`, `del K` or `compact`".into())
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
            Ok(Line::Put(key, value, seconds)) => self.writer.put(key, value, seconds)?,
            Ok(Line::Del(key)) => self.writer.del(key)?,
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
