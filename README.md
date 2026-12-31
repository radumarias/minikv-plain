# minikv, built without a method

One AI got each request, built it, and tested it as it thought best. Nobody asked questions first, and nobody looked at the code afterwards.

minikv is a small program that stores values under names, on one computer or on several. It was built from nothing **four times, each time in another way of working**, and changed in the same way ten more times. It was the quickest and the cheapest way, and two judges who didn't know the ways liked its code best. It also has the most mistakes left.

* **[The timeline](TIMELINE.md):** each request with its commits, what was found while it was built, and what got through.
* **[The page](https://claude.ai/artifact/Hb2oZk1xbA2sgMMWGqRCwu)** shows the same with a moving diagram. Its source is in `docs/`.

> **This is an example, not a program to use.** It has 28 known weak spots, some of which can lose data, and they were left in on purpose. An AI also played the person who asked, answered and approved. Nobody real reviewed this code.

## The four ways

| | Model and effort | AI, at list price | Time | Weak spots left | Clean code, 1 to 5 | Code and timeline | Page |
|---|---|---:|---:|---:|---:|---|---|
| **Plain, this one** | the same, high | $31.45 | 1 h 46 min | 44 points | 4.05 | [minikv-plain](https://github.com/radumarias/minikv-plain), [timeline](https://github.com/radumarias/minikv-plain/blob/main/TIMELINE.md) | [page](https://claude.ai/artifact/Hb2oZk1xbA2sgMMWGqRCwu) |
| Light | the same, high | $62.85 | 3 h 26 min | 31.5 points | 3.62 | [minikv-light](https://github.com/radumarias/minikv-light), [timeline](https://github.com/radumarias/minikv-light/blob/main/TIMELINE.md) | [page](https://claude.ai/artifact/HaLpDxbo2Qz31rdLZ8ecGC) |
| Light with lasting tests | the same, high | $103.31 | 8 h 53 min | 19.5 points | 3.75 | [minikv-light-lasting-tests](https://github.com/radumarias/minikv-light-lasting-tests), [timeline](https://github.com/radumarias/minikv-light-lasting-tests/blob/main/TIMELINE.md) | [page](https://claude.ai/artifact/QqQRTjbVGVTABUb6Y1iT5Q) |
| Full method | the same, high | $183.38 | 17 h 13 min | 35.5 points | 3.53 | [minikv-full](https://github.com/radumarias/minikv-full), [timeline](https://github.com/radumarias/minikv-full/blob/main/TIMELINE.md) | [page](https://claude.ai/artifact/9bV9phY1TaCnZrGiyK7ts3) |

A lower number of points is better. Each way was built once, so small differences say nothing. [The whole comparison](https://claude.ai/artifact/UhTD2yvjgFX9G8NkAQW9pH) has the details. The full method was developed in [machined](https://github.com/radumarias/machined). The pages and the comparison open for others only once their owner has shared them. Everybody who can read the repos can read the timelines.

## Which model and effort

| Who | What it did | Sessions | Model | Effort |
|---|---|---|---|---|
| Coding agent | built and tested everything | 5, one for each step | the same in all sessions | high |
| The person, played by an AI | handed over the requests, for all four ways | 5, one for each step | the same in all sessions | high |
| Leading session | ran the final checks, repeated and sorted the mistakes, gave the points, wrote this page | 1 | the same in all sessions | high |
| Its helpers | wrote the final checks, attacked the programs, judged the code (two judges), read the records | started inside the leading session | not recorded | not recorded |

This comes from the record of each session, read on December 31, 2026. All of them were started with one and the same model and are still set to it, and all are set to high effort. The single messages don't say which effort they had. The name of the model isn't given here.

Helpers are agents that the leading session started inside itself. Their own records name neither a model nor an effort, so it says "not recorded".

## Try it

You need Linux and Rust.

```
cargo build --release
target/release/minikv shop put milk 2     # ok 1
target/release/minikv shop get milk       # 2
```

[INTERFACE.md](INTERFACE.md) has all commands. `scripts/check.sh` runs the checks.

## What is where

* `src/` is the program, `tests/` are its tests, and `issues/` holds the requests with what was chosen.
* `AGENTS.md` is all that the agent was told about how to work.

License: [Apache 2.0](LICENSE)

---

# How to use minikv

This part is the README that the agent wrote.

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
$ minikv shop count
2
$ minikv shop compact
ok 4
```

`count` also tells how many keys start alike: `minikv shop count user:` counts `user:7` and `user:anna`.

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

If several programs change the same key, `swap` keeps them from overwriting each other. It stores the new value only if the old one is still there:

```
$ minikv shop put seat free
ok 8
$ minikv shop swap seat free anna
ok 9
$ minikv shop swap seat free ben
no
```

The store can also run [on several computers](#on-several-computers) that all hold the same.

`shop` is the folder of the store. It is made by the first write. `INTERFACE.md` lists all commands, sizes and exit codes.

### Build

`cargo build --release` makes `target/release/minikv`. It needs Linux and Rust 1.89 or newer, and no other packages. `scripts/check.sh` runs the tests.

### What you can count on

* **`ok N` means it is on the disk.** It is printed after the disk has confirmed the write. If the program is killed or the power goes before that, the write may be there or not, but everything that got its `ok` is there.
* **Damage is reported.** Each command checks the whole store before it answers. If something is not what was written, or the file is cut short or gone, you get a message, exit code 3 and no answer. A damaged store isn't changed either, until you ask for [`repair`](#if-a-store-is-damaged). It can't bring everything back, so keep a [copy](#a-copy-for-another-disk) of what matters.
* **A `batch` is there as a whole or not at all**, whether it is refused, killed, or the power goes. Nobody sees half of it either, and keys with the same `ttl` in it end together.
* **Several scripts can use one store at the same time.** Writes wait for each other for a moment. `scan` shows the store as it was when it started, and you can write to the store while you read its output. A `load` that waits for its next line holds up nobody.

### Keys that end by themselves

* The time starts when the value is written. A new `put` replaces the value and the time: without `ttl` it stays for good. What the key had before never comes back.
* The time goes by the clock of your computer, also while the computer is off. If you set the clock forward, keys end earlier. If you set it back, they stay longer, and one that has just ended can be there again, unless the files were made small since.
* `scan` shows what was there when it started, also if a key ends while it prints.
* In a line for `load`, only ` ttl` and a number at the very end count as a time. So a value that itself ends like that can't be stored with `load` without a time. Use `put` as a command for it.
* `put a ttl 5` in `load` has no value in front of ` ttl 5`, so it stores the text `ttl 5`, for good. An empty value with a time has two spaces: `put a  ttl 5`.

### A long list in parts

```
$ minikv shop scan limit 2
bread	1
butter	3
$ minikv shop scan after butter limit 2
milk	2
tea	green tea
$ minikv shop scan after tea limit 2
```

* The last key of one part leads to the next. When nothing comes any more, you have seen everything. As a script:

  ```
  last=
  while part=$(minikv shop scan after "$last" limit 1000) && [ "$part" ]; do
    printf '%s\n' "$part"
    last=$(printf '%s\n' "$part" | tail -n 1 | cut -f 1)
  done
  ```
* All keys come after an empty KEY, so the script can start with that. If keys or values hold tabs or line breaks, it can't find the last key that way.
* KEY needn't be there. So nothing is left out or printed twice if somebody deletes it meanwhile.
* **Each part shows the store as it is at that moment.** What others change between two parts can be seen or not, depending on where it is. For the whole list at one moment, take `scan` alone.
* Each part reads the whole file, so take parts that aren't too small. Thousands of keys at once are fine.

### Changes that belong together

* `batch` takes the same lines as `load`, without `compact`. It reads until its input ends, and only then uses the store, so nobody waits for it meanwhile.
* The lines count one after the other, so the last word on a key wins. Each line gets its own number, and `ok N` says the last one. An empty batch changes nothing and prints the number as it is.
* If a line is wrong, nothing is changed, and the message says which line it was.
* If the script that writes the lines stops early, `batch` can't know that more should have come. In bash, `set -o pipefail` doesn't help against that, so write the lines to a file first if the script can fail: `make-changes > lines && minikv shop batch < lines`.
* A batch can have 100 MB. More is refused with exit code 2.

### Only if nobody was faster

* `swap K OLD NEW` compares and stores in one step, so nobody can come in between. If ten ask at the same moment, one hears `ok N`, and the others hear `no` with exit code 1.
* To change a value that others change too, read it, work out the new one, and `swap`. After a `no`, start again:

  ```
  while old=$(minikv shop get count); do
    minikv shop swap count "$old" $((old + 1)) && break
    [ $? = 1 ] || break   # 1 is `no`. Anything else is trouble with the store
  done
  ```
* It compares all bytes. Capital letters and spaces count.
* It can't make a new key. If there is none, or it has ended, the answer is `no`. So give the key a first value with `put`.
* The new value stays for good, even if the old one had a `ttl`.
* `load` and `batch` don't take `swap` lines.

### A copy for another disk

```
$ minikv shop backup /mnt/usb/monday
ok 10
$ minikv /mnt/usb/monday get milk
2
```

* **The copy is a store of its own**, with everything that `shop` held at that moment, up to write 10. All commands work on it, and from then on the two have nothing to do with each other. Keys with a time end in both at the same moment.
* **`ok` means that all of it is on the disk.** Still tell the system that you want to take the disk out, as always.
* **There is never half a copy under that name.** While it is being made it is called `monday.part-1`. If the program is killed or the power goes, that folder can stay behind. It is of no use, and you can delete it. The next `backup` works all the same.
* **Nothing is overwritten.** If there is already something called `monday`, even an empty folder, it is exit code 3. So take a new name each time: `minikv shop backup /mnt/usb/$(date +%F)`.
* **The folder around it has to be there.** If `/mnt/usb` is missing, you get exit code 3 and not a copy on the wrong disk. But if it is there and just nothing is plugged in, nobody can tell.
* Others can use the store meanwhile, and write to it. `shop` isn't changed.
* From a damaged store there is no copy. Use [`repair`](#if-a-store-is-damaged) first.
* The copy has the same access rights as the store, so nobody else can read it if they can't read that. It belongs to you. Some disks, like most USB sticks, don't know such rights.
* To go back to a copy, move the old folder away and make a `backup` of the copy in its place: `mv shop shop.old && minikv /mnt/usb/monday backup shop`.

### If a store is damaged

```
$ minikv shop get milk
minikv: shop/minikv.db is damaged: the record at byte 8352 is not what was written
$ minikv shop repair
minikv: every write up to 6 is kept. The damaged file is now shop/minikv.db.damaged-1
ok 6
```

* **Afterwards the store is exactly as it was right after write 6**, and the next one is number 7. Everything from the first write on that can't be read any more is gone from the store, also what is still good behind it, because it may build on what is lost. A `batch` is kept as a whole or not at all.
* **Nothing is thrown away.** The damaged file stays in the folder as it is, under the name that the message says. Delete it when you don't need it any more. Until then it takes its room.
* **Sometimes there is no way back**: exit code 3, and nothing is changed. When the files are made small, by `compact` or by themselves, the values that were replaced before are gone for good. If the damage is in what was left then, no earlier moment can be put together any more. The same if the file is gone or holds something else. Then you need your copy.
* On a store without damage, `repair` changes nothing and prints the last number.
* It can be stopped at any time and started again. It needs room for a second file.
* It isn't for the folder of a node. A node gets everything from the others, see [there](#on-several-computers).

### On several computers

Three computers that all hold the same go on when one of them breaks. Start one node on each, with the same list everywhere. The number is the place of this computer in the list, counted from 0:

```
one$   minikv shop node 0 10.0.0.1:7000,10.0.0.2:7000,10.0.0.3:7000
two$   minikv shop node 1 10.0.0.1:7000,10.0.0.2:7000,10.0.0.3:7000
three$ minikv shop node 2 10.0.0.1:7000,10.0.0.2:7000,10.0.0.3:7000
```

Your scripts send lines to any of them, for example with `nc` (some versions need `-N` to end when all is said):

```
$ printf 'put milk 2\nget milk\n' | nc -N 10.0.0.2 7000
ok 1
value 2
```

* **`ok N` means that more than half of the computers have it on their disks.** If one breaks for good, nothing is lost, and everybody who asks later gets it, wherever they ask.
* **More than half have to run and reach each other**: 2 of 3, or 3 of 5. The others, and all if there are too few, answer `retry`.
* **`retry` is normal for a moment**, for example in the first second after the start, and for 1 to 3 seconds after a computer broke. Ask again, here or at another one, with a short pause. A write that got `retry` may have been made or not. But it won't turn up later, over a newer write that got its `ok`.
* **If the connection breaks before the answer**, the write may have been made too, even a moment later. Asking again with the same line is fine, as long as nobody else has written the key meanwhile.
* **One that was away catches up by itself.** Just start it again.
* **If a computer has lost its folder**, start it with the same command and an empty folder while all the others run. It gets everything from them. If one of the others is missing, it waits for that one, because it can't know what it had promised, and says so. Never lose the folders of two at a time, and never put back an old copy of a folder: both can make writes disappear that had their `ok`.
* **A line without a line break at its end** isn't carried out, because the rest of it may have been lost on the way.
* **`swap K OLD NEW` works on a node too**, and only one can win in the whole group, also if a computer breaks meanwhile. After a `retry` or a broken connection, you can't know whether your `swap` was made. If you ask again, a `no` can mean that you had won already. So use values that say who wrote them, and look with `get`.
* **`put K V ttl SECONDS` works on a node too.** The key ends for all nodes at once: when one of them has said that it is gone, none gives the old value any more, whatever their clocks say and whichever of them starts again. After `put lock anna ttl 30`, `swap lock anna bert` gives `ok` within the 30 seconds and `no` afterwards.
* **The time goes by the clock of the computer that leads.** Another one can take over at any time, so if the clocks differ by 2 seconds, a key can end that much too early or too late. Let the computers set their clocks over the network, as most do by themselves. If one is wrong by hours, keys can end hours too early.
* **To use a new version**, stop, replace and start one computer after the other. Send lines with `ttl` or `swap` only when all have it. An earlier version can't read the folder of a node any more once a key with a time is in it.
* **`load`, `batch` and `compact`** don't work on a node for now. For many changes, send many lines without waiting for each answer.
* **The folder keeps every write that was ever made**, so it grows. Starting a node takes about 2 seconds for each GB in it, and each write needs up to 100 bytes of memory for good, besides the keys.
* **The folder belongs to its node.** When the node is stopped, `minikv shop get milk`, `scan` and `count` show what it knew, and `backup` makes an ordinary store of it. The last second may be missing there, and whether a key has ended goes by the clock of this computer. An ordinary store can't be turned into a node, but its keys can be copied, if keys and values have no line breaks and the keys no spaces: `minikv old scan | sed 's/^\([^\t]*\)\t/put \1 /' | nc -N 10.0.0.1 7000`. Look for `retry` and `error` in the answers. Keys with a time stay for good that way.
* **The number and the size of the list are fixed** with the first start. The addresses can change, but have to be the same everywhere again.
* **There is no password and nothing is encrypted.** Use it only in a network of your own, and open the port to nobody else. If a name in the list means `127.0.0.1` on the computer itself, as on some systems, the others can't reach it. Then use numbers.
* A node runs until you stop it, for example with Ctrl-C, and you can do that at any time. Messages go to stderr. If its disk fails or its file is damaged, it ends with exit code 3.

### Good to know

* For many changes use `load`. It brings the lines that are already there to the disk together, so it is much faster than one `put` for each.
* `load` stops at the first wrong line with exit code 2 and says which one it was. The lines before it count. A last line without a line break counts too.
* The files stay small by themselves. When a write finds that they have more than twice the size of what is in the store, and 1 MB on top, it makes them small on the way. So 1 MB that you overwrite all day takes 3 MB at most, and 4 MB for a moment.
* The write that does this takes longer than the others: hundredths of a second for a store of a few MB, about 1 to 2 seconds for 300 MB, and more for gigabytes. It needs room for the old and the new file. If there isn't enough, it just writes as usual, and the files get small another time.
* `compact` still makes the files as small as they can be, whenever you want.
* Each command reads the whole file. That takes hundredths of a second for 100,000 short values, and longer for gigabytes.
* `count` looks at the bytes of the keys, so capital letters count and `*` is only a star. If no key fits, it prints `0`, with exit code 0.
* Keys and values can hold tabs and line breaks. `scan` prints them as they are, so its lines are only easy to take apart if yours don't.
* `scan | head` ends `scan` with exit code 3, because it couldn't print everything. The store is fine.
* Stores from earlier versions go on as they are. But once a store has a key with a time, or a batch was made in it, an earlier version says that it is damaged, so don't mix them.
* An old copy put back in place of the store can't be told from the real one.

The store is `minikv.db`. The empty file `minikv.made` says that there has been one, so a lost `minikv.db` isn't taken for a new store. How the file is laid out stands at the top of `src/store.rs`. A node has `node.db` and `node.made` instead, see `src/journal.rs`. How the nodes agree stands at the top of `src/raft.rs`.
