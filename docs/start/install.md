---
title: "Install Bob"
description: "Check out bob-cli, install with just, and verify the binary."
search:
  boost: 2
---

# Install Bob

You need Git, Rust managed by `rustup`, and `just` installed.
The steps below install from a checkout and confirm the binary answers.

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

`just install` puts `bob` and its companion binaries into
`${CARGO_INSTALL_ROOT:-${CARGO_HOME:-~/.cargo}}`, overriding cargo's
`install.root` so the recipe refreshes the binary it installed. It then installs
shell completion.

### On an Apple silicon Mac

The recipe downloads a build that GitHub Actions already made from `master`,
because compiling Bob needs about 9 GB of memory. It takes the newest
[Mac build](../reference/releases.md#mac-builds) that contains no commit your
checkout lacks, and checks its SHA-256 before it replaces anything:

```text { .no-copy title="Output" }
  ✓ CI build 0.10.0+141.gd68ca21 · 32 MB · 9s
  – 2 newer commits are missing · Mac build running (started 9m ago)
```

The second line appears when your checkout has changes that no build contains yet.
Run `just install` again once the build finishes. A `⚠` there means no build is
on its way.

The recipe still compiles, and says why, when files that go into `bob` have
changes or commits that are not on `origin/master`, or when no Mac build covers
the checkout. It also compiles without Python 3.9 or newer.

| Variable | Effect |
| --- | --- |
| `BOB_INSTALL_FROM=source` | Compile here. |
| `BOB_INSTALL_FROM=ci` | Ask for a Mac build by name. Any other computer exits 2. |

If the download fails or does not pass its checks, `just install` exits 1 and
leaves the installed `bob` alone. Run it again when the network is back, or
compile instead:

<!-- tutorial-test: skip install writes outside the tutorial sandbox -->
```bash
BOB_INSTALL_FROM=source just install
```

### Everywhere else

`just install` builds with Cargo, using the `local-install` Cargo profile: release optimizations plus
incremental compilation, so later reinstalls from the same checkout recompile only
what changed. The first install, or the first after the build directory is
cleaned, is still a full build.

An interrupted compile can leave files that fail to link on every retry. When
`just install` cannot confirm that the last build finished, it says so and
compiles Bob's two crates from scratch. That includes the first run with an
existing build directory that holds no record of a finished install. Third-party
dependencies stay compiled:

```text { .no-copy title="Output" }
  – can't confirm the last build finished; compiling bob from scratch
```

For its build, `just install` ignores any configured `rustc-wrapper` (for example sccache).
`BOB_INSTALL_PROFILE=release` installs with the plain release profile instead,
and always compiles.
When run in a terminal, the build shows a live status line with its activity
and elapsed time. It shows an ETA only after this host has enough comparable
build history. Build output goes to a log, whose path is printed if the build
fails. Set `BOB_INSTALL_VERBOSE=1` to stream raw Cargo output and turn off the
live status line; this is useful when diagnosing a build.

### Existing installs and PATH

Before it installs, `just install` removes a path or Git install registered as
`bob-cli`. If `bob-cli` came from a registry, the recipe stops because that is
another project. It never replaces a `bob` that it did not install. Ensure that
`bin` directory is on `PATH`:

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
