---
scope: project
origin: requested
summary: An uncounted fresh start fits before the next event when its default 25 minutes would run into it.
aliases:
  - bare start fit
  - default fit before event
---
# A Bare Start Fits Before The Next Event

**Applies to.** bob-cli, bob-plugins, and Bob Mac Capture.

**Claim.** When a start-family write computes fresh timing whose length was not
typed, and its default 25 minutes would run into an open Event Task, Bob writes
exactly the fit draft instead and reports it. A typed length keeps the full
requested duration, and MEET starts continue to follow the event run.

**Why.** An uncounted start expresses an intent to begin work without choosing
its length. Ending at the next occupied event fits that intent and removes the
retype step from the existing fit draft. Reusing the conflict predicate,
`fit_target`, and `start_fit_token` keeps the fitted write byte-identical to
the draft that the warning already offered. The buffered span remains the
occupied span, and Bob remains the only implementation of capture behavior.

Rejected alternatives:

- **Warning-only with a fit draft.** This preserves today's behavior but makes
  the user retype the same fit on every start.
- **Fitting counted lengths too.** This overrides an explicit duration choice.
- **Fitting to the meeting start inside a lead-in.** This conflicts with the
  occupied-span rule in [[decisions:event-buffers-widen-the-span]].
- **Enforcing a minimum fit length.** This hides a real five-minute gap.

**Cost.** A bare restart can cut a span that the user had already let cross a
meeting, and a fitted session can be only five minutes long.

**Reopens when.** A fit should consider the old span, or a configured default
length is introduced.

Evidence: `plan:202612/bare_start_fits_before_next_event.md`;
`docs/capture.md`.

[[decisions:mac-capture-is-a-thin-client]]
[[decisions:event-buffers-widen-the-span]]
[[decisions:bob-cli-releases-ride-a-daily-train]]
