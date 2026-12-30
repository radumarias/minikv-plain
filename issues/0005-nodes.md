# 5. The same store on several computers

What the user wrote:

> One computer can break or be switched off, and then my scripts have nothing to work with. I want to run the store on three computers that all hold the same. On each one I start `minikv <dir> node ID ADDR,ADDR,ADDR`, with the same list everywhere, and my scripts send lines like `put milk 2` or `get milk` to any of them over the network. As long as more than half of the computers run and reach each other, everything works. When one of them says `ok`, the data is safe on more than half of them, so if one breaks for good, nothing is lost. One that was away catches up by itself. They must never tell me different things: what was answered with `ok` is there for everybody who asks later. For example, I send `put milk 2` to the first computer and get `ok 1`. Then I pull its plug, and a few seconds later `get milk` on one of the other two gives `value 2`.

## Defaults chosen where the request leaves it open

* **Every node takes every line.** One that doesn't lead passes writes on to the one that does, so a script that knows only one address works too. `retry` comes only if there is no leader, or it can't be reached.
* **N is 1 for the first write** and goes up by one with each further one. Nothing is skipped for now.
* **After `retry` a write can't turn up later** over one that was sent afterwards and got its `ok`. This is more than `INTERFACE.md` asks for. It doesn't hold for a connection that broke before the answer.
* **`get` always asks more than half of the nodes** whether the answer is still right, so it costs a trip over the network. No clock has to be right for that.
* **A leader is missed after 1 to 2 seconds**, and a client waits up to about 4 seconds for an answer before it gets `retry`.
* **A node with an empty folder** looks around first. If the others don't know it, it is new, and 3 seconds and more than half of the nodes are enough. If they know it, it has lost its folder, and waits until all others are there.
* **A last line without a line break** isn't carried out on a node, other than in `load`.
* **A line that is too long** gets its `error` when its end has come. The rest of the connection goes on.
* **At most 500 clients at once.** With one more, the one that was quiet for the longest time is disconnected.
* **The folder says which node of how many it is.** With another ID or another number of nodes, `node` ends with exit code 3. The addresses may change.
* **A wrong ID, list or address** is a wrongly typed command: exit code 2. An address that can't be listened on is exit code 3.
* **While a node runs, `get` and `scan` on its folder** are refused with exit code 3.
* **What counts gets into the folder within half a second**, so after a stop `get` and `scan` there miss no more than that.
* **The node keeps all writes in one file and never makes it small** for now. Nodes that are behind get what they miss from there.
* **The number of nodes in a group can't be changed** for now.
