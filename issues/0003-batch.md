# 3. All or nothing

What the user wrote:

> Sometimes several changes belong together, for example when I move a customer from one list to another. `minikv <dir> batch` reads them from stdin, one on each line, written like the lines for `load` (but not `compact`), and makes all of them at once. Whatever goes wrong, a crash too, afterwards either all of them are there or none. When they are safe it prints one line, `ok N`. If something is wrong with one of the lines, nothing is changed. For example, `printf 'del old:7\nput new:7 anna\n' | minikv mydir batch` moves customer 7, and nobody ever finds them in both lists or in none.

`INTERFACE.md` has a new version with this in it.
