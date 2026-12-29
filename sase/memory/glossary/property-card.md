---
keyword: Property Card
aliases:
  - card family
---

The shared family of title-slot album, record, day, period, [[area-card]],
[[project-card]], [[bank-card]], [[root-card]], [[notebook-card]], [[prose-card]],
[[ref-card]], and [[track-card]] views,
built on the bob-ledger-tools kit.
Track Cards gate on `props_v1`, and `album_tracks_v1` only patches report-derived
state; every key is read-only, and `=` opens the album Schema Card.
The kit owns `.bob-property-card` chrome, the `=` species-editor dispatcher,
row and whole-frontmatter ownership, mount lifecycle, and title block. Album,
record, and temporal cards use `props_v1`; Area and Project settings require
`props_contract_v1` on top of `props_v1`. Notebook and Prose Cards gate on
`props_v1` alone and register their `=` editors as dispatcher extensions. The
Ref Card also gates on `props_v1` alone; its `=` extension opens the Reference
editor under `props_ref_contract_v1`, else focus-or-add on `title`. The
path-canonical `bank.md` hub is
untyped and taskless; its one Bank Card uses `props_v1` and never has Area
semantics. The path-canonical vault root (see [[root-card]]) is untyped and taskless;
its one Root Card gates on `props_v1`, and `=` focuses `summary`. The foot is the Properties [[cabinet]]: `created` and every
top-level key. In Live Preview Vim normal mode, `-` always arms the cabinet
pick; `-0` toggles Properties, `-1` through `-9` toggle numbered cabinets
above it, and `--` takes one step through the stack. It closes open Properties
first; otherwise it opens the lowest closed cabinet, closes the highest open
one, or follows the remembered up/down heading for a mixed stack. A card
without numbered cabinets uses its details fold as the one rung; with no rung,
`--` toggles Properties. Bare `_` is Vim's first-non-blank motion. `=` opens the species editor,
and `+` opens the generic Property Editor in Live Preview Vim normal mode.
Every card owns one visible title: its species tile and kicker name it; hue
does not. The inline title and recognized H1/nav lines hide at render time,
except on the Prose Card, which hides only the inline title because its body
headings are sections; a Live Preview cursor or selection reveals raw Markdown.
Like the other title-owning cards, the Ref Card hides a matching first H1. Title ownership is
distinct from row and whole-frontmatter ownership. "Card" means the panel;
"card editor" means what `=` opens. Painting reads cached metadata and
confirmed source, never spawns bob or writes the vault. Uncertain evidence
restores native Properties and the existing per-row fallback; failed mounts,
Source, denied contexts, and unload do the same. Add file property opens Add
mode on owned notes; the File Properties sidebar stays native. See
`docs/reference/plugins/area-and-project-cards.md`,
`docs/develop/plugins/architecture.md`, and
`docs/reference/plugins/property-editor.md`.
