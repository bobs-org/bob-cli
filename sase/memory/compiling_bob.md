---
type: reference
parent: AGENTS.md
description:
  Read before building or checking `bob_cli`. Do not compile on the 8 GB MacBook
  (`hypnos`), even over SSH. Use the installed `bob` or build on athena or apollo (16 GB
  or more recommended).
---

# Compiling Bob

On `hypnos`, use the installed `bob` unless Bryan explicitly asks to compile there.
The 8 GB MacBook can swap heavily and builds can time out. Run `cargo build`,
`cargo test`, `cargo clippy` and `sase tool run check` on athena or apollo.

Plan for at least 16 GB of RAM. On a 16 GB machine, run one heavy compile at a time.
In Linux CI, a single `rustc` peaked around 9 GiB for `bob` or Clippy and 13 GiB for
the library tests. One process can exceed 8 GB even with `-j1`.

On the Mac, `just install` and `just install-all` normally download a CI build. They
can compile locally if build inputs have local changes or no CI build covers the
checkout. See [[decisions/mac-bob-comes-from-ci-builds]].
