---
keyword: Prose Card
aliases:
  - prose title card
---

The note-top [[property-card]] for a [[prose-note]], including the legacy
`[[article]]` spelling. Bob Ledger Tools paints it as a quiet title page in
desktop Live Preview and Reading view.

- **Identity.** A folio tile bearing the title's initial (or a pilcrow) and a
  `PROSE` kicker, with the parent's crumbs in the root hue, lead the title
  (`title:`, else the first alias, else the file stem verbatim) and the
  required one-line `summary:` dek. When it is missing, a quiet `＋ Add summary`
  ghost appears where the dek sits and opens the Property Editor on `summary`.
- **Data.** From Bob Prose's read-only `api.prose` v1 outline snapshot it adds
  approximate words and reading time, the section count, `N to write` (stub
  sections with no deeper section; a written umbrella is not counted), and a
  findings lint chip. Parts without a snapshot are omitted, never zeroed;
  without Bob Prose the card is identity-only. A `§` chip shows local
  `section_numbers` and toggles it through Bob Prose's command.
- **Beats.** When a [[prose-album]] feeds the note, the measures row gains a
  `📇 N/M placed` pill that opens the Beats sheet (`gb`). On a bob with
  `prose_align_v1`, Outline merges in the album: one row per heading or section in
  document order, each with its placed count and beat rows that open in place, and
  `not in album`, `no heading yet`, or `⚠ needs matching` badges where headings and
  sections disagree. The Outline header ends with `⇄ Align N` when N album edits
  would line the sections up with the headings; it, `gB`, and Align outline open
  the Align sheet, which previews `bob prose align`, writes only the album on
  Enter, and undoes with `u`. An older bob keeps a separate Beats cabinet above
  Outline. Beat actions write the album's records, never the note.
- **Snapshots.** Once the note has a [[prose-snapshot]], a Snapshots cabinet, closed
  by default, lists its versions newest first between Beats and Outline. `gs` opens
  the sheet that keeps a new one.
- **Fold and title.** The outline is folded by default; without child prose
  notes, `--` or a `to write` chip opens the outline, which lists every section
  in place with no inner scroll; its rows jump to their sections, then findings.
  Outline rows show each section's summary under its title. In Live Preview Vim normal mode, `-` always arms the pick. `-0` toggles
  Properties; numbered keys toggle cabinets above it; `--` closes open
  Properties first, then takes one step through the cabinet stack, following
  its remembered up/down heading when the stack is mixed. Outline is rung `1`;
  Snapshots, Beats, and any other cabinets take the rungs above it. Bare `_` is Vim's
  first-non-blank motion. It owns only the inline title, because every body
  heading is a section and stays visible.
- **Takeover and keys.** It replaces native Properties only under the family
  gate. `=` opens the Prose editor on its rows: title, summary, parent, section
  numbers, and Snapshot. `+` opens the generic Property Editor, and `-0` opens
  Properties.
- **Passive.** Painting never computes counts, numbers, or stubs, and never
  writes, formats, or spawns bob.

Not Bob Prose's formatter or hanging numbers, a publishing status, or a
completion score. See `docs/reference/plugins/prose-card.md`.
