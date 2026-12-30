# 8. Repair

What the user wrote:

> When a store is damaged, every command refuses to work, and I'm stuck. I want `minikv <dir> repair`. It keeps every write up to the first one that can't be read any more, and after that the store works again. It prints `ok N`, where N is the last write that it kept. It must never destroy anything: the damaged files stay in the folder, under other names. On a store that is fine it changes nothing and prints `ok` with the last number too. For example, ten writes, and then the seventh gets damaged on the disk: `repair` prints `ok 6`, and `get` and `put` work again.
