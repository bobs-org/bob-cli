---
summary: >-
  Single-value Choices entries materialize rules set/require and always_sets
  into record YAML; capture fills omitted targets and updates cascade or lock
  them.
---

# Album Choice Field Rules

*Accepted · project*

**Applies to.** bob-cli album schemas, capture, `bob records`, and
`bob albums update`; bob-plugins Schema and Record Cards; Bob Mac Capture;
and the Bob vault.

**Claim.** A single-value `Choices` entry may declare `rules: { set, require }`
and a single-value `Choices` field may declare `always_sets`. Active `set`
literals are written into the record's YAML on create and capture, beating
the target's `default:`. An omitted target fills from the rule; an explicit
value matching the normalized `set` is accepted; a contradicting or explicit
empty value refuses `record_rule_mismatch`. On update, changing the
controlling choice with the target omitted auto-cascades the target in the
same write and records the prior value in `inverse_ops`; editing or clearing
a locked `set` target while its source choice stays active refuses
`record_rule_locked`; clearing an optional source choice leaves the persisted
target untouched. `require` marks the named target required for that choice.
Rules never inherit across subtrack `parent` edges.

**Why.** Choice descriptions already carried informal reminders such as
"set the date we used it" because the schema could not express the
dependency. Materializing `set` values keeps every record self-describing in
raw Markdown, `.base` views, and native Properties. A general boolean DSL
would add complexity with no vault gain: every live single-record rule
triggers from one choice key. Rejected alternatives:

- **Keep the dependency in choice-description prose.** Capture still
  misses the newly required field, and nothing enforces the fill.
- **Compute rule values at read time and omit them from YAML.** Every
  reader would re-implement evaluation, and `.base` / Dataview would lie.
- **A general boolean or expression DSL.** No live album needs
  cross-field predicates beyond one controlling choice.

**Cost.** Every host must understand `rules` and `always_sets` before a
vault album writes those keys, because older bob rejects unknown choice and
field keys (`album_schema_invalid`). Schema authors write the mapping, and
locked targets need a jump back to the controlling choice instead of a
direct edit.

**Reopens when.** A live album needs a rule that cannot fire from one
choice key, multi-select sources are wanted, or virtual (non-stored) fills
become acceptable.

**Evidence.** `plan:202612/choice_field_rules_and_root_albums.md`;
`research:202612/choice_field_rules_and_root_albums/choice_field_rules_and_root_albums__final.md`;
bob-cli `51a4ee76` (parse, validate, and evaluate), `1e6abe91` (capture and
album update wiring), and `771b8610` (unset parsing).
