---
summary: Record section bullets select or create matching H2s and share one resolver across capture surfaces.
---

*Requested · project*

aka record section bullets, record h2 capture

**Applies to.** bob-cli record capture, including `capture-parse`, `capture-complete`,
dry-run, and commit. Bob Mac Capture renders the spans, menus, and refusals returned
by bob.

**Claim.** On a claimed record item, a first-level `- #slug` or `- #"Title"` with
nested bullets selects a record section. An unquoted slug matches an existing H2 by
the shared normalized section-title rule or creates that section when no match exists;
a quoted title is created verbatim. `- #hide` remains a hidden-note root, while
`- #"hide"` addresses an H2 named `hide`. A selector with trailing text or no nested
bullets refuses. An unquoted strict-prefix or edit-distance-1 near-match refuses with
the matching H2 suggestion. If more than one H2 has the same normalized title, both a
selector and a bold section group refuse as ambiguous. The section menu lists the
current record's H2s for updates, then `Notes`, a create row, and a `#hide` utility row;
it reads no sibling record bodies. `/` at the first-level selector aliases `#` only
where this record-section menu opens. One resolver keeps completion, parse, dry-run,
and commit in agreement.

**Why.** Authors can see the record body grouping in the capture draft, reuse its
existing sections, or create a section without repeating the record route. Keeping the
menu scoped to one record avoids album-wide body reads per keystroke. The full
`record_sections = full` behavior keeps the selector, menu, and writer consistent;
`menu_only` would make an accepted selector and the committed note disagree.

**Cost.** Grammar 46 changes a first-level `- #word` with nested bullets on a record
from a literal tagged note into a section selector. Childless selectors and text after
the selector now refuse; `#hide` retains its hidden-note meaning.

**Reopens when.** A schema-defined section catalog is needed, section groups gain a
deeper authored shape, or record selectors need a different meaning from notebook and
record H2 selectors.

**Evidence.** `plan:202612/record_ref_plus_and_sections.md`, phase
`record-section-bullets`, bead `bob-cli-wc.6`, and `docs/records.md` / `docs/capture.md`.
This extends [[decisions:capture-bullets-mirror-the-task-block]] for record sections;
see [[glossary:record-note]] and [[glossary:task-drawer]].
