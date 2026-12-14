---
keyword: Prose Albums Bind One Authored Note
summary:
  An album's prose block binds it one way to one author-owned prose note; bob reads
  that note for alignment and writes nothing into it.
metadata:
  status: accepted
  decided: 2026-12-13
---

# Prose Albums Bind One Authored Note

*Accepted · project*

**Applies to.** bob-cli album declarations, `prose.set`, checks, reports, and `bob prose
cues`; the bob-plugins Prose Card, Beats cabinet, and Beats sheet; Bob vault
[[glossary:prose-album]]s.

**Claim.** A long piece stays one authored file, and the album that feeds it points at
it. A top-level `prose:` block on an ordinary album names exactly one prose note. The
binding is one way: the note gets no back-pointer, and reports derive the reverse link.
Two albums naming one note are both held. Bob reads the note only to match section
choices with its headings, and writes zero bytes into it: no headings, cues, managed
regions, or section files. A block that can't be used holds only the prose behavior; the
album keeps working as an unbound one.

**Why.** It extends [[decisions:prose-notes-are-owned-prose]] to the album side. Painting
beats at render time gives the same view with no bytes in the post, so Source mode,
mobile, and print show clean Markdown. Rejected:

- *Headings generated from section choices*: the post's headings had already outgrown
  the labels, so bob reports drift instead.
- *Section files assembled into a generated post*: cross-file footnotes, link rebasing,
  and write-back of edits are the costly, risky half of such tools, and
  `bob prose extract` already covers focused work on one section.
- *A managed block inside the post*: it brings stale and damaged regions into the one
  note species that is entirely the author's.
- *A new album species or a `zettel` key*: albums compose capabilities such as
  `tracks:` and `walk_by:`, and a piece's beats are not a Zettelkasten.

**Cost.** Coverage is never inferred, so Bryan marks each beat placed. Heading drift is
reported, not fixed. One album feeds one note, and one record can't feed two.

**Reopens when.** A piece passes about 20,000 words and its extracted sections outgrow
one file. Then consider a separate read-only compiled projection, never a generated note
typed `[[prose]]`.

Evidence: `plan:202612/prose_albums.md` (decision `capability_name`);
`research:202612/zettel_albums/zettel_albums__final.md` ("Resolved disagreements" 1 and
4, "Naming"); epic `bob-cli-xs` commits `27a9925c` (binding and plan) and `f36036e4`
(`prose.set`); `docs/records.md` "Prose albums".
