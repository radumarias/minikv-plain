# 1. The store

What the user wrote:

> I need a small program that keeps keys and values on my disk: put, get, delete, list them, and read many changes from a file. It's for my own scripts. When it says `ok`, the data has to be there, also if the program is killed or the power goes a moment later. If a file is damaged, tell me. Never give me a wrong answer as if nothing had happened. `compact` makes the files small again after many changes. A hundred thousand keys should be no problem.
>
> For example, `minikv shop put milk 2` prints `ok 1`, then `minikv shop get milk` prints `2`. The exact commands are in `INTERFACE.md`.

## Defaults chosen where the request leaves it open

* **What counts as damage:** each command checks the whole store first. Any doubt about something that got its `ok` is exit code 3, with no answer and no change. What an interrupted write left behind, without an `ok`, is not damage and is dropped quietly.
* **No repair command.** The message says what is wrong and where.
* **A missing folder, or one without a store, is an empty store** for `get` and `scan`. A store whose file is gone is damaged.
* **`load` stops at the first wrong line.** The lines before it count. A last line without a line break is carried out. An empty line is a wrong line.
* **`load` syncs the lines that have already arrived together**, before it prints their `ok`s and before it waits for more.
* **At the same time:** writers wait for each other. `scan` and a waiting `load` don't hold up anyone.
* **`compact` only runs when asked.** It keeps the access rights of the file.
* **Sizes out of range**, also for `get`, are a wrongly typed command: exit code 2.
* **Output that can't be written** is exit code 3. A write that was made stays made.
