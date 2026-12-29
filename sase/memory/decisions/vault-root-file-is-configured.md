---
keyword: Vault Root File Is Configured
aliases:
  - vault.root_file
  - configured vault root file
  - vault root named life
summary:
  "The vault root is the exact top-level `<root_file>.md` named by `vault.root_file`
  (default `root`; Bryan's is `life`), while role words in JSON, codes, and config
  stay `root`."
metadata:
  status: accepted
  decided: 2026-12-29
---

**Applies to.** bob-cli (vault root identity, areas, albums, periods, capture,
props, bank, completion, snapshots, theme hues, host-currency probes),
bob-plugins (`bob-ledger-tools`, `bob-navigation-hotkeys`), Bob Mac Capture
(renders Bob's routes, previews, and capture refusals unchanged under
[[decisions:mac-capture-is-a-thin-client]]), chezmoi
(`home/dot_config/bob/config.yml`), and the Bob vault.

**Claim.** The vault root is the exact top-level note `<root_file>.md` named by
`vault.root_file` in Bob's config (`BOB_CONFIG_FILE`, then
`XDG_CONFIG_HOME/bob/config.yml`, then `~/.config/bob/config.yml`), defaulting
to `root` when unset; Bryan's is `life` (`life.md`). Valid values match
`^[a-z0-9_][a-z0-9_-]*$` with at least one letter and exclude reserved names
(`area`, `project`, `type`, `bank`, `dash`, `all_time`, `inbox`, `mac_inbox`,
`gmail_inbox`, `gkeep_inbox`, `meet_inbox`). Identity stays an exact top-level
path after `\` and `./` normalization — never matching a nested namesake — and
the note stays untyped, parentless, and taskless, refusing `@<root_file>`
captures (`root_holds_no_tasks`) while treating an old name like `@root` as an
ordinary route after a switch. Role words in JSON, error/diagnostic codes, and
config stay `root` (`note_kind: root`, `root_holds_no_tasks`,
`area_root_missing`, `parent_kind: root`, `root_album: true`,
`walk_by_origin: root_default`, `links.parent.id: root`, `cabinets.root`,
`data-album-slice="root"`, `root: true` and its `ROOT` pill, **Open vault
root**, and the glossary terms [[glossary:root-card]] and
[[glossary:root-album]]). UI surfaces that echo the file stem follow the
configured name (the Root Card's uppercase stem kicker `LIFE`, `🌳 LIFE`
root-album slice badges, `[[life|↑ life]]`, and navigation notices); the Root
Card's top-level areas row becomes **AREAS** under every name; "vault root"
stays the role phrase in docs, help, and errors. Three caches (`pomodoro_themes`
area hue defaults, `reconcile-facts`, and `snapshot-facts`) key on the
configured stem.

**Why.** "Root" has a precise, consistent meaning elsewhere in Bob — a
[[glossary:root-note]] (an area, or a project that reports for itself),
[[glossary:root-parent]], `root: true`, `[root:: NOTE]`, the `@5` `root`
[[glossary:route-scope]], and the `ROOT` pill — and `root.md` was none of
those, pointing at the wrong concept every day. `life` names what the note
holds (ten of its 13 direct children are life areas and root albums,
`dev › life` reads naturally, and docs already call areas "life areas") and
eliminates the vault collision with `_generated/tag_pages/topic/root.md`.
Reading the name from config instead of compiling `life.md` in avoids another
multi-repo code migration after `org.md` → `root.md` four weeks earlier.
Rejected alternatives:

- **Hard-code `life.md` in code.** Forces another multi-repo code migration on
  any future rename and breaks vaults that keep the `root.md` default.
- **Keep `root.md` and improve docs.** Leaves the misleading filename Bryan
  sees every day and the collision with `_generated/tag_pages/topic/root.md`.
- **Use `home.md`, `bob.md`, or `dash.md`.** Already have other jobs.
- **Use `top.md` or `index.md`.** Describe position only and say nothing about
  content.
- **Name the key `vault_root` or `root_note`.** `vault_root` reads as the vault
  directory ("Bob vault root" in help), and `root_note` repeats the confusion
  with [[glossary:root-note]].
- **Keep the Root Card's `LIFE` row name.** Produces a `LIFE` card with a
  `LIFE` row; renaming the row to `AREAS` avoids ambiguity under every name.
- **Rename role words in JSON, codes, or config to `life`.** Breaks contracts
  and couples the domain model to one vault's filename choice.

**Cost.** Every host must carry the same `vault.root_file` value (host mismatch
breaks area checks and root-album default walks until all hosts agree), and the
name is read once per `bob` process and once per Obsidian load (changing config
requires reloading Obsidian). Future moves still need coordinated link/template
updates and a synchronized host switch. Mobile Obsidian cannot read
`config.yml` and falls back to `root`.

**Reopens when.** One host serves two vaults that need different names.

**Evidence.** `plan:202612/vault_root_named_life.md` (epic `bob-cli-19o.1`,
sponsoring task `bob-cli-19o`); bob-cli `adea15469`
(`feat(vault): let config name the vault root note`, phase `bob-cli-19o.1.1`);
bob-plugins `f1a5ad71`
(`feat(vault-root): read vault.root_file from config and relabel Root Card`,
`bob-ledger-tools` 1.231.0 and `bob-navigation-hotkeys` 2.148.0, marker
`bob-vault-root-file-v1`, phase `bob-cli-19o.1.2`); chezmoi `370c177a`
(`feat(bob): configure vault.root_file as life`); Bob vault `d4a7826b9b`
(renaming `root.md` → `life.md` and retargeting links and templates, verified
across `apollo`, `athena`, and `mac` in phase `bob-cli-19o.1.3`).

Supersedes in part [[decisions:vault-root-is-path-canonical]],
[[decisions:areas-hang-from-the-vault-root]],
[[decisions:root-albums-hang-from-vault-root]], and
[[decisions:route-scopes-cover-task-homes]]. See [[glossary:root-card]],
[[glossary:root-note]], and [[glossary:root-album]].
