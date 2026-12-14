---
keyword: Placement Facts Live On The Record
summary:
  A beat's role, host, cue, and order are record fields that survive every status
  change, and generated lists follow them; the post keeps no second copy.
metadata:
  status: accepted
  decided: 2026-12-13
---

# Placement Facts Live On The Record

*Accepted · project*

**Applies to.** Records of a bound [[glossary:prose-album]]: their fields, typed writes,
`bob records reorder`, the index, tracks, and printed editions, and the Beats cabinet
and sheet.

**Claim.** `role`, `host`, `placement` (the cue), and `order` each have one home, on the
record. `status` says only where a beat stands, so placing, parking, or cutting a beat
keeps the other four, and bringing it back restores its place. `order` positions a beat
among its siblings and is Bob-managed in steps of 10: beats are moved, not numbered by
hand. A write that moves a beat to a new section or host without placing it clears the
stale `order`. One pure plan computes story order from these fields, and the index,
tracks, editions, and plugin all read that plan. The record walk is unchanged.

**Why.** The plan for the blog post lived in three hand-kept places that drifted.
`status` held `anchor` or `fold`, so marking a beat placed erased which it was; dated
notes held hosts; and 71 arrow lines in the post held the order and leaked into proof
PDFs. This replaces the ruling in the November drafting report that the article is the
only authority for order and records have no order field. That fit before the album had
a section outline mirroring the post; the arrow lines it relied on are now retired. The
post is still the only authority for transitions and final prose. Rejected: anchor and
fold as statuses, order kept in the post, and a `placed:` date, because dated notes and
git already say when.

**Cost.** A bound album carries four extra fields, and their schema keys stay locked
while it is bound. Structural edits that would strand a fold are refused or must move
its folds in the same write. A hand edit can still break a host; checks warn and name
the fix.

**Reopens when.** "When was this placed?" becomes a real query, one record must feed two
pieces, or Bryan wants the record walk to follow the story.

Evidence: `plan:202612/prose_albums.md` (decisions `retire_arrow_lines` and
`sections_six_seven`); `research:202612/zettel_albums/zettel_albums__final.md`
("Resolved disagreements" 2 and 3, question 7);
`research:202611/sase_blog_drafting_in_records/sase_blog_drafting_in_records__final.md`
(the replaced ruling); epic `bob-cli-xs` commits `788b4d69` (write rules and reorder)
and `54552f2d` (story order); vault commits `95a85e5bf` (migration) and `83e291eb2`
(arrow lines removed); `docs/records.md` "Beat fields" and "Writing beats".
