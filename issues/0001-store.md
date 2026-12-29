# 1. The store

What the user wrote:

> I need a small program that keeps keys and values on my disk: put, get, delete, list them, and read many changes from a file. It's for my own scripts. When it says `ok`, the data has to be there, also if the program is killed or the power goes a moment later. If a file is damaged, tell me. Never give me a wrong answer as if nothing had happened. `compact` makes the files small again after many changes. A hundred thousand keys should be no problem.
>
> For example, `minikv shop put milk 2` prints `ok 1`, then `minikv shop get milk` prints `2`. The exact commands are in `INTERFACE.md`.
