---
origin: requested
scope: project
keyword: Area Card
---

A [[property-card]] home card for a note typed `[[area]]`. Its AREA tile and
kicker name the species; the title comes from the eligible H1, first alias, or
file name, and parent links form clickable crumbs. An authored `summary` is
the subtitle. The card shows only authored policy values and live readouts:
the Ready count and cap, direct Today count, inbox pill when Bob reports it,
and local lint. When the area has an [[idea-note]], an Ideas row under the
chips links to it with live Tasks-backed counts for each occupied priority level
and any tasks due today (or just the link until Tasks has loaded), and folds
with the card. Missing report data stays absent, never zero. It does not show
inherited policies or subtree counts.

Area Settings require `props_contract_v1` on top of `props_v1`. One shared
Properties [[cabinet]] shows `created` and every top-level key as the foot.
Child cabinets render above it: Areas, Projects, Notebooks, Albums, and Prose;
each starts closed unless Bob's `cabinets:` config opens it for this card type.
`-` always arms the cabinet pick. `-0` toggles Properties; `-1` through `-9`
toggle numbered cabinets above it. `--` closes open Properties first;
otherwise it opens the lowest closed cabinet when all are closed, closes the
highest open cabinet when all are open, or follows the remembered up/down
heading for a mixed stack. Bare `_` is Vim's first-non-blank motion. `=` opens Area Settings,
and `+` opens the
generic Property Editor. Paint reads local metadata, confirmed source, and
cached reports; it never writes the vault or spawns bob.

Native Properties hide only while the current source matches the cache and the
required capabilities and editor routing are confirmed. Missing or damaged
evidence, a failed mount, Source, embeds, hover, canvas, print, and mobile
restore native rendering. `bank.md` is excluded by path because it is the
taskless Bank hub, never an Area note, even if it carries an accidental Area
type. See `docs/reference/plugins/area-and-project-cards.md`.
