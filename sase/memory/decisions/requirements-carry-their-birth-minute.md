---
keyword: Requirements Carry Their Birth Minute Only When It Is News
aliases:
  - req birth minutes
  - requirement created_at
  - req created_at
summary:
  "A req added after its task's creation session carries one trailing
  [created_at::] minute, written only through one witness gate and shown as a
  quiet + date mark; reqs born with their task stay plain, and the field never
  enters titles, row keys, or JSON text."
metadata:
  status: accepted
  decided: 2026-12-15
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and the vault.

**Claim.** A [[glossary:task-requirement]] added to its task after the
task's creation session may carry one trailing
`[created_at:: YYYY-MM-DDTHH:MM]`, directly before any trailing `^anchor`:
the minute Bob witnessed the line become a requirement of that task. It
never has a `[created::]` partner or a `closed_at`, and reqs born with their
task stay plain. Every writer passes one gate per new req head. There is no
field for a write that cannot witness creation (paste, raw edit, sync,
template), for the owner's creation session, under a `[repeat::]` owner, on
a line already carrying the key, or when the gesture minute equals the
structural parent's effective birth minute (the parent req's field, else
the owner's `created_at`). An unknown reference stamps, and children written
in the same gesture inherit their head. Ctrl+] translates a plain, unsigned,
timed note lead into the field and back, but never mints a minute. A carried
`[>]` stub keeps the field, and promotion strips it from new task titles.
Obsidian shows a quiet `+ 12:24` date mark beside the req, a sibling of the
task's own. Every Rust row key, title, agenda, snapshot, and JSON `text`
uses the semantic req text without the field, and JSON adds an optional
`created_at`.

**Why.** Bryan's task `bob.md#^task-req-create-times` asked for a req's
creation time when it differs from its task's. About 30% of req additions
land on existing tasks, about 98% of them in Obsidian. Notes and logs said
when they arrived; reqs could not. This is the "reqs need their own fields"
trigger of [[decisions:task-reqs-are-met-with-their-task]]. It reuses the
witness rule, strict-minute gate, no-backfill rule, and minute grammar of
[[decisions:task-lines-carry-birth-and-close-minutes]] for one more role.
The epic's reviewed decisions were `storage_key = created_at`,
`session_idle_cap = two_minutes`, `echo_suppression = no`, and
`carry_stub_keeps_field = yes`. Rejected alternatives:

- **A separate `req_added` key.** A second key for the same fact, when
  Dataview, the CSS, and the date marks already read `created_at`.
- **Stamping every req.** A req born with its task would repeat the task's
  minute; the field's presence is the signal.
- **A leading note-style stamp.** It would sit in the req's text, titles,
  and row keys. Reqs mirror the note gate's mechanics, not its storage.
- **A full datetime label.** The task mark grammar (`+ 12:24`,
  `+ yesterday`, `+ Dec 12`) reads quieter; the tooltip carries the instant.
- **Hiding a mark whose label echoes its reference's.** Labels that vanish
  at midnight surprise.
- **Backfilling, or minting a minute on Ctrl+].** Invented precision.

**Cost.** About 32 more characters on a later-added req. One more resolver,
gate, and vector family is twinned in every plugin. Reqs typed raw, pasted,
or written outside the `o` / `O` scaffolds and the `- [` assist stay
unstamped. Reqs under recurring owners never stamp in v1, and the Mac shows
no badge yet.

**Reopens when.** Raw-typed reqs need an insert-session witness, reqs under
recurring owners need minutes, or Bryan finds the marks noisy enough to want
echo suppression.

**Evidence.** `plan:202612/req_birth_minutes.md`;
`research:202612/req_birth_minutes/req_birth_minutes__final.md`; epic
`bob-cli-z1`; bob-cli commits `93f8d2b0` (row identity), `f503e0b7`
(resolver and gate), `1ca8a2f5` (readers), and `3fe83329` (capture and
merge); bob-plugins `0e453ee7` (date mark) and `4d3394bd` (`o` / `O` and
`- [`); `docs/task-instants.md` §Requirements and
`docs/task-requirements.md` §3.3. See also
[[decisions:task-block-anatomy]] and [[glossary:note-bullet]].
