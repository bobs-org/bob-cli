---
title: "Install Bob"
description: "Check out bob-cli, install with just, and verify the binary."
search:
  boost: 2
---

# Install Bob

You need Git, Rust managed by `rustup`, and `just` installed.
The steps below install from source and confirm the binary answers.

## 1. Check out the source

<!-- tutorial-test: skip network clone needs a remote and user credentials -->
```bash
git clone https://github.com/bobs-org/bob-cli.git
cd bob-cli
```

Use the public checkout above. Keep it; the tutorial and verification steps
run from its root.

## 2. Install the toolchain

<!-- tutorial-test: skip toolchain install changes the host and needs network -->
```bash
rustup toolchain install
cargo --version
rustc --version
just --version
```

Run these commands from the checkout root so `rustup toolchain install` uses
the toolchain selected by `rust-toolchain.toml`. See
[Requirements and compatibility](../reference/compatibility.md) for the full
matrix rather than a version pinned here.

## 3. Install Bob

<!-- tutorial-test: skip install writes outside the tutorial sandbox -->
```bash
just install
```

`just install` builds with Cargo and installs `bob` plus shell completion
into `${CARGO_INSTALL_ROOT:-${CARGO_HOME:-~/.cargo}}`, overriding cargo's
`install.root` so the recipe refreshes the binary it installed.
It builds with the `local-install` Cargo profile: release optimizations plus
incremental compilation, so later reinstalls from the same checkout recompile only
what changed. The first install after this change, or after the build directory is
cleaned, is still a full build.
For that build it ignores any configured `rustc-wrapper` (for example sccache).
`BOB_INSTALL_PROFILE=release` installs with the plain release profile instead.
When run in a terminal, the build shows a live status line with its activity
and elapsed time. It shows an ETA only after this host has enough comparable
build history. Build output goes to a log, whose path is printed if the build
fails. Set `BOB_INSTALL_VERBOSE=1` to stream raw Cargo output and turn off the
live status line; this is useful when diagnosing a build.
Before it installs, `just install` removes a path or Git install registered as
`bob-cli`. If `bob-cli` came from a registry, the recipe stops because that is
another project. The recipe does not use `--force`. Ensure that `bin` directory
is on `PATH`:

<!-- tutorial-test: skip PATH export edits the reader shell profile -->
```bash
export PATH="$HOME/.cargo/bin:$PATH"
```

## 4. Verify the install

```bash
bob --version
```

```text { .no-copy title="Output" }
bob 0.8.0+130.g9b60a31
```

`just install` stamps the built commit into the version, so the exact string
changes over time; the check passes when the command prints a version and
exits 0. [Check your version](../reference/releases.md#check-your-version)
explains each form. For command help, run `bob --help`.
`just install` also runs `bob completion install`, which never edits your
rc files. Inspect the state with `bob completion` (same as
`bob completion status`). See [shell completion](../completion.md) for the
full contract.

## Install from Git

Without a local checkout, install Bob from its Git repository:

<!-- tutorial-test: skip network install needs a remote and writes outside the sandbox -->
```bash
cargo install --git https://github.com/bobs-org/bob-cli.git --locked bob-obsidian && bob completion install
```

To install the CLI, plugins, and (on macOS) Mac Capture from sibling
checkouts, use [Install everything with one command](../guides/install-everything.md).

## Next

- [Your first Bob day](first-bob-day.md) — capture and plan in a demo vault
- [Install everything with one command](../guides/install-everything.md) — plugins and Mac Capture
- [Install a specific Bob release](../guides/install-a-tagged-release.md) — pin a Git tag or a prebuilt archive
- [Requirements and compatibility](../reference/compatibility.md) — supported platforms and floors
