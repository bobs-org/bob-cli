---
origin: requested
scope: project
keyword: Cabinet
aliases:
  - property cabinet
  - cabinet stack
---

A named, independently collapsible compartment at the bottom of a
[[property-card]]. It has one header row (chevron, noun, a one-line summary
that still says what a closed cabinet holds, any attention chip or stamp,
and a keycap) over a body that opens in place. Cabinets stack in one fixed
order, with the **Properties** cabinet always last and numbered `0`. Content
cabinets come first. An [[area-card]] or [[project-card]] can show Snapshots,
Areas, Projects, Notebooks, Albums, and Prose. A [[track-card]] can show Snapshots,
Tracks, and Outline. A [[prose-card]] can show Snapshots, Prose, Beats, and Outline.
The [[root-card]] has Branches and can show Areas when the vault root stores the
`[!areas]` catalog. Configuration cabinets (Schema on an [[album-card]], Setup
on the [[bank-card]]) follow content. The Prose cabinet lists
direct child [[prose-note]]s derived from their `parent:` keys, with each child's
summary shown and a `＋ Add summary` ghost when it is missing; when any child lacks
one the header carries a missing-summary attention chip counting them. It stands in for no callout and hides nothing.
The Beats cabinet lists the beats a [[prose-album]] feeds the note, in story order with
placed counts, only on a bob without `prose_align_v1`; otherwise Outline carries the
beats under their headings, Beats does not mount, and a `cabinets:` beats rule applies
to Outline when Outline has no rule of its own. It stands in for no callout and hides
nothing.
The Snapshots cabinet lists a note's kept versions and reading copies newest first,
including older prints marked `text not kept`. It sits at the top of the stack
on every eligible card with history (Prose, Album, Track, Record, Project including
terminal, Area, and Notebook). The album owns one history. Track and Record cards
show only the versions that printed that page. The cabinet hides no callout.
See [[decisions:snapshots-top-the-cabinet-stack]].
The [[root-card]]'s Branches cabinet lists every direct child of the vault root that
AREAS and TIME do not show, each with its summary or a `＋ Add summary` ghost;
a missing-summary attention chip counts children that lack one. It stands in
for no callout and hides nothing. The Links cabinet on a [[record-card]] lists
same-album outgoing and incoming record links derived from the shared Record
Link index; it stands in for no callout and hides nothing. Warm hosts with no
visible, hidden, or broken rows mount nothing, while hidden-only and
broken-only results still mount; a never-warm cold host mounts nothing and a
previously warm mount keeps its rows during a cold window with a quiet
updating stamp. Empty catalogs get none. A cabinet starts
closed unless Bob's `cabinets:` config opens it for that card type, either
outright or when its header count is within `open_up_to`. A count rule decides
the first paint in a session, and the choice then holds for that session.
Problems show only in the closed header's chip, summary, and Sync action.

A content cabinet shows the same rows, grouping, and actions as the
bob-owned catalog callout it stands in for. The callout stays in the note,
and only its rendered section (plus an H2 that labels nothing else) hides
while a working cabinet is mounted. Source mode, mobile, embeds, hover,
print, and anything uncertain show the stored section instead.

In Live Preview Vim normal mode, `-` always arms a numbered pick and previews
the next `--` step. `-0` toggles Properties; `-1` through `-9` toggle the
numbered cabinet above it (bottom-up). `--` takes one step: it closes
Properties first when open; otherwise it opens the lowest closed cabinet when
all are closed, closes the highest open cabinet when all are open, and follows
the remembered up/down heading for a mixed stack. A card with no numbered
cabinets uses its details fold as the one rung; a card with no rung uses `--`
to toggle Properties. Bare `_` is Vim's first-non-blank motion.
Esc, `q`, or Ctrl+`[` cancels; any other key disarms and passes through to Vim.
The pick, open state, and heading are session-only view state.

Open or closed is session-only view state: never frontmatter, never a vault
write, and never a bob spawn. Not a [[task-drawer]], an Obsidian heading or
callout fold, the compact details chevron, or the stored H2 section itself.
See `docs/reference/plugins/cabinets.md`.
