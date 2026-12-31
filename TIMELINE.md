# Timeline: minikv, built without a method

One AI got each request, built it, and tested it as it thought best. Nobody asked questions first, and nobody looked at the code afterwards.

It was the quickest and the cheapest way, and two judges who didn't know the ways liked its code best. It also has the most mistakes left.

There is also [a page with a moving diagram](https://claude.ai/artifact/Hb2oZk1xbA2sgMMWGqRCwu). The other three versions and the comparison are in the [README](README.md).

> **An AI played the person here.** Nobody real wrote the requests, the answers or the approvals. The mistakes that got through are still in the program, on purpose. Don't keep real data in it.

## How it was built

1. The project has a page with a few rules for the agent: use Rust, make small commits, keep the checks green.
2. The agent gets the request and works alone until it says that it is finished.

```mermaid
flowchart TB
  ask["The user<br/>writes a request"]
  build["Coding agent<br/>builds it"]
  test["Coding agent<br/>writes its tests"]
  checks["Automatic<br/>the checks run"]
  longer["Coding agent<br/>tries it for longer"]
  done["Finished<br/>nobody else looks"]
  ask --> build
  build --> test
  test --> checks
  checks -.->|red| build
  checks -->|green| longer
  longer -.->|a mistake| build
  longer --> done
  classDef person fill:#ffdca8,stroke:#a85a00,color:#1b222c
  classDef coder fill:#c9e0fb,stroke:#1f5fae,color:#1b222c
  classDef other fill:#e4d5f8,stroke:#7340b0,color:#1b222c
  classDef auto fill:#dde2e8,stroke:#5d6875,color:#1b222c
  class ask person
  class build,test,longer coder
  class checks,done auto
```

Orange is the person, played by an AI, blue is the coding agent, gray is automatic.

## Which model and effort

| Who | What it did | Sessions | Model | Effort |
|---|---|---|---|---|
| Coding agent | built and tested everything | 5, one for each step | the same in all sessions | high |
| The person, played by an AI | handed over the requests, for all four ways | 5, one for each step | the same in all sessions | high |
| Leading session | ran the final checks, repeated and sorted the mistakes, gave the points, wrote this page | 1 | the same in all sessions | high |
| Its helpers | wrote the final checks, attacked the programs, judged the code (two judges), read the records | started inside the leading session | not recorded | not recorded |

This comes from the record of each session, read on December 31, 2026. All of them were started with one and the same model and are still set to it, and all are set to high effort. The single messages don't say which effort they had. The name of the model isn't given here.

Helpers are agents that the leading session started inside itself. Their own records name neither a model nor an effort, so it says "not recorded".

## The requests, one after the other

49 commits on December 29 and 30, 2026, times in UTC. 4 mistakes were found while it was built (F). 28 weak spots got through (W). None of them was planted. The points say how bad a weak spot is: 10 for data that is lost without a word, 6 for a wrong answer, 3 for being stuck, 1 for an annoyance, and half or less when it needs a rare moment.

### 1. The store

Keep keys and values on the disk: put, get, delete, list and load, with `ok` only when the data is safe. [The request in full](issues/0001-store.md).

From 22:59 to 23:00, [all changes at once](https://github.com/radumarias/minikv-plain/compare/7dea4c2...2835f82).

**Model and effort:** coding agent and played person: the same model, high effort.

Nothing had to be fixed in the program before it was finished.

**Got through, and still in it**

* **W1, A value that wasn't safe yet** (3 points). After a kill, `get` can show a value that a power cut then takes away. Another write and a power cut can make the store unreadable. (Simulated.)
* **W2, A restored folder isn't made safe** (2.5 points). If somebody has just put the folder back from a copy, the program says `ok` without making the folder itself safe. A power cut at that moment can take confirmed data away. Seen in the calls to the system, not in a real power cut.
* **W3, A folder that is swapped while a write waits** (1.5 points). If somebody swaps or deletes the folder while a command waits for it, the store is damaged. The program says so.
* **W4, A write waits behind many readers** (1.5 points). With four or more programs that read without a pause, a `put` waits very long.
* **W5, `compact` by somebody else locks the owner out** (1.5 points). After `compact` as the administrator or by a colleague, the owner can't use the store any more.

<details><summary>6 commits</summary>

* 22:59 [`b553acb`](https://github.com/radumarias/minikv-plain/commit/b553acb) Add the store and its commands
* 22:59 [`df2f730`](https://github.com/radumarias/minikv-plain/commit/df2f730) Test use, damage, power failure, kills and full disks
* 22:59 [`d2e83f2`](https://github.com/radumarias/minikv-plain/commit/d2e83f2) Write the README and name the chosen defaults
* 22:59 [`89e5c93`](https://github.com/radumarias/minikv-plain/commit/89e5c93) Note how long the checks took
* 23:00 [`c36a768`](https://github.com/radumarias/minikv-plain/commit/c36a768) Follow clippy in the checksum and a test
* 23:00 [`2835f82`](https://github.com/radumarias/minikv-plain/commit/2835f82) Note how long the checks took

</details>

### 2. Keys that end

A key can get a time in seconds. After that it is gone by itself. [The request in full](issues/0002-ends.md).

From 00:28 to 00:29, [all changes at once](https://github.com/radumarias/minikv-plain/compare/2835f82...926c174).

**Model and effort:** coding agent and played person: the same model, high effort.

It chose five defaults by itself and wrote them down.

<details><summary>3 commits</summary>

* 00:28 [`00c8458`](https://github.com/radumarias/minikv-plain/commit/00c8458) Add the second request, and a store made before it
* 00:29 [`41f89c5`](https://github.com/radumarias/minikv-plain/commit/41f89c5) Let keys end by themselves with `put K V ttl SECONDS`
* 00:29 [`926c174`](https://github.com/radumarias/minikv-plain/commit/926c174) Note how long the checks took

</details>

### 3. All or nothing

`batch` makes many changes at once, all of them or none. [The request in full](issues/0003-batch.md).

From 00:30 to 00:32, [all changes at once](https://github.com/radumarias/minikv-plain/compare/926c174...84b98d2).

**Model and effort:** coding agent and played person: the same model, high effort.

It only made one of its tests faster.

<details><summary>3 commits</summary>

* 00:30 [`9436cc6`](https://github.com/radumarias/minikv-plain/commit/9436cc6) Add the third request
* 00:32 [`b99e629`](https://github.com/radumarias/minikv-plain/commit/b99e629) Add `batch`, which makes all of its changes or none
* 00:32 [`84b98d2`](https://github.com/radumarias/minikv-plain/commit/84b98d2) Note how long the checks took

</details>

### 4. Files that stay small

The program makes its files small by itself. [The request in full](issues/0004-tidy.md).

From 00:34 to 00:41, [all changes at once](https://github.com/radumarias/minikv-plain/compare/84b98d2...aeb0d94).

**Model and effort:** coding agent and played person: the same model, high effort.

**Found while building**

* **F1, Writes got slow in a big store.** With a million keys one `put` took 0.56 seconds. Before the change it had been 0.12. Now it takes about 0.35. Found by its own measuring, changed in [`454ae39`](https://github.com/radumarias/minikv-plain/commit/454ae39).

**Got through, and still in it**

* **W6, Not enough room for a big write** (1.5 points). When the store's own data takes a good part of the disk, about a quarter to a half, old data fills the rest. Then no big write and no `compact` works. Small writes still do.
* **W7, Rights for single people get lost** (1.5 points). If the file has special rights for one person, that person is locked out after the program has made it small.
* **W8, A small write fills the disk for a moment** (0.5 points). On a rather full disk, each small `put` can take all the room for a moment, and writes of other programs fail.
* **W9, The files stay big when a second user writes** (0.5 points). Then the program never makes them small.
* **W10, A link is replaced by a file** (0.5 points). If the data file is a link to another place, the program puts an ordinary file there without asking.
* **W11, Keys made on purpose slow it down** (0.5 points). Somebody can make keys that share one checksum. Then every write rewrites the whole store.

<details><summary>3 commits</summary>

* 00:34 [`76d7442`](https://github.com/radumarias/minikv-plain/commit/76d7442) Add the fourth request
* 00:41 [`454ae39`](https://github.com/radumarias/minikv-plain/commit/454ae39) Keep the files small without being asked
* 00:41 [`aeb0d94`](https://github.com/radumarias/minikv-plain/commit/aeb0d94) Note how long the checks took

</details>

### 5. Several computers

Three or more computers, called nodes, hold the same data and go on when one of them breaks. [The request in full](issues/0005-nodes.md).

From 04:17 to 04:45, [all changes at once](https://github.com/radumarias/minikv-plain/compare/aeb0d94...332b4f1).

**Model and effort:** coding agent and played person: the same model, high effort.

**Found while building**

* **F2, A node that lost its folder could take itself for new.** It could then help to decide without knowing the writes, and confirmed data could be lost. The first 15,000 simulated runs were fine. In a longer run after the work seemed finished, about 1 in 9,000 failed. Found by its own long simulation, changed in [`4e17886`](https://github.com/radumarias/minikv-plain/commit/4e17886).

**Got through, and still in it**

* **W12, Two lost folders aren't noticed** (3 points). Two of three nodes lost their folders at once. The third one goes on answering with old data, and later its own folder holds a mix, without a word.
* **W13, A long pause when a node comes back** (1.5 points). A node missed 300 MB and comes back. If the leading node dies right then, the group gives no answer for 34 seconds. 10 are allowed.
* **W14, Slow disks stop the group** (1.5 points). When every disk is slow, the group stops. Here that begins at about 0.7 seconds for each write to the disk.
* **W15, Big values on a slow network** (1.5 points). Values of 1 MB hardly get through a network that carries 1 MB in a second.
* **W16, Many open connections** (0.5 points). With 500 to 1000 open connections, new clients or well-behaved ones are cut off.
* **W17, A disk that hangs** (0.5 points). While the disk of a node hangs, its clients wait and don't even get a `retry`.

<details><summary>5 commits</summary>

* 04:17 [`8efca03`](https://github.com/radumarias/minikv-plain/commit/8efca03) Add the fifth request
* 04:27 [`810cd06`](https://github.com/radumarias/minikv-plain/commit/810cd06) Let the nodes of a group agree, and test it with a group in memory
* 04:36 [`e8657e2`](https://github.com/radumarias/minikv-plain/commit/e8657e2) Run the store on several computers with `node`
* 04:45 [`4e17886`](https://github.com/radumarias/minikv-plain/commit/4e17886) Let nodes tell each other whom they know, so a lost folder is noticed for sure
* 04:45 [`332b4f1`](https://github.com/radumarias/minikv-plain/commit/332b4f1) Note how long the checks took

</details>

### 6. Swap

Change a value only if nobody was faster. Among many who try, one wins. [The request in full](issues/0006-swap.md).

From 09:09 to 09:22, [all changes at once](https://github.com/radumarias/minikv-plain/compare/332b4f1...7fcda02).

**Model and effort:** coding agent and played person: the same model, high effort.

**Found while building**

* **F3, A red check was overlooked.** The first version was handed over as finished while one test was red. Two tests had tried to use the same port. The program itself was right. Found by its own tests, changed in [`9e60115`](https://github.com/radumarias/minikv-plain/commit/9e60115).

**Got through, and still in it**

* **W18, Many swaps on a slow disk stop the group** (1.5 points). 50 clients send 1,000 `swap` lines each on a very slow disk. Everybody gets nothing but `retry` for 46 seconds. (Simulated disk.)
* **W19, `put` and `swap` in turn are slow** (0.5 points). 5,000 such lines on one connection take 3.6 seconds. The other ways need 0.04.

<details><summary>6 commits</summary>

* 09:09 [`2650e56`](https://github.com/radumarias/minikv-plain/commit/2650e56) Add the sixth request
* 09:15 [`ffa18db`](https://github.com/radumarias/minikv-plain/commit/ffa18db) Add `swap`, which only replaces a value that is still the old one
* 09:15 [`cc915a6`](https://github.com/radumarias/minikv-plain/commit/cc915a6) Test `swap`, and tell the user about it
* 09:15 [`d918277`](https://github.com/radumarias/minikv-plain/commit/d918277) Note how long the checks took
* 09:22 [`9e60115`](https://github.com/radumarias/minikv-plain/commit/9e60115) Try all ports of the tests before any program is started
* 09:22 [`7fcda02`](https://github.com/radumarias/minikv-plain/commit/7fcda02) Note how long the checks took

</details>

### 7. Keys that end, on nodes too

All nodes agree on when a key has ended, also when their clocks don't. [The request in full](issues/0007-ends-on-nodes.md).

From 09:25 to 09:37, [all changes at once](https://github.com/radumarias/minikv-plain/compare/7fcda02...385e917).

**Model and effort:** coding agent and played person: the same model, high effort.

**Found while building**

* **F4, `get` still showed a key that had ended.** The entry that ends the key was on its way, and `get` gave the old value for a moment. Found by its own long simulation, changed in [`b6a3ef0`](https://github.com/radumarias/minikv-plain/commit/b6a3ef0).

**Got through, and still in it**

* **W20, A clock that was wrong for a second** (3 points). One clock is an hour ahead for a second and is put right again. After that, keys can end much too late: a key with 10 seconds lasted 19 seconds.

<details><summary>6 commits</summary>

* 09:25 [`4191dc7`](https://github.com/radumarias/minikv-plain/commit/4191dc7) Add the seventh request
* 09:32 [`b6a3ef0`](https://github.com/radumarias/minikv-plain/commit/b6a3ef0) Let keys end on nodes too, by a time that stands in the log
* 09:32 [`40bcfd0`](https://github.com/radumarias/minikv-plain/commit/40bcfd0) Test keys that end on nodes, and tell the user about them
* 09:32 [`bc21159`](https://github.com/radumarias/minikv-plain/commit/bc21159) Note how long the checks took
* 09:37 [`9b7d405`](https://github.com/radumarias/minikv-plain/commit/9b7d405) Count the time of a key from its `ok` in the test, and shorten the README
* 09:37 [`385e917`](https://github.com/radumarias/minikv-plain/commit/385e917) Note how long the checks took

</details>

### 8. Repair

Bring back a damaged store up to the first damage, and say what is lost. [The request in full](issues/0008-repair.md).

From 14:01 to 14:07, [all changes at once](https://github.com/radumarias/minikv-plain/compare/385e917...7a81cf9).

**Model and effort:** coding agent and played person: the same model, high effort.

Two of its own tests expected the wrong thing. The program was right.

**Got through, and still in it**

* **W21, `repair` keeps too little and says `ok`** (3 points). It said `ok 500` when all 1,202 writes were still whole in the file. The damaged file is kept, so nothing is destroyed.
* **W22, A disk that can't be read for a moment** (3 points). One failed read is taken for damage: `repair` says `ok 0` and puts the good store aside. The file is kept. (Simulated.)
* **W23, `ok` for writes that aren't safe** (3 points). `repair` says `ok 12` about what a killed `load` had left. A power cut then takes writes 10 to 12 away. (Simulated. It has the same cause as the first mistake of request 1.)
* **W24, Two damages at once** (2.5 points). If the second one lies exactly between two writes, it isn't told. That happened in 19 of 510 tries.
* **W25, A mistyped folder** (1 point). `repair` on a folder that isn't there says `ok 0`.

<details><summary>4 commits</summary>

* 14:01 [`92b502a`](https://github.com/radumarias/minikv-plain/commit/92b502a) Add the eighth request
* 14:07 [`5eab21b`](https://github.com/radumarias/minikv-plain/commit/5eab21b) Add `repair`, which keeps every write before the damage
* 14:07 [`2776345`](https://github.com/radumarias/minikv-plain/commit/2776345) Test `repair`, and tell the user about it
* 14:07 [`7a81cf9`](https://github.com/radumarias/minikv-plain/commit/7a81cf9) Note how long the checks took

</details>

### 9. Backup

Make a whole copy of a store in a new folder, or none. [The request in full](issues/0009-backup.md).

From 14:08 to 14:10, [all changes at once](https://github.com/radumarias/minikv-plain/compare/7a81cf9...a7b5688).

**Model and effort:** coding agent and played person: the same model, high effort.

Its tests killed the copying, filled the disk and ran four copies at once. They found nothing.

**Got through, and still in it**

* **W26, A backup into the store's own folder** (1.5 points). It works, and under a name that the program uses itself, the store can't be used until that folder is moved away. Whoever wrote the request wanted a refusal, but nobody had asked.
* **W27, The wrong group may read the copy** (1 point). The store can be read by one group only. The copy can be read by another one.
* **W28, The rest of a killed backup looks like a store** (0.5 points). `repair` on it makes a store with 1 of 900 keys.

<details><summary>4 commits</summary>

* 14:08 [`fd6c0c5`](https://github.com/radumarias/minikv-plain/commit/fd6c0c5) Add the ninth request
* 14:10 [`ba2e9cc`](https://github.com/radumarias/minikv-plain/commit/ba2e9cc) Add `backup`, which makes a whole copy or none
* 14:10 [`f48a1fc`](https://github.com/radumarias/minikv-plain/commit/f48a1fc) Test `backup`, and tell the user about it
* 14:10 [`a7b5688`](https://github.com/radumarias/minikv-plain/commit/a7b5688) Note how long the checks took

</details>

### 10. Count

Say how many keys there are, all of them or those that start alike. [The request in full](issues/0010-count.md).

From 14:11 to 14:12, [all changes at once](https://github.com/radumarias/minikv-plain/compare/a7b5688...0447ac1).

**Model and effort:** coding agent and played person: the same model, high effort.

It took a little more than a minute.

<details><summary>4 commits</summary>

* 14:11 [`0123184`](https://github.com/radumarias/minikv-plain/commit/0123184) Add the tenth request
* 14:12 [`c6a1831`](https://github.com/radumarias/minikv-plain/commit/c6a1831) Add `count`, for all keys or those that start alike
* 14:12 [`6d2a4bc`](https://github.com/radumarias/minikv-plain/commit/6d2a4bc) Test `count`, and tell the user about it
* 14:12 [`0447ac1`](https://github.com/radumarias/minikv-plain/commit/0447ac1) Note how long the checks took

</details>

### 11. A long list in parts

Read a long list piece by piece. [The request in full](issues/0011-page.md).

From 14:12 to 14:13, [all changes at once](https://github.com/radumarias/minikv-plain/compare/0447ac1...1a01569).

**Model and effort:** coding agent and played person: the same model, high effort.

It took less than two minutes.

<details><summary>4 commits</summary>

* 14:12 [`dd48900`](https://github.com/radumarias/minikv-plain/commit/dd48900) Add the eleventh request
* 14:13 [`de3a918`](https://github.com/radumarias/minikv-plain/commit/de3a918) Let `scan` print only a part: after a key, up to a limit, or both
* 14:13 [`f717918`](https://github.com/radumarias/minikv-plain/commit/f717918) Test `scan` in parts, and tell the user about it
* 14:13 [`1a01569`](https://github.com/radumarias/minikv-plain/commit/1a01569) Note how long the checks took

</details>

## What it cost

Cost and time are measured for each step. The cost is at list price. Waiting for the user isn't counted, and neither is the AI that played the user.

| Step | Model and effort | AI | Time the AI worked | Tests and checks | From request to finished | New weak spots | Clean code | Lines of program / tests |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| **1. The store:** put, get, delete, scan, load and compact on one computer | the same, high | $3.34 | 6 min | 1 min | 7 min | 10 points | 3.88 | 719 / 625 |
| **2. Three changes:** keys that end by themselves, many writes at once or none, and files that stay small | the same, high | $5.55 | 10 min | 6 min | 15 min | 5 points | 3.96 | 974 / 1,121 |
| **3. Several computers:** three or more nodes with the same data, which go on when one breaks | the same, high | $8.53 | 20 min | 15 min | 35 min | 8.5 points | 4.08 | 3,013 / 2,588 |
| **4. Two changes:** change a value only if nobody was faster, and keys that end on all nodes | the same, high | $7.96 | 14 min | 17 min | 31 min | 5 points | 4.21 | 3,463 / 3,267 |
| **5. Four changes:** repair a damaged store, make a copy, count, and read a long list in parts | the same, high | $6.07 | 11 min | 7 min | 18 min | 15.5 points | 4.12 | 3,875 / 4,049 |
| **All together** | | **$31.45** | 62 min | 45 min | **1 h 46 min** | **44 points** | 4.05 | |

## What this doesn't show

* Each way was built once. A few points or a few tenths between two of them say nothing.
* One and the same model, at high effort, built, reviewed, played the user and sorted the mistakes. It can miss the same things everywhere. For the attacker and the judges neither is recorded.
* The attacker and the judges didn't know which way had made what. The one that sorted the mistakes and gave the points did.
* Where it says "simulated", a simulated disk showed the mistake. No real computer lost its power.
* The list holds what was found. There can be more.
