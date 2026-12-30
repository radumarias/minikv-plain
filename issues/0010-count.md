# 10. Count

What the user wrote:

> I want to know how many things are in a store without printing them all. `minikv <dir> count` prints the number. `minikv <dir> count PREFIX` counts only the keys that start with PREFIX. For example, with milk, milkshake and eggs in the store, `count` prints 3 and `count milk` prints 2.

`INTERFACE.md` has a new version with this in it.

## Defaults chosen where the request leaves it open

* **None is an answer too**: `0` with exit code 0, also for a folder that isn't there.
* **An empty PREFIX** counts all keys, because all of them start with it. One that is longer than a key can be counts none.
* **It checks the whole store** like every other command. A damaged one is exit code 3 and not a number.
* **On a running node** there is no `count` line for now.
