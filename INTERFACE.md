# How the program is used

`minikv <dir> <command>` works on the store in the folder `<dir>`. A folder that isn't there is made by the first `put`, `del`, `load`, `batch` or `compact`, and by `node`.

| Say this | What it does | What it prints | Exit code |
|---|---|---|---|
| `minikv <dir> put K V` | stores the value V under the key K, in place of an older one | `ok N` | 0 |
| `minikv <dir> put K V ttl SECONDS` | the same, and the key is gone by itself that many seconds later | `ok N` | 0 |
| `minikv <dir> swap K OLD NEW` | stores the value NEW under the key K, but only if its value is OLD now. Otherwise it changes nothing | `ok N`, or `no` if the value is another one or there is no such key | 0, or 1 for `no` |
| `minikv <dir> del K` | takes the key away. It may be missing already | `ok N` | 0 |
| `minikv <dir> get K` | | the value and a line break, or nothing if there is no such key | 0, or 1 if there is none |
| `minikv <dir> scan` | | a line with the key, a tab and the value for each key, sorted by the bytes of the keys | 0 |
| `minikv <dir> compact` | makes the files small: what was replaced or deleted takes no more room | `ok N` | 0 |
| `minikv <dir> repair` | makes a damaged store work again, with as many of its writes as can be saved | `ok N`, the last write that it kept | 0 |
| `minikv <dir> backup FOLDER` | makes FOLDER, a store of its own that holds what is in `<dir>` at one moment | `ok N`, the last write in the copy | 0 |
| `minikv <dir> scan limit N` | | the same, but only the first N keys. N is a whole number from 1 on, in digits | 0 |
| `minikv <dir> scan after KEY` | | the same, but only the keys that come after KEY in this order. KEY itself needn't be there | 0 |
| `minikv <dir> scan after KEY limit N` | | the first N of these | 0 |
| `minikv <dir> count` | | how many keys there are | 0 |
| `minikv <dir> count PREFIX` | | how many keys start with PREFIX, byte for byte | 0 |
| `minikv <dir> load` | reads lines from stdin and carries them out one after the other: `put K V`, `put K V ttl SECONDS`, `del K` or `compact` | for each line `ok N`, as soon as that line is done and before it waits for the next one | 0 |
| `minikv <dir> batch` | reads lines from stdin, like those for `load` but without `compact`, and carries them out all at once, when stdin has ended: all of them or none | one line `ok N` | 0 |

* **N** is the number of the last write. The first `put` or `del` in a new store is number 1, and each further one counts one more, also a `del` of a missing key. `compact` prints the number and doesn't change it.
* **`ok N`** means that this write is safe on the disk.
* A `batch` that changes something raises N by at least one, and the next write goes on from there. Up to 1,000 lines with 1,000,000 bytes in all work for sure. More may be refused with exit code 2. If one line is wrong, the exit code is 2 and nothing of the batch is carried out.
* **SECONDS** is a whole number from 1 to 1000000000, in digits. That a key ends by itself is no write and doesn't change N. A key that has ended is gone for every command.
* A `swap` that says `ok` is a write like `put`: it has a number, and the new value has no time, even if the old one had. A folder that isn't there isn't made by `swap`; the answer is `no`. If several commands or clients ask for a `swap` from the same value at the same moment, only one hears `ok`. `load` and `batch` take no `swap` lines.
* After `repair` the store is exactly as it was right after write N, and the next write goes on from N. Every write before the first one that can't be read any more is kept, a `batch` all or nothing. The damaged files stay in the folder under other names, byte for byte. If there is no moment any more that it can bring back for sure, for example because what `compact` has left is damaged itself, or because a value of that time was replaced since and is no longer in the files, it says so with exit code 3 and changes nothing. On a store without damage it changes nothing either. If it is stopped in the middle, the store is damaged as before or repaired, and `repair` can be called again.
* When `backup` says `ok`, the copy is safe on the disk like any write. Keys with a time end there at the same moment, and its next number goes on from N. `<dir>` isn't changed, and commands that run there at the same time lose nothing. A FOLDER that is there already is refused, with nothing changed in it. If anything goes wrong or it is stopped in the middle, either there is no such folder, or FOLDER is the whole copy, or every command on what is left under that name ends with exit code 3. From a damaged store, or one that isn't there, no copy is made: exit code 3.
* In a line for `load`, K has no space in it, and V is everything after the space behind K, spaces too. Only a line that ends with a space, `ttl`, a space and digits has a time, and then V is what stands before that. As a command, K and V can hold anything.
* K has 1 to 1024 bytes and V has 0 to 1,000,000 bytes. They can be any bytes, not only text.
* Exit code 2: the command was typed wrong, or a line isn't one of these. Nothing of that command or line is carried out. Exit code 3: there is trouble with the store, such as a damaged file or a disk that fails.
* Messages for people go to stderr, never to stdout.
* It is one ordinary Rust program with only the standard library. `cargo build --release` in the top folder of the repo makes `target/release/minikv`. It runs on Linux.

## On several computers

`minikv <dir> node ID ADDR,ADDR,...` runs one node of a group and goes on until somebody stops it. Each node has a folder of its own. ADDR is `host:port`, the list is the same and in the same order on all of them, and ID is this node's place in it, counted from 0. The node listens on its own address, for the other nodes and for clients. Groups of 1 to 7 nodes work, and 3 or 5 are usual.

A client opens a TCP connection to any node and sends lines that end with a line break. For each line it gets one line back, in the same order. The lines of one connection are carried out one after the other. It may send many lines without waiting, and keep the connection open.

| Line | Answer |
|---|---|
| `put K V` | `ok N`, when the write is safe on the disks of more than half of the nodes |
| `put K V ttl SECONDS` | the same, and the key is gone by itself that many seconds later |
| `del K` | `ok N`, the same way. The key may be missing already |
| `swap K OLD NEW` | `ok N`, the same way, if the value of K was OLD, or `no` if at some moment between the question and the answer it was another one or there was no such key. K and OLD have no spaces in them, and NEW is everything after the space behind OLD. If OLD is empty, two spaces follow K |
| `get K` | `value V`, or `none` if there is no such key |

* **`retry`** can be the answer to each of them: this node can't say it right now, for example because another one has to do it or too few are there. A write that got `retry`, or no answer because the connection broke, may have happened or not. The client asks again, here or at another node.
* A line that isn't one of these gets an answer that begins with `error`, and nothing is stored. The connection stays usable. K and V are as in a line for `load`, with the same limits. A time is written as in a line for `load`, and 0 or more than 1000000000 gets `error`. A `swap` line has no time: `ttl 5` at its end belongs to NEW.
* **N** goes up with each write of the group. It may skip numbers.
* All answers fit one order of all writes, the same for everybody, `no` too: once a write was answered with `ok`, or a `get` has shown it, no later `get` on any node gives something older.
* While more than half of the nodes run and reach each other, a client that keeps asking them all gets something else than `retry` within 10 seconds, also right after a node died. A node that comes back catches up without any help, also after `kill -9` or a power cut. One node whose folder was lost may start again with an empty one while all the others are there.
* The time of a key starts when its `put` is carried out. The clocks of the computers may differ by a few seconds, and a key may end that much too early or too late, also after nodes stood still. But the answers still fit one order: once any node has answered as if a key had ended, with `none` or with `no`, no running node gives its old value any more, whatever the clocks say and whichever nodes are restarted.
* At least 50 clients can be connected to a node at once. What a client sends, or does not read, never ends a node or holds up the others for long.
* Only the user's own computers reach the ports. There is no password.
* The folder of a node belongs to the node. Commands that write there (`put`, `swap`, `del`, `load`, `batch`, `compact`, `repair`) end with exit code 3, also while it is stopped, and so does `node` on a folder that already holds an ordinary store. When the node is stopped, `get`, `scan`, `count` and `backup` work on its folder and go by what this node knows (a copy is an ordinary store); the writes of the last seconds before the stop may be missing there. While it runs, they may work or end with exit code 3.
* If the node's disk fails or its files are damaged, it ends with exit code 3 and a message.
* The files of a node may grow for now. They needn't become small by themselves.
