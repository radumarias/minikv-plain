#![allow(dead_code)]
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct Said {
    pub code: i32,
    pub out: Vec<u8>,
    pub err: String,
}

impl Said {
    #[track_caller]
    pub fn is(&self, code: i32, out: impl AsRef<[u8]>) {
        let (a, b) = (String::from_utf8_lossy(&self.out), String::from_utf8_lossy(out.as_ref()));
        assert_eq!((self.code, a), (code, b), "stderr: {}", self.err);
        assert_eq!(self.out, out.as_ref());
    }
}

pub struct Kv {
    _tmp: tempfile::TempDir,
    pub dir: PathBuf,
}

impl Kv {
    pub fn new() -> Kv {
        let tmp = tempfile::tempdir().unwrap();
        Kv { dir: tmp.path().join("shop"), _tmp: tmp }
    }

    pub fn db(&self) -> PathBuf {
        self.dir.join("minikv.db")
    }

    pub fn run<A: AsRef<[u8]>>(&self, args: &[A]) -> Said {
        self.run_with(args, b"")
    }

    pub fn load(&self, input: impl AsRef<[u8]>) -> Said {
        self.run_with(&["load"], input.as_ref())
    }

    pub fn batch(&self, input: impl AsRef<[u8]>) -> Said {
        self.run_with(&["batch"], input.as_ref())
    }

    pub fn run_with<A: AsRef<[u8]>>(&self, args: &[A], input: &[u8]) -> Said {
        let mut child = self.start(args);
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        // It may stop before it has read everything.
        let feeder = std::thread::spawn(move || drop(stdin.write_all(&input)));
        let done = child.wait_with_output().unwrap();
        feeder.join().unwrap();
        Said {
            code: done.status.code().expect("not killed"),
            out: done.stdout,
            err: String::from_utf8_lossy(&done.stderr).into(),
        }
    }

    pub fn start<A: AsRef<[u8]>>(&self, args: &[A]) -> Child {
        command(&self.dir, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }
}

pub fn command<A: AsRef<[u8]>>(dir: &Path, args: &[A]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_minikv"));
    command.arg(dir).args(args.iter().map(|a| OsStr::from_bytes(a.as_ref())));
    command
}
