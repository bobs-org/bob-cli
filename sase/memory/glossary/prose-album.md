---
origin: requested
scope: project
keyword: Prose Album
aliases:
  - zettel album
  - zettel record
  - beat
---

An [[album-note]] whose `prose:` block names the one [[prose-note]] it feeds. Its
records are that piece's **beats**, and bob works out their story order. Bob never
writes the bound note. A zettel record is an ordinary [[record-note]] in such an album
whose record noun is `zettel`.

- **Anchor** (`role: anchor`): a beat that earns its own passage in the piece.
- **Fold** (`role: fold`): a beat worth a sentence or three inside an anchor's passage.
- **Host** (`host`): the anchor, in the same album and section, that a fold lives in.
- **Cue** (`placement`): one line, at most 140 characters, saying what job the beat does
  where it lands.
- **Story order**: sections in outline order, then anchors by `order`, each followed by
  its folds by `order`. Indexes, tracks, and printed editions follow it; the record walk
  does not.

`status` says where a beat stands: `seed`, `to_write`, `placed`, `later`, or `cut`. The
other facts survive every status change, and placed means Bryan said the piece covers
it; bob never infers that. Work beats from the Beats sheet (`gb`), the [[prose-card]]'s
Outline (its Beats cabinet on a bob without `prose_align_v1`), or `bob prose cues NOTE`;
`bob prose align NOTE` lines the album's sections up with the note's headings, and the
Align sheet (`gB`, or `⇄ Align` on the Outline header and the album card) previews it
and writes only the album, with Undo. Not a Zettelkasten, a new note type, or a
generated manuscript. See [[decisions:prose-albums-bind-one-authored-note]],
[[decisions:placement-facts-live-on-the-record]], and `docs/records.md` "Prose albums".
