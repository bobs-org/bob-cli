//! Draft-local references to and from a new project's task rows: `-` and
//! `^id` reach a row like any other draft task, both parsers agree on every
//! target and refusal, and a row never stands in for its project.

use std::collections::BTreeMap;

use super::super::draft_refs::DraftOccurrence;
use super::super::project_relationships::structural_row_word;
use super::*;

/// One modifier as typed, with the task it resolved to and the text under
/// `resolved_span`.
type Resolved = (String, Option<(DraftOccurrence, String)>);

fn item(item: usize) -> DraftOccurrence {
    DraftOccurrence::item(item)
}

fn row(item: usize, sub_bullet: usize) -> DraftOccurrence {
    DraftOccurrence::row(item, sub_bullet)
}

/// Every modifier the editor lists, keyed by its owner, in typed order.
fn resolved(raw: &str) -> BTreeMap<DraftOccurrence, Vec<Resolved>> {
    let parsed = editor(raw);
    let mut found: BTreeMap<DraftOccurrence, Vec<(usize, Resolved)>> =
        BTreeMap::new();
    for item in &parsed.items {
        let tasks =
            item.dependencies
                .iter()
                .chain(&item.blocked_tasks)
                .map(|entry| {
                    (
                        entry.owner,
                        entry.start,
                        entry.end,
                        &entry.draft_resolution,
                    )
                });
        let relations = item.relations.iter().map(|entry| {
            (entry.owner, entry.start, entry.end, &entry.draft_resolution)
        });
        for (owner, start, end, resolution) in tasks.chain(relations) {
            let Some(owner) = owner.occurrence(item.index) else {
                continue;
            };
            let target = resolution.as_ref().map(|resolution| {
                let (from, to) = resolution.span.expect("resolved span");
                (resolution.target(), raw[from..to].to_string())
            });
            found
                .entry(owner)
                .or_default()
                .push((start, (raw[start..end].to_string(), target)));
        }
    }
    found
        .into_iter()
        .map(|(owner, mut entries)| {
            entries.sort_by_key(|(start, _)| *start);
            (owner, entries.into_iter().map(|(_, entry)| entry).collect())
        })
        .collect()
}

fn to(raw: &str, target: DraftOccurrence, span: &str) -> Resolved {
    (raw.to_string(), Some((target, span.to_string())))
}

/// Resolve a draft the editor accepts without a diagnostic.
fn accepted(raw: &str) -> BTreeMap<DraftOccurrence, Vec<Resolved>> {
    let parsed = editor(raw);
    assert!(
        codes(&parsed).is_empty(),
        "{raw:?}: {:?}",
        parsed.diagnostics
    );
    execute_draft(raw).unwrap_or_else(|error| panic!("{raw:?}: {error}"));
    resolved(raw)
}

/// Exactly one diagnostic: `code` over `text`, with `message` inside it.
fn assert_refused(raw: &str, code: &str, text: &str, message: &str) {
    let parsed = editor(raw);
    assert_eq!(
        codes(&parsed),
        vec![code],
        "{raw:?}: {:?}",
        parsed.diagnostics
    );
    let found = &parsed.diagnostics[0];
    let (start, end) = found.range.expect("range");
    assert_eq!(&raw[start..end], text, "{raw:?}");
    assert!(
        found.message.contains(message),
        "{raw:?}: {}",
        found.message
    );
}

#[test]
fn the_design_example_resolves_every_reference() {
    let raw = concat!(
        "Release @work^spring-clean@\n",
        "- Draft notes ^notes &review:brief\n",
        "- Proofread &-\n",
        "- Publish :ship &^approval\n",
        "- Get approval ^approval ~^notes|\"related to\"\n",
        "\n",
        "Notify team @ops &^ship",
    );
    assert_eq!(
        accepted(raw),
        BTreeMap::from([
            (row(0, 0), vec![("&review:brief".to_string(), None)]),
            (row(0, 1), vec![to("&-", row(0, 0), "notes")]),
            (row(0, 2), vec![to("&^approval", row(0, 3), "approval")]),
            (
                row(0, 3),
                vec![to("~^notes|\"related to\"", row(0, 0), "notes")]
            ),
            (item(1), vec![to("&^ship", row(0, 2), "ship")]),
        ])
    );
    assert!(editor(raw)
        .items
        .iter()
        .all(|item| item.dependency_target.is_none()
            || item.mode == EditorMode::Task));
}

#[test]
fn previous_is_the_bullet_above_and_skips_its_notes() {
    let raw = concat!(
        "Buy milk\n",
        "\n",
        "Plan @home^trip@\n",
        "- Book hotel\n",
        "  - near the sea\n",
        "  - [ ] with parking\n",
        "- Pack &-\n",
        "- Leave *- ~- ~~-|after\n",
    );
    assert_eq!(
        accepted(raw),
        BTreeMap::from([
            (row(1, 3), vec![to("&-", row(1, 0), "Book hotel")]),
            (
                row(1, 4),
                vec![
                    to("*-", row(1, 3), "Pack"),
                    to("~-", row(1, 3), "Pack"),
                    to("~~-|after", row(1, 3), "Pack"),
                ]
            ),
        ])
    );
}

#[test]
fn previous_never_leaves_the_project_or_crosses_structure() {
    for sigil in ["&", "*", "~", "~~"] {
        assert_refused(
            &format!("Buy milk\n\nPlan @home^trip@\n- Book {sigil}-\n- Pack"),
            "local_ref_no_previous",
            &format!("{sigil}-"),
            &format!(
                "`{sigil}-` depends on the previous task in this project, \
                 and this is its first bullet"
            ),
        );
        for (between, word) in [
            ("- **Ideas**\n  - note", "a section (\"**Ideas**\")"),
            ("- ^old", "a move of an existing task"),
            ("- :old", "a move of an existing task"),
            ("- ^^", "a move of an existing task"),
        ] {
            let raw = format!(
                "Plan @home^trip@\n- Book ^book\n{between}\n- Pack {sigil}-"
            );
            assert_refused(
                &raw,
                "local_ref_not_a_task",
                &format!("{sigil}-"),
                &format!(
                    "`{sigil}-` points to {word}, not a task — name an \
                     earlier task with `^id` and use `{sigil}^id`"
                ),
            );
        }
    }
    // A slot is refused in its own right, and is no target either.
    let slot = editor("Plan @home^trip@\n- Book ^book\n- %c\n- Pack &-");
    assert_eq!(codes(&slot), ["task_minting_slot", "local_ref_not_a_task"]);
    assert!(slot.diagnostics[1]
        .message
        .starts_with("`&-` points to a clipboard slot, not a task"));
    // A bold bullet with an ID or a checkbox is a task, not a section.
    let raw = "Plan @home^trip@\n- **Ideas** ^ideas\n  - note\n- Pack &-";
    assert_eq!(accepted(raw)[&row(0, 2)], [to("&-", row(0, 0), "ideas")]);
    let raw = "Plan @home^trip@\n- [ ] **Ideas**\n  - note\n- Pack &-";
    assert_eq!(
        accepted(raw)[&row(0, 2)],
        [to("&-", row(0, 0), "**Ideas**")]
    );
}

#[test]
fn previous_after_a_project_is_the_project_itself() {
    for (raw, span) in [
        ("Plan trip @home^trip@\n\nCall &-", "trip"),
        // A row's ID, a moved ID, and a seal on a bullet all sit after the
        // header; none of them is the project's own.
        (
            "Plan trip @home^trip@\n- Book ^book\n- ^old\n\nCall &-",
            "trip",
        ),
        (
            "Plan trip\n- Book ^book\n- Pack ^pack @home^trip@\n\nCall &-",
            "Plan trip",
        ),
    ] {
        assert_eq!(
            accepted(raw)[&item(1)],
            [to("&-", item(0), span)],
            "{raw:?}"
        );
        let parsed = editor(raw);
        let resolution = parsed.items[1].dependencies[0]
            .draft_resolution
            .as_ref()
            .expect("resolved");
        assert_eq!(resolution.text, "Plan trip", "{raw:?}");
        let span = resolution.span.expect("span");
        assert!(span.1 <= raw.find('\n').expect("line"), "{raw:?}");
    }
}

#[test]
fn anchors_reach_rows_in_both_directions_across_the_draft() {
    let raw = concat!(
        "Call bank @home^call &^pack\n",
        "\n",
        "Plan @home^trip@\n",
        "- Book ^book &^call\n",
        "- Pack :pack *^print\n",
        "\n",
        "Paper @work^paper@\n",
        "- Print ^print ~~^book\n",
        "- File ~^call",
    );
    assert_eq!(
        accepted(raw),
        BTreeMap::from([
            (item(0), vec![to("&^pack", row(1, 1), "pack")]),
            (row(1, 0), vec![to("&^call", item(0), "call")]),
            (row(1, 1), vec![to("*^print", row(2, 0), "print")]),
            (row(2, 0), vec![to("~~^book", row(1, 0), "book")]),
            (row(2, 1), vec![to("~^call", item(0), "call")]),
        ])
    );
}

#[test]
fn moved_reserved_and_slug_ids_are_not_anchors() {
    for raw in [
        "Plan @home^trip@\n- ^old\n- Pack &^old",
        "Plan @home^trip@\n- :old\n- Pack\n\nCall &^old",
        "Plan @home^trip@\n- Pack\n\nCall &^prj",
    ] {
        let named = &raw[raw.rfind('&').expect("reference")..];
        assert_refused(
            raw,
            "local_ref_unknown",
            named,
            &format!("no task in this capture has `{}`", &named[1..]),
        );
    }
    // The slug teaches `^prj`, unless a row really has that ID.
    let raw = "Plan @home^trip@\n- Pack &^trip";
    assert_refused(
        raw,
        "local_ref_unknown",
        "&^trip",
        "`@area^trip@` names the project note, whose task is `^prj`",
    );
    let raw = "Plan @home^trip@\n- Book ^trip\n- Pack &^trip";
    assert_eq!(accepted(raw)[&row(0, 1)], [to("&^trip", row(0, 0), "trip")]);
    // A slug is no suggestion either; a row's ID is.
    let raw = "Plan @home^trip@\n- Book ^hotel\n\nCall &^tripp";
    let message = &editor(raw).diagnostics[0].message;
    assert!(!message.contains("did you mean"), "{message}");
    let raw = "Plan @home^trip@\n- Book ^hotel\n\nCall &^hotl";
    assert_refused(
        raw,
        "local_ref_unknown",
        "&^hotl",
        "did you mean `^hotel`?",
    );
}

#[test]
fn ids_are_checked_in_the_note_each_task_lands_in() {
    // Rows live in the project's own note, so its parent keeps the ID.
    for raw in [
        "Pack @home^pack\n\nPlan @home^trip@\n- Pack ^pack",
        "Trip @home^trip\n\nPlan @home^trip@\n- Pack",
        "Plan @home^trip@\n- Pack ^pack\n\nMove @home^move@\n- Pack ^pack",
    ] {
        accepted(raw);
    }
    for (raw, text, message) in [
        (
            "Plan @home^spring-trip@\n- Pack ^pack\n\nPack @home_spring_trip^pack",
            "pack",
            "two tasks in this capture both request `^pack` in \
             `home_spring_trip.md` (items 1 and 2)",
        ),
        (
            "Plan @home^trip@\n- Pack\n\nPlan again @home^trip@\n- Book",
            "trip",
            "two projects in this capture both create `home_trip.md` (items \
             1 and 2)",
        ),
    ] {
        assert_refused(raw, "duplicate_capture_block_id", text, message);
    }
    // One project's repeated ID keeps its own diagnostic, and only that.
    assert_eq!(
        codes(&editor("Plan @home^trip@\n- Book ^a\n- Pack ^a")),
        vec!["duplicate_project_task_id"]
    );
    // An ID in two notes is legal until something names it.
    for raw in [
        "Pack @home^pack\n\nPlan @home^trip@\n- Pack ^pack\n- Go &^pack",
        "Plan @home^trip@\n- Pack ^pack\n\nMove @home^move@\n- Pack ^pack\n- Go &^pack",
    ] {
        assert_refused(
            raw,
            "local_ref_ambiguous",
            "&^pack",
            "`^pack` names 2 tasks in this capture",
        );
    }
}

#[test]
fn a_row_cannot_wait_on_itself() {
    for (raw, text) in [
        ("Plan @home^trip@\n- Book ^book &^book", "&^book"),
        ("Plan @home^trip@\n- Book *^book ^book", "*^book"),
        ("Plan @home^trip@\n- Pack\n- Book &- *-", "*-"),
    ] {
        assert_refused(
            raw,
            "local_ref_self",
            text,
            "\"Book\" cannot depend on itself",
        );
    }
    // The same pair over a named task is a two-task cycle.
    assert_refused(
        "Plan @home^trip@\n- Pack ^pack\n- Book &^pack *^pack",
        "local_dependency_cycle",
        "Book",
        "\"Pack\" -> \"Book\" -> \"Pack\"",
    );
}

#[test]
fn cycles_cross_rows_items_and_projects() {
    for (raw, path) in [
        (
            "Plan @home^trip@\n- A ^a &^b\n- B ^b &-",
            "\"A\" -> \"B\" -> \"A\"",
        ),
        (
            "Call @home^call &^a\n\nPlan @home^trip@\n- A ^a &^call",
            "\"Call\" -> \"A\" -> \"Call\"",
        ),
        (
            "One @home^one@\n- A ^a &^b\n\nTwo @home^two@\n- B ^b *^a &^a",
            "\"A\" -> \"B\" -> \"A\"",
        ),
    ] {
        let parsed = editor(raw);
        assert_eq!(codes(&parsed), vec!["local_dependency_cycle"], "{raw:?}");
        let message = &parsed.diagnostics[0].message;
        assert!(message.ends_with(path), "{raw:?}: {message}");
    }
    // Relations never schedule, so they close no cycle.
    accepted("Plan @home^trip@\n- A ^a &^b\n- B ^b ~^a ~~-");
    // Two rows may wait on one task, and a chain may fan in.
    accepted("Plan @home^trip@\n- A ^a\n- B ^b &-\n- C &^a &^b *^d\n- D ^d");
}

#[test]
fn a_project_cannot_wait_on_work_inside_it() {
    let note = "(a project's tasks wait while the project waits)";
    for (raw, path) in [
        // Through a top-level task that waits on a row.
        (
            "Plan @home^trip@\n- Book ^book\n\nCall *- &^book",
            "\"Plan\" -> \"Call\" -> \"Book\" -> \"Plan\"",
        ),
        // Directly on a task filed into the project's own note.
        (
            "Plan @home^trip@\n\nCall *- @home_trip",
            "\"Plan\" -> \"Call\" -> \"Plan\"",
        ),
        // Through a sub-project's row.
        (
            "Plan @home^trip@\n\nCall *- &^fly\n\nSub @home_trip^sub@\n- Fly ^fly",
            "\"Plan\" -> \"Call\" -> \"Fly\" -> \"Sub\" -> \"Plan\"",
        ),
    ] {
        let parsed = editor(raw);
        assert_eq!(codes(&parsed), vec!["local_dependency_cycle"], "{raw:?}");
        let message = &parsed.diagnostics[0].message;
        assert!(
            message.ends_with(&format!("{path} {note}")),
            "{raw:?}: {message}"
        );
    }
    // Waiting on the project, or on a row of another one, is fine.
    accepted("Plan @home^trip@\n- Book ^book\n\nCall &- &^book");
    accepted("One @home^one@\n\nCall *- &^b\n\nTwo @home^two@\n- B ^b\n- C *-");
}

#[test]
fn colon_shorthand_offers_the_row_that_has_the_id() {
    for (raw, replacement) in [
        ("Plan @home^trip@\n- Book ^book\n- Pack &:book", "&^book"),
        ("Plan @home^trip@\n- Pack *:book\n- Book ^book", "*^book"),
        (
            "Plan @home^trip@\n- Book ^book\n\nCall ~^home:book",
            "~^book",
        ),
    ] {
        let parsed = editor(raw);
        assert_eq!(parsed.diagnostics.len(), 1, "{:?}", parsed.diagnostics);
        let rewrite = parsed.diagnostics[0].rewrite.as_ref().expect("rewrite");
        assert_eq!(rewrite.replacement, replacement, "{raw:?}");
        let mut fixed = raw.to_string();
        fixed.replace_range(rewrite.start..rewrite.end, replacement);
        accepted(&fixed);
    }
    for id in ["trip", "old"] {
        let raw = format!("Plan @home^trip@\n- ^old\n- Pack &:{id}");
        let parsed = editor(&raw);
        assert!(
            parsed.diagnostics[0].rewrite.is_none(),
            "{raw:?}: {:?}",
            parsed.diagnostics
        );
    }
}

#[test]
fn resolved_spans_cover_exact_bytes() {
    for (target, title) in [
        ("Réserver l'hôtel 🏨", "Réserver l'hôtel 🏨"),
        ("[ ] Größe prüfen", "Größe prüfen"),
        ("%s2 Book hotel %p1", "Book hotel"),
        ("Book hotel &home:milk *home:bank", "Book hotel"),
        ("Ask \\&home:milk", "Ask \\&home:milk"),
        ("Book `a &b` &home:milk", "Book `a &b`"),
        ("Book %s2 now", "Book %s2 now"),
    ] {
        for newline in ["\n", "\r\n"] {
            let raw = format!(
                "Año @home^trip@{newline}- Première{newline}- {target}{newline}  - nöte{newline}- Pack &-{newline}"
            );
            let found = resolved(&raw);
            assert_eq!(
                found[&row(0, 3)],
                [to("&-", row(0, 1), title)],
                "{raw:?}: {:?}",
                editor(&raw).diagnostics
            );
        }
    }
    // An ID wins over the title wherever it sits in the marker run, and a
    // seal on the row's own line stays out of both.
    for target in [
        "Größe ^size",
        "Größe &home:milk :size %s2",
        "Größe ^size @home^trip@",
    ] {
        let sealed = target.contains('@');
        let raw = format!(
            "Año{}\r\n- {target}\r\n- Pack &-\r\n\r\nCall &^size",
            if sealed { "" } else { " @home^trip@" }
        );
        let found = accepted(&raw);
        assert_eq!(found[&row(0, 1)], [to("&-", row(0, 0), "size")], "{raw:?}");
        assert_eq!(found[&item(1)], [to("&^size", row(0, 0), "size")]);
    }
    let raw = "Año\n- Größe @home^trip@ &home:milk\n- Pack &-";
    assert_eq!(accepted(raw)[&row(0, 1)], [to("&-", row(0, 0), "Größe")]);
}

#[test]
fn identical_titles_stay_apart() {
    let raw = "Plan @home^trip@\n- Call\n- Call &-\n- Call *-\n- Call ~-";
    let first = raw.find("Call").expect("title");
    let parsed = editor(raw);
    let project = &parsed.items[0];
    let found = [
        &project.dependencies[0].draft_resolution,
        &project.blocked_tasks[0].draft_resolution,
        &project.relations[0].draft_resolution,
    ];
    let spans: Vec<_> = found
        .iter()
        .map(|resolution| {
            let resolution = resolution.as_ref().expect("resolved");
            (resolution.sub_bullet, resolution.span.expect("span").0)
        })
        .collect();
    let starts: Vec<usize> =
        raw.match_indices("- Call").map(|(at, _)| at + 2).collect();
    assert_eq!(starts[0], first);
    assert_eq!(
        spans,
        [
            (Some(0), starts[0]),
            (Some(1), starts[1]),
            (Some(2), starts[2])
        ]
    );
}

#[test]
fn unfinished_rows_keep_the_projects_other_references() {
    for tail in ["- Later ^", "- Later &", "- ^"] {
        let raw = format!(
            "Plan @home^trip@\n- Book ^book\n- Pack &^book &-\n{tail}\n\nCall &^book"
        );
        let found = resolved(&raw);
        let book = |raw| to(raw, row(0, 0), "book");
        assert!(
            !codes(&editor(&raw)).contains(&"local_ref_unknown"),
            "{raw:?}: {:?}",
            editor(&raw).diagnostics
        );
        assert_eq!(found[&row(0, 1)], [book("&^book"), book("&-")], "{raw:?}");
        assert_eq!(found[&item(1)], [book("&^book")], "{raw:?}");
    }
}

#[test]
fn other_items_bullets_are_not_draft_tasks() {
    for raw in [
        "Plan @home^trip\n- Book ^book\n\nCall &^book",
        "Plan\n- Book ^book\n\nCall &^book",
    ] {
        assert!(
            codes(&editor(raw)).contains(&"local_ref_unknown"),
            "{raw:?}: {:?}",
            editor(raw).diagnostics
        );
    }
}

#[test]
fn templates_expand_to_the_same_rows_as_the_literal_draft() {
    let rows = |raw: &str| -> Vec<Vec<_>> {
        execute_draft(raw)
            .unwrap_or_else(|error| panic!("{raw:?}: {error}"))
            .items
            .iter()
            .map(|item| {
                item.parsed
                    .sub_bullets
                    .iter()
                    .map(|bullet| {
                        let owned = bullet.relationships.as_deref();
                        (
                            bullet.body.clone(),
                            bullet.task_id.clone(),
                            structural_row_word(bullet),
                            owned
                                .iter()
                                .flat_map(|owned| {
                                    owned
                                        .dependencies
                                        .iter()
                                        .chain(&owned.blocked_tasks)
                                })
                                .map(|entry| entry.draft_ref.clone())
                                .collect::<Vec<_>>(),
                        )
                    })
                    .collect()
            })
            .collect()
    };
    let template = "Plan {0} @home^{0}@ %t\n- Book ^book-{0}\n- Pack &- *^go-{0}\n- Go ^go-{0}\n\none\ntwo";
    let literal = ["one", "two"]
        .map(|name| {
            format!(
                "Plan {name} @home^{name}@\n- Book ^book-{name}\n- Pack &- *^go-{name}\n- Go ^go-{name}"
            )
        })
        .join("\n\n");
    assert_eq!(rows(template), rows(&literal));
    assert_eq!(rows(template).len(), 2);
}
