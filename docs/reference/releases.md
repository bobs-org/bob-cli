---
title: Releases and versions
description: Where Bob versions appear, how 0.x numbering works, and how to check the CLI you have installed.
---

# Releases and versions

This page records how Bob versions are published and how they relate to the
`bob` binary, Mac Capture, and the Obsidian plugins. Install a named version
with [Install a specific Bob release](../guides/install-a-tagged-release.md).

## Where releases appear

| Surface | What it shows |
| --- | --- |
| [GitHub Releases](https://github.com/bobs-org/bob-cli/releases) | Version notes and, when the train ships them, prebuilt archives |
| [`mac-builds`](https://github.com/bobs-org/bob-cli/releases/tag/mac-builds) prerelease | Per-commit [Mac builds](#mac-builds), which are not versions |
| Git tags | CLI: `vX.Y.Z`; embedded assets: `bob-obsidian-assets-vA.B.C`, on [bobs-org/bob-cli](https://github.com/bobs-org/bob-cli) |
| Changelogs | CLI: root `CHANGELOG.md`; assets: `crates/bob-obsidian-assets/CHANGELOG.md`, maintained by the release train |
| crates.io | The train is configured for Git-only releases. Install from Git or a GitHub Release |

The Cargo package name is `bob-obsidian`. The installed binaries keep their
names: `bob`, `bob_pomodoro`, `bob_notify`, and `tmux_bob_pomodoro`.
`cargo install bob-cli` installs an unrelated project.

`bob-obsidian-assets` supplies the fonts and vendor bundles embedded in
those binaries. It versions independently, installs no command, and needs
no separate installation. Assets tags do not create a GitHub Release or
trigger prebuilt CLI archives.

## Cadence

The release train ships at most one CLI version per America/New_York calendar
day, and only when a user-visible change landed since the last tag.
`feat`, `fix`, `perf`, and `revert` commits count. `docs`, `chore`,
`refactor`, `test`, `ci`, `style`, and `build` commits do not ship a
version on their own unless marked breaking with `!`. A day with no
qualifying commit produces no release. The train can update either package
or both; an assets-only tag does not consume the day's CLI release slot.

The train is in rehearsal: it creates tags and GitHub Releases. It does
not publish to crates.io yet.

## Version numbers

Bob is on 0.x. On that series:

| Change since the last release | Version |
| --- | --- |
| `feat`, `fix`, `perf`, or `revert` | Patch, for example 0.2.0 → 0.2.1 |
| A Conventional Commit with `!` | Minor, for example 0.2.1 → 0.3.0 |
| `docs`, `chore`, `refactor`, `test`, `ci`, `style`, or `build` only, without `!` | No release |

A `!` marker is the product contract break for CLI flags, CLI output, and
JSON consumers. The Rust library in this repository is an internal seam,
not a public API. CLI and JSON fields grow additively until a `!` commit
says otherwise.

## Check your version

```bash
bob --version
```

`bob --version` is a display string. The part before `+` is the release to
compare with GitHub Releases. The suffix names the commit this binary was
built from:

| Build | `bob --version` |
| --- | --- |
| Clean tagged release | `bob 0.8.0` |
| Clean commit past the tag | `bob 0.8.0+130.g9b60a31` |
| Uncommitted changes | `bob 0.8.0+130.g9b60a31.dirty` |
| Commit count unknown | `bob 0.8.0+g9b60a31` |
| Not built by `just install` (`cargo install --git`, plain `cargo build`), or no Git checkout | `bob 0.8.0+unstamped` |

A Git checkout of `master` can contain changes that have not reached a
tagged release. The daily schedule does not guarantee a release: the train
must pass its guard and CI.

## Companion tools

Mac Capture and the Obsidian plugins track bob-cli `HEAD`. They call `bob`
and consume its JSON; they do not parse capture grammar themselves. The JSON
contract grows additively, so a companion built against an older schema
keeps working when new fields appear. A `!` commit is the signal that a
CLI or JSON consumer must change.

Pinning `bob` to a GitHub Release while the plugins and Mac Capture follow
`HEAD` is the usual split. Hosts that track `HEAD` for every component use
each repository's current source and can sit ahead of the latest CLI tag.

## Prebuilt archives

Each GitHub Release can attach archives for:

| Platform | Target | Archive |
| --- | --- | --- |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `bob-x86_64-unknown-linux-gnu.tar.gz` |
| macOS arm64 | `aarch64-apple-darwin` | `bob-aarch64-apple-darwin.tar.gz` |

Each archive contains `bob`, `bob_pomodoro`, `bob_notify`, and
`tmux_bob_pomodoro`. The package also declares cargo-binstall metadata for
those URLs; `cargo binstall bob-obsidian` resolves them after the crate is
on crates.io. Until then, download the archive from the GitHub Release or
install from Git. See
[Install a specific Bob release](../guides/install-a-tagged-release.md).

## Mac builds

The `mac-builds` prerelease holds builds of `master` for Apple silicon Macs, so
that `just install` can
[download `bob`](../start/install.md#on-an-apple-silicon-mac) instead of
compiling it.

These builds are not versions. Publishing one creates no `vX.Y.Z` tag or changelog
entry, never becomes the latest release, and does not use up the day's release slot.
To install a version, use its own GitHub Release.

| Property | Value |
| --- | --- |
| Asset name | `bob-<full commit SHA>-aarch64-apple-darwin.tar.xz` |
| Contents | `bob`, `bob_pomodoro`, `bob_notify`, and `tmux_bob_pomodoro` |
| Built when | A `master` commit changes the files that go into `bob` |
| Kept | The newest 30 |
| `bob --version` | The same commit stamp that a local build prints |

[bob-cli CI](../develop/ci.md#mac-builds) describes the workflow.

## Related

- [Install a specific Bob release](../guides/install-a-tagged-release.md)
- [Install Bob](../start/install.md)
- [JSON outputs](json-outputs.md)
- [Requirements and compatibility](compatibility.md)
- [How the release train works](../develop/releases/how-the-release-train-works.md)
- [Release train reference](../develop/releases/reference.md)
