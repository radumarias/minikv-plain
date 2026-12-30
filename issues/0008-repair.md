# 8. Repair

What the user wrote:

> When a store is damaged, every command refuses to work, and I'm stuck. I want `minikv <dir> repair`. It keeps every write up to the first one that can't be read any more, and after that the store works again. It prints `ok N`, where N is the last write that it kept. It must never destroy anything: the damaged files stay in the folder, under other names. On a store that is fine it changes nothing and prints `ok` with the last number too. For example, ten writes, and then the seventh gets damaged on the disk: `repair` prints `ok 6`, and `get` and `put` work again.

`INTERFACE.md` has a new version with this in it.

## Defaults chosen where the request leaves it open

* **What is behind the damage is left out**, even if it can still be read. So the store is as it really was at one moment, and never a mixture.
* **What `compact` has left belongs together**, also when it ran by itself. If something in there is damaged, `repair` ends with exit code 3, unless `compact` had nothing to leave out: then it goes back to the write before the damage as always.
* **`ok 0`** and an empty store is the answer if already the first write is damaged, and it is sure that it was the first one.
* **The damaged file is called `minikv.db.damaged-1`**, the next one `-2` and so on. A message on stderr says so.
* **A store that only needs the usual care after a crash isn't damaged.** `repair` doesn't change that either.
* **A folder that isn't there, or has no store in it**, is an empty store: `ok 0`, and nothing is made.
* **A part of the disk that can't be read** counts as damage too.
* **Stores of earlier versions can be repaired too.** The files say only from now on how far `compact` got. For older ones it is worked out from how many writes there have been. If that isn't enough to be sure, it is exit code 3.
* **Earlier versions can still use the files.**
