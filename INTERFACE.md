# How the program is used

`minikv <dir> <command>` works on the store in the folder `<dir>`. A folder that isn't there is made by the first `put`, `del`, `load`, `batch` or `compact`.

| Say this | What it does | What it prints | Exit code |
|---|---|---|---|
| `minikv <dir> put K V` | stores the value V under the key K, in place of an older one | `ok N` | 0 |
| `minikv <dir> put K V ttl SECONDS` | the same, and the key is gone by itself that many seconds later | `ok N` | 0 |
| `minikv <dir> del K` | takes the key away. It may be missing already | `ok N` | 0 |
| `minikv <dir> get K` | | the value and a line break, or nothing if there is no such key | 0, or 1 if there is none |
| `minikv <dir> scan` | | a line with the key, a tab and the value for each key, sorted by the bytes of the keys | 0 |
| `minikv <dir> compact` | makes the files small: what was replaced or deleted takes no more room | `ok N` | 0 |
| `minikv <dir> load` | reads lines from stdin and carries them out one after the other: `put K V`, `put K V ttl SECONDS`, `del K` or `compact` | for each line `ok N`, as soon as that line is done and before it waits for the next one | 0 |
| `minikv <dir> batch` | reads lines from stdin, like those for `load` but without `compact`, and carries them out all at once, when stdin has ended: all of them or none | one line `ok N` | 0 |

* **N** is the number of the last write. The first `put` or `del` in a new store is number 1, and each further one counts one more, also a `del` of a missing key. `compact` prints the number and doesn't change it.
* **`ok N`** means that this write is safe on the disk.
* A `batch` that changes something raises N by at least one, and the next write goes on from there. Up to 1,000 lines with 1,000,000 bytes in all work for sure. More may be refused with exit code 2. If one line is wrong, the exit code is 2 and nothing of the batch is carried out.
* **SECONDS** is a whole number from 1 to 1000000000, in digits. That a key ends by itself is no write and doesn't change N. A key that has ended is gone for every command.
* In a line for `load`, K has no space in it, and V is everything after the space behind K, spaces too. Only a line that ends with a space, `ttl`, a space and digits has a time, and then V is what stands before that. As a command, K and V can hold anything.
* K has 1 to 1024 bytes and V has 0 to 1,000,000 bytes. They can be any bytes, not only text.
* Exit code 2: the command was typed wrong, or a line isn't one of these. Nothing of that command or line is carried out. Exit code 3: there is trouble with the store, such as a damaged file or a disk that fails.
* Messages for people go to stderr, never to stdout.
* It is one ordinary Rust program with only the standard library. `cargo build --release` in the top folder of the repo makes `target/release/minikv`. It runs on Linux.
