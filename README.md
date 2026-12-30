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

A value that is only good for a while, like a login, can end by itself. This one is gone after half an hour, as if it had never been there:

```
$ minikv shop put session anna ttl 1800
ok 5
```

Changes that belong together go into a `batch`. Either all of them are made or none:

```
$ printf 'del old:7\nput new:7 anna\n' | minikv shop batch
ok 7
```

`shop` is the folder of the store. It is made by the first write. `INTERFACE.md` lists all commands, sizes and exit codes.

## Build

`cargo build --release` makes `target/release/minikv`. It needs Linux and Rust 1.89 or newer, and no other packages. `scripts/check.sh` runs the tests.

## What you can count on

* **`ok N` means it is on the disk.** It is printed after the disk has confirmed the write. If the program is killed or the power goes before that, the write may be there or not, but everything that got its `ok` is there.
* **Damage is reported.** Each command checks the whole store before it answers. If something is not what was written, or the file is cut short or gone, you get a message, exit code 3 and no answer. A damaged store isn't changed either. There is no repair command, so keep a copy of what matters.
* **A `batch` is there as a whole or not at all**, whether it is refused, killed, or the power goes. Nobody sees half of it either, and keys with the same `ttl` in it end together.
* **Several scripts can use one store at the same time.** Writes wait for each other for a moment. `scan` shows the store as it was when it started, and you can write to the store while you read its output. A `load` that waits for its next line holds up nobody.

## Keys that end by themselves

* The time starts when the value is written. A new `put` replaces the value and the time: without `ttl` it stays for good. What the key had before never comes back.
* The time goes by the clock of your computer, also while the computer is off. If you set the clock forward, keys end earlier. If you set it back, they stay longer, and one that has just ended can be there again, unless the files were made small since.
* `scan` shows what was there when it started, also if a key ends while it prints.
* In a line for `load`, only ` ttl` and a number at the very end count as a time. So a value that itself ends like that can't be stored with `load` without a time. Use `put` as a command for it.
* `put a ttl 5` in `load` has no value in front of ` ttl 5`, so it stores the text `ttl 5`, for good. An empty value with a time has two spaces: `put a  ttl 5`.

## Changes that belong together

* `batch` takes the same lines as `load`, without `compact`. It reads until its input ends, and only then uses the store, so nobody waits for it meanwhile.
* The lines count one after the other, so the last word on a key wins. Each line gets its own number, and `ok N` says the last one. An empty batch changes nothing and prints the number as it is.
* If a line is wrong, nothing is changed, and the message says which line it was.
* If the script that writes the lines stops early, `batch` can't know that more should have come. In bash, `set -o pipefail` doesn't help against that, so write the lines to a file first if the script can fail: `make-changes > lines && minikv shop batch < lines`.
* A batch can have 100 MB. More is refused with exit code 2.

## Good to know

* For many changes use `load`. It brings the lines that are already there to the disk together, so it is much faster than one `put` for each.
* `load` stops at the first wrong line with exit code 2 and says which one it was. The lines before it count. A last line without a line break counts too.
* The files stay small by themselves. When a write finds that they have more than twice the size of what is in the store, and 1 MB on top, it makes them small on the way. So 1 MB that you overwrite all day takes 3 MB at most, and 4 MB for a moment.
* The write that does this takes longer than the others: hundredths of a second for a store of a few MB, about 1 to 2 seconds for 300 MB, and more for gigabytes. It needs room for the old and the new file. If there isn't enough, it just writes as usual, and the files get small another time.
* `compact` still makes the files as small as they can be, whenever you want.
* Each command reads the whole file. That takes hundredths of a second for 100,000 short values, and longer for gigabytes.
* Keys and values can hold tabs and line breaks. `scan` prints them as they are, so its lines are only easy to take apart if yours don't.
* `scan | head` ends `scan` with exit code 3, because it couldn't print everything. The store is fine.
* Stores from earlier versions go on as they are. But once a store has a key with a time, or a batch was made in it, an earlier version says that it is damaged, so don't mix them.
* To make a copy, copy the whole folder while nothing writes to it. An old copy put back in place can't be told from the real one.

The store is `minikv.db`. The empty file `minikv.made` says that there has been one, so a lost `minikv.db` isn't taken for a new store. How the file is laid out stands at the top of `src/store.rs`.
