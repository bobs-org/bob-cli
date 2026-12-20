---
summary: Interactive gcal note writes ask before a valid route name becomes prose; non-interactive writes warn without rewriting it.
---

# Interactive Note Surfaces Ask Before A Route Name Becomes Prose

*Requested · project*

aka route-lookalike guard, private note route confirmation, bare route note

*Accepted · project*

**Applies to.** Human TTY write paths for `bob gcal note` and `bob gcal ack`
that accept [[decisions:private-event-notes-beat-google-per-field]]. Non-TTY
and JSON writes keep the text as prose and return a warning without prompting
or rewriting it.

**Claim.** When a note has no `@route` and a prose line is either a single
valid route name or begins with one followed by a directive, ask before the
line is treated as prose. Return or `y` rewrites the first token to `@route`,
`n` keeps the line as prose, `e` opens the draft in the editor, and `q` or EOF
cancels. The rewrite goes through the existing grammar and route validation;
the grammar and field precedence do not change.

**Why.** Three bare route words in recent private-note journal records were
saved as prose while their intended roots fell through to `meet_inbox`. A
visible warning alone leaves the silent slip possible; a prompt preserves the
existing prose grammar while giving route intent a direct confirmation.

Rejected alternatives:

- **Change the grammar.** This would reinterpret existing prose and alter
  precedence instead of guarding the ambiguous interactive write.
- **Warn without asking.** The three recent slips show that visibility alone
  did not keep a route name from being filed as a bullet.
- **Refuse the prose.** A route-looking word can still be intentional prose;
  `n` keeps that choice available.

**Cost.** Interactive writes with an exact route-looking line require one
extra answer. Non-interactive clients can only display the warning until Bob
returns a structured fix-it they can present.

**Reopens when.** [[decisions:mac-capture-is-a-thin-client]] can return a
structured `route_lookalike` fix-it, or route names can be disambiguated
without an interactive prompt.

Evidence: `plan:202612/gcal_private_note_editing.md` (reviewed decision
`decision_record` and phase `lookalike-guard`); `tests/gcal_note_cli.rs` and
`tests/gcal_ack.rs` exercise the TTY and non-interactive behaviors.
