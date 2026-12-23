---
type: core
parent: AGENTS.md
---

# Gotchas

bob-cli ships only through the scheduled release train: at most one version per New
York day after full CI on the exact SHA, with no release PR. Never edit `Cargo.toml`
versions or `CHANGELOG.md`; mark CLI or JSON contract breaks with `!`. See
[[decisions/bob-cli-releases-ride-a-daily-train]].

Run checks through `sase tool run check`, never a home-made parallel script: only that
tool counts against the host's limit on checks running at once.

Put large scratch under `$TMPDIR`, not `/tmp`: athena's `/tmp` lives in memory.
