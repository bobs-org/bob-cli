---
keyword: Obsidian Snippets Use Warm Snipstop Snapshots
scope: project
aliases:
  - warm snipstop snapshot
  - scope obsidian snapshot
  - prec high snippets
  - obsidian tab boundary
summary: Obsidian expands snippets only from a warm strict-validated --scope obsidian snapshot at Prec.high below bob-ledger-tools, with no keystroke subprocesses and last-good retention on reload failure.
---

*Accepted · project*

**Applies to.** bob-plugins `bob-snippets`, bob-cli (`snipstop` CLI contract).

**Claim.** Obsidian snippet expansion reads only a warm, strict-validated
UTF-16 JSON snapshot of `--scope obsidian` (`snipstop check --strict`
gating `snipstop export --format json --offsets utf16`). No keystroke spawns
a subprocess, parses YAML, resolves `#[call]` graphs, or scans the vault:
direct `Tab` is a synchronous sub-10 µs lookup over the immutable snapshot.
Direct `Tab` is claimed at CodeMirror `Prec.high`, strictly below
`bob-ledger-tools` at `Prec.highest`, so lone `-` keeps ledger ownership
while attached `word--` expands to `—`. A failed reload retains the
last-good snapshot (marked stale) and falls back to the built-in `--` entry
on a missing CLI, never an empty catalog.

**Why.** A half-saved `snippets.yml` edit must never break `Tab`
mid-sentence, so the last-good snapshot stays live and only a clean
strict-check plus export replaces it. Isolated `-` and attached `word--`
have zero parser overlap, so both expand on direct `Tab` without a denylist
carve-out. Shipping the catalog out-of-process keeps Obsidian free of YAML
1.2 parsing and the `snipstop` template compiler. Rejected alternatives:

- **Parsing `snippets.yml` in Obsidian** — a second implementation of the
  snippet grammar beside `snipstop`.
- **Clearing the catalog on reload error** — mid-sentence `Tab` goes native
  until the user fixes the file and reloads by hand.
- **Deny-listing `--` (ledger_only)** — pushes the most common em-dash path
  into the Picker for no coexistence gain.

**Cost.** Every catalog change lands in `snipstop` first and reaches
Obsidian only through a clean strict check plus export; the fallback `--`
entry is the only snippet knowledge compiled into the plugin.

**Reopens when.** Obsidian needs a snippet source `snipstop` cannot export,
or measured `Tab` latency breaks the keystroke budget despite the warm
snapshot. Even then exactly one semantic implementation remains: reopening
changes the transport, never adds a second grammar.

Evidence: `plan:202612/bob_snippets_obsidian.md`; epic `bob-cli-114`;
`plugins/bob-snippets/src/050-store.js` (paired check plus export, 5 s /
4 MiB bounds, single-flight refresh); `060-cm6-extension.js` (`Prec.high`
keymap, `O(1)` idle `StateField.update`).

[[decisions:mac-capture-is-a-thin-client]]

[[decisions:capture-keystrokes-have-latency-budgets]]
