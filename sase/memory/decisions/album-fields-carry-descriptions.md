---
summary: Every album field carries a description; legacy gaps warn without holding the album.
---

# Album Fields Carry Descriptions

*Accepted · project*

**Applies to.** bob-cli album schemas, capture completion, zsh, and `bob records show`;
bob-plugins; Bob Mac Capture; and the Bob vault.

**Claim.** Every new album field, whatever its kind, carries one plain-text sentence
saying what belongs in it and how to decide it. `field.add` refuses a missing
description; an explicit `null` is the Undo opt-out. Missing descriptions on legacy
fields produce one warning per album and never hold or damage the album. Field
descriptions are menu and render-time metadata: they never change matching or lifecycle
behaviour and are never projected into stored pages.

**Why.** Field labels alone do not tell a filer what to enter or which convention to
follow. A sentence fits every kind: choices need a boundary, text needs a spelling
convention, dates need a repeat rule, and numbers need a unit. Rejected alternatives:

- **Keeping descriptions optional.** The gap stays invisible and filing conventions
  remain implicit.
- **Requiring descriptions only for Choices fields.** Text, date, and number fields
  also lose important conventions such as spelling, which day, and unit.
- **Projecting descriptions onto stored track pages.** That churns stored pages for
  guidance that does not describe a choice.
- **Adding a separate help field per kind.** One plain sentence already fits every
  field kind.

**Cost.** Authors write one more sentence per field, `field.add` callers send the
description key, and each album keeps its warning until its legacy copy is backfilled.

**Reopens when.** Descriptions fail to improve filing, long-form field help is wanted,
or a field kind needs structured guidance such as examples or units instead of prose.

**Evidence.** `plan:202612/described_album_fields.md`;
`plan:202612/album_choice_descriptions.md`; bob-cli `4a9bdfd9` (described field
metadata) and `b978bd0d` (new-field requirement); bob-plugins `189250b9` (field
description read surfaces) and `e71130c0` (Schema Card authoring).
