---
metadata:
  requested: project
  aliases:
    - type accelerator
    - configured type key
summary: >-
  A configured type accelerator claims its one-letter capture query for that
  type and reports the letter to clients for display.
---

# A Configured Type Accelerator Claims One Letter

**Applies to.** bob-cli, Bob Mac Capture, and the Bob vault.

**Claim.** `capture.type_accelerators` maps a configured type to one letter of
its name. In `task_type`, `pomodoro_start_name`, and `pomodoro_past_name`, that
letter expands the type, beating competing prefixes and Today-name blockers,
under every other existing completion gate. A claimed letter never
prefix-expands another type. Rows report the letter as `accelerator`. Capture
grammar and write paths stay exact-name. The Mac renders Bob's letter.

**Why.** CLEAN alongside CHORE would cost CHORE its one-key `#c`. Bryan asked
for `c` → CHORE and `l` → CLEAN. Rejected alternatives:

- **Keep ARCH.** The requested CLEAN type would not exist.
- **Put the letter in `types:` values.** Strict vocabulary validation would
  drop the whole type list on older builds.
- **Add a Mac-side key map.** The Mac is a [[decisions:mac-capture-is-a-thin-client]]
  and Bob owns the target.
- **Resolve letters at submit time.** That would change capture grammar and
  write behavior.
- **Use letters outside the type name.** They would not be reachable through
  menu matching and there would be no letter to underline.

**Cost.** Typing a full name whose first letter another type claims (such as
`=clean`) expands the claimant; use its accelerator or ⌘Z to restore the
literal. A claimed letter is no longer anyone else's prefix.

**Reopens when.** Bryan wants different claimed-letter precedence, eligible
contexts, or client rendering.

**Evidence.** Vault task `^rename-arch` in `~/bob/bob.md`;
`plan:202612/rename_arch_to_clean.md`; TEST/ARCH research finding 4; the
implementing commit.
