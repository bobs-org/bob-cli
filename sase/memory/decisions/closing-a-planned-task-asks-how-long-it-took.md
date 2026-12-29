---
keyword: Closing A Planned Task Asks How Long It Took
aliases:
  - took card
  - took card close
  - how long did it take
summary: >-
  Closing a non-exempt task linked under today's untimed Pomodoro placeholder
  with no running timer asks how long it took before writing; Enter records 5m,
  clean digits commit at once, 0 consumes without a session, Esc cancels, and
  Obsidian supports same-day take-back.
metadata:
  status: superseded-in-part
  superseded_by: decisions:took-card-opens-while-a-timer-runs
  decided: 2026-12-18
---

**Applies to.** `bob-cli`, `bob-plugins` (`bob-ledger-tools`, `task-status-cycler`),
Bob Mac Capture, and vault daily and task notes.

**Claim.** Closing an eligible task opens the Took card ("How long did it take?")
before anything is written — on Obsidian `Ctrl+Enter` and on `!note:id` + Return in
Bob Mac Capture. A close is eligible only when all of the following hold: the gesture
completes one non-recurring `#task` that is neither an Event Task nor a `#gtd`
`#pre`/`#post` checklist row; today's daily note holds a single live dedicated Task
Link to that task under an open untimed `()` placeholder; and no timed Pomodoro row
is open (including an overdue running row). Bulk/multi-task closes and mobile are
exempt in v1.

Both surfaces share one keyboard contract over `bob`'s precomputed `past_record`
offer ([[decisions:mac-capture-is-a-thin-client]],
[[decisions:start-now-shows-the-gap-it-brackets]]):

- **Ask first, write last.** Nothing changes on disk until the user answers.
- **`Enter`** records the highlighted default: 5 minutes ending now (`1`).
- **`1`–`9`** commit immediately when the chosen option is `ok` in a non-annotated
  slot. Any dirty window (trim needed, annotated gap, or conflict) explains first on
  the first press and commits only when the same digit is pressed again.
- **`~` / `Tab`**, **`Shift-Tab`**, **`↑`/`↓`** cycle the time slot (`ending now`,
  `after the last session`, then open gaps newest first, up to 6 slots); **`h`/`l`**,
  **`←`/`→`** move the duration highlight; **`=`** edits the raw answer token in place.
- **`0`** closes the task with no Pomodoro session: its link is consumed from today's
  plan, its child notes stay as clean text, and its placeholder is removed only when
  that operation emptied it ([[decisions:consumption-keeps-notes-and-recorded-time]]).
- **`Esc` / `q` / `Ctrl+[`** cancel with nothing written anywhere, keeping the task
  open and the walk in place ([[decisions:q-and-ctrl-bracket-mirror-esc]]).
- **Running session (`no_card` in v1).** When any timed row is open, no card opens
  and the link joins the running session as before.
- **Take-back (Obsidian).** `task-status-cycler` retains an in-memory before/after
  byte receipt per handed identity so a same-day `Ctrl+Enter` reopen restores the
  ledger only when the daily note is still unchanged since `bob`'s write; an edited
  ledger stays recorded.
- **Ordering and parity.** Obsidian keeps its close pipeline (Mail `y`-gate, Tasks
  status + `[closed_at::]`, recovery, successor picker) and runs one retry-safe,
  ledger-only `bob capture -T` settle last so picked successors land in the
  predecessor's placeholder before it can be emptied. Mac Capture completes the task
  and records the row in one `bob capture -T` batch. Unplaced `-T` records keep `x=`
  Gap Note offer parity ([[decisions:gap-notes-follow-their-stretch]]); placed
  records and `0` stay silent.

**Why.** Under Pomodoro Marker retirement rule 2, closing a task whose link sat under
an untimed placeholder dumped the struck link into the last completed Pomodoro in
document order with zero recorded minutes — landing in the wrong type 7 of 8 times
(median 39 minutes late) in the 63-day vault census, forcing Bryan to type manual
`x=NAME<n>=!<k>` commands about 1.3 times per day (80 times in 63 days). In the same
480-record census, 55% of past records overall (68% in December) were 5 minutes, 92%
were 1–3 blocks, 84% ended within 5 minutes of being written, and zero relocations
into a running row occurred after 2026-11-16. One-key clean digits plus take-back
match the frequent 5-minute ending-now workflow without silently inventing time on an
ordinary close.

Rejected alternatives:

- **Enter closes with no session (`enter_default = no_time`).** Adds an extra digit
  to the 55–68% 5-minute case on tasks already planned and worked today.
- **Digits only stage; Enter commits (`digit_commit = staged`).** Costs one extra
  keystroke on every clean record; the dirty-window two-press guard and take-back
  provide safety without slowing clean closes.
- **Answer `0` strikes the link in place (`zero_disposition = strike_in_place`).**
  Leaves closed links under open placeholders and disagrees with existing consumption
  writers.
- **Open the card while another timer runs (`running_session = earlier_slots`).**
  Deferred to v1.1 given zero running-row relocations since 2026-11-16; manual `x=`
  still covers the case.
- **Record automatically without asking.** 32–48% of records are not 5 minutes; a
  hidden write on `Ctrl+Enter` would fabricate ledger history.

**Cost.** Whole-item `!note:id` dry runs compute a bounded slot table (at most 6
slots × 9 digits) gated on `past_record.supported`; Obsidian maintains an in-memory
take-back receipt and skips its own retirement only for the handed identity; both
clients mirror or gate on `bob`'s authoritative eligibility check
([[decisions:today-is-read-from-the-ledger]],
[[decisions:ctrl-enter-leaves-pre]],
[[decisions:event-task-links-close-by-the-clock]],
[[decisions:answering-advances-the-walk]],
[[decisions:successor-jump-parks-the-walk]],
[[decisions:task-lines-carry-birth-and-close-minutes]]).

**Reopens when.** Bryan's ~20-close trial shows most eligible prompts end in `0` or
`Esc` (flipping `enter_default` to `no_time`), running-session closes need earlier
slots, or multi-task batch closes need a shared-session card.

**Evidence.** `research:202612/ctrl_enter_took_card/ctrl_enter_took_card__final.md`
(63-day vault git census and Dec 1–15 saved-ledger sample), `plan:202612/took_card.md`,
and epic `bob-cli-109` accepted reviewer decisions (`enter_default = record_5m`,
`digit_commit = instant`, `zero_disposition = consume`, `running_session = no_card`,
`memory_took_decisions = yes`). See also
[[decisions:took-record-carries-only-closed-task-links]].

The rule that any open timed row suppresses the card is retired; see
[[decisions:took-card-opens-while-a-timer-runs]].
