# How the program is used

`minikv <dir> <command>` works on the store in the folder `<dir>`. A folder that isn't there is made by the first `put`, `del`, `load` or `compact`.

| Say this | What it does | What it prints | Exit code |
|---|---|---|---|
| `minikv <dir> put K V` | stores the value V under the key K, in place of an older one | `ok N` | 0 |
| `minikv <dir> del K` | takes the key away. It may be missing already | `ok N` | 0 |
| `minikv <dir> get K` | | the value and a line break, or nothing if there is no such key | 0, or 1 if there is none |
| `minikv <dir> scan` | | a line with the key, a tab and the value for each key, sorted by the bytes of the keys | 0 |
| `minikv <dir> compact` | makes the files small: what was replaced or deleted takes no more room | `ok N` | 0 |
| `minikv <dir> load` | reads lines from stdin and carries them out one after the other: `put K V`, `del K` or `compact` | for each line `ok N`, as soon as that line is done and before it waits for the next one | 0 |

* **N** is the number of the last write. The first `put` or `del` in a new store is number 1, and each further one counts one more, also a `del` of a missing key. `compact` prints the number and doesn't change it.
* **`ok N`** means that this write is safe on the disk.
* In a line for `load`, K has no space in it, and V is everything after the space behind K, spaces too. As a command, K and V can hold anything.
* K has 1 to 1024 bytes and V has 0 to 1,000,000 bytes. They can be any bytes, not only text.
* Exit code 2: the command was typed wrong, or a line for `load` isn't one of the three. Nothing of that command or line is carried out. Exit code 3: there is trouble with the store, such as a damaged file or a disk that fails.
* Messages for people go to stderr, never to stdout.
* It is one ordinary Rust program with only the standard library. `cargo build --release` in the top folder of the repo makes `target/release/minikv`. It runs on Linux.
