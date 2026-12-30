# 9. Backup

What the user wrote:

> I want a copy of a store that I can take to another disk. `minikv <dir> backup <folder>` makes it. The copy is a store of its own: it holds exactly what was in the first one at that moment, and every command works on it. If something goes wrong on the way, I must never take a half copy for a good one. It never overwrites anything that is already there. It prints `ok N`, where N is the last write in the copy. For example, after ten writes, `minikv mydir backup /mnt/usb/monday` prints `ok 10`, and `minikv /mnt/usb/monday get k3` prints what mydir has.
