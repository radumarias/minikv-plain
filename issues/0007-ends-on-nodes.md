# 7. Keys that end, on nodes too

What the user wrote:

> With a single store I can write `put session anna ttl 1800`, and the key ends by itself after 1800 seconds. A running node answers `error` to that line. From now on a node should take it, with the same meaning. It doesn't matter whether a node was restarted or another one does the work by then: the key ends when it should, for everybody. The clocks of my computers are never exactly the same, and still the nodes must never tell me different things. And `swap` goes along with it: a key that has ended is not there any more. For example, after `put lock anna ttl 30`, `swap lock anna bert` gives `ok` within the 30 seconds and `no` afterwards, whichever node I ask.
