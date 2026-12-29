---
origin: requested
scope: project
keyword: Vault Root Is Path Canonical
aliases:
  - vault root is path-canonical
  - root.md is not an area
summary:
  "The untyped, parentless, taskless root.md hub is identified by its exact
  path, with one Root Card owner, and @root refuses tasks."
metadata:
  status: superseded-in-part
  decided: 2026-12-02
  superseded_by: decisions:vault-root-file-is-configured
---

**Applies to.** bob-cli, bob-plugins, and the Bob vault. Bob Mac Capture
renders Bob's capture refusal unchanged under its thin-client contract.

**Claim.** `root.md` is the vault's one untyped, parentless, taskless
terminus, identified by its exact vault-relative path after `\` and `./`
normalization. Nested `*/root.md` never matches. The hub has one owner, the
[[glossary:root-card]], gated by `props_v1`, with no Area Settings or task
semantics. A stray `type:` never hands the note to another species. `@root`
refuses task captures.

**Why.** The vault already has a path-canonical hub in `bank.md`
([[decisions:bank-hub-is-path-canonical-never-area]]). A `root` type or the
Area type would give one note two owners and import graph, settings, and
task behavior the terminus does not need. `bob.md`, `home.md`, and
`dash.md` are other notes with other jobs. `=X` jumpers and a star topology
are zorg fossils. A persistent `org.md` stub or symlink keeps two roots.
Vault-wide rollup cabinets turn the hub into a dashboard; `dash.md` owns
operations.

Rejected alternatives:

- **A `root` type.** Adds a taxonomy for an identity already fixed by path.
- **The Area type.** Two title, foot, and frontmatter owners, plus Area
  graph and task semantics.
- **`bob.md`, `home.md`, or `dash.md` as the root.** Those notes already
  have other jobs.
- **`=X` jumpers.** Zorg navigation, not a card.
- **Star topology.** Every note would parent at the root and lose the
  area/project tree.
- **A persistent `org.md` stub or symlink.** Two roots, and the converter
  can recreate the old file.
- **Vault-wide rollup cabinets.** Duplicates `dash.md`.

**Cost.** "root" is overloaded (`root.md`, [[glossary:root-parent]],
`root: true`, `[root::]`), and `@root` refuses.

**Reopens when.** a second vault exists, or the root must become
configurable.

**Evidence.** The consolidated research is
`research:202612/root_card/root_card.md`; the approved plan is
`plan:202612/vault_root_card.md`. bob-plugins phase `bob-cli-t6.2` lands
the path-canonical Root Card.

See [[glossary:root-card]], [[glossary:property-card]], and
[[decisions:bank-hub-is-path-canonical-never-area]].

Superseded in part: the vault root's exact path and refused capture route are
no longer hard-coded to `root.md` and `@root`; `vault.root_file` names the
top-level file (default `root`, Bryan's `life`) and its refused `@<root_file>`
route, while identity stays path-canonical, untyped, parentless, and taskless.
See [[decisions:vault-root-file-is-configured]].
