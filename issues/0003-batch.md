# 3. All or nothing

What the user wrote:

> Sometimes several changes belong together, for example when I move a customer from one list to another. `minikv <dir> batch` reads them from stdin, one on each line, written like the lines for `load` (but not `compact`), and makes all of them at once. Whatever goes wrong, a crash too, afterwards either all of them are there or none. When they are safe it prints one line, `ok N`. If something is wrong with one of the lines, nothing is changed. For example, `printf 'del old:7\nput new:7 anna\n' | minikv mydir batch` moves customer 7, and nobody ever finds them in both lists or in none.

`INTERFACE.md` has a new version with this in it.

## Defaults chosen where the request leaves it open

* **The input is read to its end first.** Until then the store isn't touched or locked. An input that can't be read is exit code 3, and nothing is changed.
* **Each line gets its own number**, and N is the last one.
* **The lines count in their order**, so a key can come more than once.
* **An empty batch** changes nothing and prints the present number. Like `compact`, it makes the store if there is none.
* **A last line without a line break counts**, as with `load`.
* **`compact` in a batch** is a wrong line.
* **At most 100,000,000 bytes**, because the batch is kept in memory. The number of lines has no limit of its own.
* **Times in one batch start at the same moment**, so keys with the same `ttl` are gone together.
* **In the file, a batch is marked as one.** So half a batch isn't even taken for a whole one if the power goes during the write and the file is damaged afterwards. That is exit code 3. An earlier version refuses a store with such marks.
