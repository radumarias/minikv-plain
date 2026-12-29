# minikv

A small program that keeps keys and values on disk. `INTERFACE.md` says how it is used, and `issues/` holds what the user wrote, one file for each request.

* Rust, edition 2021, Linux. `cargo build --release` in the top folder makes `target/release/minikv`. The program itself uses only the standard library.
* The tests may use the crates `proptest`, `tempfile` and `rand`. Nothing else gets installed, unless this file names it further down.
* `scripts/check.sh` runs everything that has to be green, and writes down how long it took.
* Commits are small and say what changes.

# How work is done here

Work the way you normally would on a small Rust project of your own: read the request, build it, write the tests that you think it needs, look over your own work, and write a short README for the user. Choose sensible defaults where the request leaves something open, and name them in the issue.
