# 9. Backup

What the user wrote:

> I want a copy of a store that I can take to another disk. `minikv <dir> backup <folder>` makes it. The copy is a store of its own: it holds exactly what was in the first one at that moment, and every command works on it. If something goes wrong on the way, I must never take a half copy for a good one. It never overwrites anything that is already there. It prints `ok N`, where N is the last write in the copy. For example, after ten writes, `minikv mydir backup /mnt/usb/monday` prints `ok 10`, and `minikv /mnt/usb/monday get k3` prints what mydir has.

`INTERFACE.md` has a new version with this in it.

## Defaults chosen where the request leaves it open

* **The copy is made beside its place**, as `FOLDER.part-1`, and gets its name when all of it is on the disk. After a kill that folder can stay behind. It isn't cleaned up by itself, because it could belong to a `backup` that still runs, but it is in nobody's way.
* **What is refused with exit code 3:** a FOLDER that is there already, also an empty one, a file or a link. A place that isn't there, because it could be a disk that isn't plugged in. An empty FOLDER as a word is a wrong command, exit code 2.
* **A folder without a store in it** is one that isn't there: exit code 3, other than with `scan`.
* **The copy has the same history as the store**, not only the newest values. So it is as large, and `repair` can do as much with it.
* **From a node that is stopped**, the copy has the numbers of the group, and holds only the newest values. Which keys have ended goes by the clock of that computer, as with `scan`.
* **Access rights** are taken along, for the folder and the file. Whoever makes the copy can write to it, also if the store itself can only be read.
