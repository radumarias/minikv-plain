# minikv

A small program that keeps keys and values on your disk, for your own scripts.

```
$ minikv shop put milk 2
ok 1
$ minikv shop get milk
2
$ printf 'put bread 1\nput tea green tea\ndel milk\n' | minikv shop load
ok 2
ok 3
ok 4
$ minikv shop scan
bread	1
tea	green tea
$ minikv shop compact
ok 4
```

`shop` is the folder of the store. It is made by the first write. `INTERFACE.md` lists all commands, sizes and exit codes.

## Build

`cargo build --release` makes `target/release/minikv`. It needs Linux and Rust 1.89 or newer, and no other packages. `scripts/check.sh` runs the tests.

## What you can count on

* **`ok N` means it is on the disk.** It is printed after the disk has confirmed the write. If the program is killed or the power goes before that, the write may be there or not, but everything that got its `ok` is there.
* **Damage is reported.** Each command checks the whole store before it answers. If something is not what was written, or the file is cut short or gone, you get a message, exit code 3 and no answer. A damaged store isn't changed either. There is no repair command, so keep a copy of what matters.
* **Several scripts can use one store at the same time.** Writes wait for each other for a moment. `scan` shows the store as it was when it started, and you can write to the store while you read its output. A `load` that waits for its next line holds up nobody.

## Good to know

* For many changes use `load`. It brings the lines that are already there to the disk together, so it is much faster than one `put` for each.
* `load` stops at the first wrong line with exit code 2 and says which one it was. The lines before it count. A last line without a line break counts too.
* The files only grow until you run `compact`. While it runs, it needs room for the old and the new file.
* Each command reads the whole file. That takes hundredths of a second for 100,000 short values, and longer for gigabytes.
* Keys and values can hold tabs and line breaks. `scan` prints them as they are, so its lines are only easy to take apart if yours don't.
* `scan | head` ends `scan` with exit code 3, because it couldn't print everything. The store is fine.
* To make a copy, copy the whole folder while nothing writes to it. An old copy put back in place can't be told from the real one.

The store is `minikv.db`. The empty file `minikv.made` says that there has been one, so a lost `minikv.db` isn't taken for a new store. How the file is laid out stands at the top of `src/store.rs`.
