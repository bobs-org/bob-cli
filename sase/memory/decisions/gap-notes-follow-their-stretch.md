---
keyword: Gap Notes Follow Their Stretch
summary: A Gap Note's time is where its stretch starts; covered pins follow the rest of their stretch.
metadata:
  status: accepted
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and every Gap Note
reader or writer.

**Claim.** A Gap Note's time is where its stretch starts. When recorded time
covers the pin, the note moves forward to the first minute of its stretch
that is still unrecorded. When nothing of its stretch is left, the note is
spent: kept as a muted covered row, never deleted. A note's stretch is its
attached slice from its pin to the next pin in the same gap, or to the
gap's end; for today's open tail the stretch ends at now. The exact write
basis walks chained sessions in one pass and keeps a 5-minute floor except
when continuing today's live open tail; the ledger basis proves the same
move from the current ledger alone. See [[decisions:gap-notes-are-pin-keyed-annotations]].

**Why.** Bryan reads the bold time as the start of the stretch. A covered
pin hid a real 50-minute noted gap in the 2026-12-03 screenshot: READ
11:55–12:10 covered pin 11:55 while 12:10–13:00 stayed unnoted. Following
keeps the time true without destroying prose.

**Rejected.** Keeping covered pins in place, deleting spent notes, and head
snapping a mid-gap first pin to the gap's start.

**Cost.** The ledger rule cannot attribute stacked hand edits, so some
covered notes still need `bob gaps check`.

**Reopens when.** The daily ledger can no longer identify a stretch by its
clock pin, or Bryan chooses to make Gap Notes alter time measures.

Evidence: `plan:202612/gap_notes_follow_their_stretch.md` and the
2026-12-03 screenshot report.
