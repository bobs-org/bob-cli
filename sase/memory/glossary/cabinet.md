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
order, with the **property cabinet** (Properties, toggled with `_`) always
last. Above it come content cabinets (Areas, Projects, Notebooks, Albums, and
Prose on an [[area-card]] or [[project-card]]; Records on an [[album-card]];
Prose on a prose card; Outline on a prose card), then configuration cabinets
(Schema on an album card, Setup on the [[bank-card]]). The Prose cabinet lists
direct child [[prose-note]]s derived from their `parent:` keys, with each child's
summary shown and a `＋ Add summary` ghost when it is missing; when any child lacks
one the header carries a missing-summary attention chip counting them. It stands in for no callout and hides nothing. Empty catalogs get none. A cabinet starts
closed unless Bob's `cabinets:` config opens it for that card type, either
outright or when its header count is within `open_up_to`. A count rule decides
the first paint in a session, and the choice then holds for that session.
Problems show only in the closed header's chip, summary, and Sync action.

A content cabinet shows the same rows, grouping, and actions as the
bob-owned catalog callout it stands in for. The callout stays in the note,
and only its rendered section (plus an H2 that labels nothing else) hides
while a working cabinet is mounted. Source mode, mobile, embeds, hover,
print, and anything uncertain show the stored section instead.

In Live Preview Vim normal mode, `_` toggles Properties. `-` routes the
cabinets above it, or the card's details fold when none exist. One cabinet
toggles at once; two or more arm a numbered pick whose digits count up from
`1` just above Properties and are lit on the headers and in the footer. A
digit toggles that cabinet. Armed `--` closes the open cabinet with the
highest number, or opens cabinet `1` if none are open; Properties never counts
as open for this rule. Armed `_` toggles Properties. Esc, `q`, or Ctrl+`[` cancels.

Open or closed is session-only view state: never frontmatter, never a vault
write, and never a bob spawn. Not a [[task-drawer]], an Obsidian heading or
callout fold, the compact details chevron, or the stored H2 section itself.
See `docs/reference/plugins/cabinets.md`.
