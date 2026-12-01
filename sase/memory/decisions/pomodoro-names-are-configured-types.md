---
scope: project
origin: requested
summary:
  When a valid types vocabulary is configured, user-authored writes mint or
  rename a Pomodoro name only if every plus-separated component is a type.
aliases:
  - pomodoro name closure
  - configured-type pomodoro names
  - mintable pomodoro name
---
# Pomodoro Names Are Configured Types

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, the Bob vault.

**Claim.** When a valid `types:` vocabulary is configured, a **user-authored**
write that adds a new named Pomodoro entry, or names or renames an entry,
refuses unless every `+` component of the canonical name is a configured type
key. Inventory labels (`MISC`, `LATER`, `NEW FEATURES`) do not pass. Composites
of configured types pass. Quoted literals (`=#"SNACK"`) refuse like bare names.
Selecting an already-open entry, unnamed entries, `bob gcal sync` MEET filing,
and automatic type placement (snooze wake, type relocation, successor
placement) stay ungated. Missing or invalid `types:` keeps today's open mint.

**Why.** A census of named sessions since 2026-10-20 found zero non-type
components across about 670–738 named sessions; inventory labels were last
used 2026-09-29. Soft `theme_not_configured` warnings did not stop minting
names that are not types. One shared `mintable_name` gate, with teaching copy
modeled on `type_not_configured`, makes the configured vocabulary the only
user-authored name source.

Rejected alternatives:

- **Keeping the soft `theme_not_configured` warning.** Names outside `types:`
  would still land in the ledger.
- **Treating inventory labels as mintable.** `Catalog::configured` already
  reports them as configured, which would keep `=later` creating LATER.
- **Leaving quoted literals as an escape hatch.** A quoted non-type name is
  still a user-authored mint.

**Cost.** Legacy completed names cannot be started "again" until they are
added under `types:` or folded into a configured type. `bob types rename` and
`bob types split` targets must already be configured types; sources stay
unrestricted so legacy names can still migrate in.

**Reopens when.** Bryan wants ad-hoc session names again.

Evidence: `research:202612/capture_type_auto_apply`;
`research:202611/pomodoro_names_follow_task_types`;
`plan:202612/capture_type_unique_prefix_expansion.md` phase name-closure;
this phase's commit.

[[decisions:capture-sigils-say-where-what-how]]
[[decisions:pomodoro-theme-is-one-component]]
