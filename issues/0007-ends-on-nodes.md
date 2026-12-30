# 7. Keys that end, on nodes too

What the user wrote:

> With a single store I can write `put session anna ttl 1800`, and the key ends by itself after 1800 seconds. A running node answers `error` to that line. From now on a node should take it, with the same meaning. It doesn't matter whether a node was restarted or another one does the work by then: the key ends when it should, for everybody. The clocks of my computers are never exactly the same, and still the nodes must never tell me different things. And `swap` goes along with it: a key that has ended is not there any more. For example, after `put lock anna ttl 30`, `swap lock anna bert` gives `ok` within the 30 seconds and `no` afterwards, whichever node I ask.

## Defaults chosen where the request leaves it open

* **The group has a time of its own**, and it stands in the same log as the writes. The node that leads takes it from its clock. A key has ended when an entry that is safe on more than half of the nodes says that it is late enough. So all nodes say the same, also after a restart.
* **This time never goes back.** If the clock of a new leader is behind, it goes on from where the group was. If the clock of the leader is set forward, keys end early.
* **The time starts when the leader takes the `put`**, not when the client sends it or gets its `ok`.
* **A key that ends costs nothing until somebody asks.** The first `get` or `swap` of any key after that waits until the end is safe on more than half of the nodes, so it takes about as long as a `put`.
* **That a key ends has no number.** N goes up only with writes, and still by one with each.
* **`put K ttl 5`** stores the value `ttl 5`, as in `load`.
* **In the folder of a node that is stopped**, `get` and `scan` go by the clock of that computer, because nobody else is there to ask.
* **Files of earlier versions go on as they are.** An earlier version refuses the folder of a node with exit code 3 once a key with a time is in it. In a group where only some nodes are new already, `put` without a time, `get` and `del` work as before.
