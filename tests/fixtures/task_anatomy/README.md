# Task anatomy vectors

`vectors.json` is the single source of truth for the task-anatomy role model
in bob-cli (`src/native/task_anatomy.rs`, contract `docs/task-anatomy.md`).
Its cases are `TA1`–`TA47`, covering:

- every role in the anatomy table (`subtask`, `req`, `sase-block`,
  `drawer`, `answer`, `note`, `checklist`, `link` kinds, `wire`, `warning` kinds,
  `log-header` kinds, `log-entry`);
- the screenshot task (`TA1`);
- a zero-req task with loose notes interleaved with drawers;
- a req-owning task with a drifted top-level note;
- a nested `#task` with its own children;
- a dropped req's Cancel Log with nested entries;
- REOPEN LOG;
- legacy emoji-less and Title Case log headers;
- a malformed log header (no bold);
- all six link kinds plus the legacy `LINKS TO` and `BACKLINKS` spellings;
- a wire, a split stub, a cross-note stub, a non-mail link-only bullet;
- a checklist under a note and inside a drawer;
- an ordered list under a note;
- a fence and a quote under a task;
- a direct `sase` fence between managed links and reqs (`TA25`), its bullet
  equivalent (`TA26`), duplicate blocks (`TA27`), an unclosed block
  quarantining decoys (`TA28`), an inert depth-two example (`TA29`), and a
  block among every neighboring zone (`TA30`), an empty named-machine
  fence (`TA31`), extra info after `sase` still a candidate (`TA32`), and
  other-language extra info staying inert (`TA33`);
- an answer with details after the Cancel Log (`TA34`), its accepted
  spellings (`TA35`), the same text deeper in the block (`TA36`), near
  misses (`TA37`), a second answer (`TA38`), a nested task's own answer
  (`TA39`), and a checkbox and a fenced example beneath one (`TA40`);
- Bob's three warning rows with a detail (`TA41`), the same text deeper in the
  block and in a fence (`TA42`), a nested task's own warning (`TA43`), and
  near misses (`TA44`);
- an Agent Log entry with details and an inert logged `sase` block (`TA45`),
  the same beside the task's own block (`TA46`), and its header's spellings
  and near misses (`TA47`);
- a `^prj` note with a `## Notes` section;
- an Event Task with description bullets;
- nested log rows;
- done and cancelled owners;
- CRLF;
- `__Title__`, ALL-CAPS prose, and a bold bullet deeper than a direct child;
- children of a managed link line and of a wire;
- mixed tab and space indentation;
- frontmatter.

Bob-cli owns this file; the Obsidian twins copy it byte for byte. A behavior
change edits the contract and this fixture together.

## Shape

- `schema_version`: currently `1`.
- `contract`: the contract page this file pins.
- `cases[]`: `id`, `title`, `source_lines` (joined with `\n` plus a trailing
  newline), and `expect`. Optional `eol: "crlf"` joins with `\r\n`. Optional
  `global_filter` (default `#task`) and `gmail_folder` (default `mail`).
- `expect.rows[]` (document order): `line`, `owner` (both 1-based),
  `owner_state` (`open`, `done`, `cancelled`), `role`, `kind` (or `null`),
  `origin` (or `null`), `depth` (1 for a direct child of the owner).
