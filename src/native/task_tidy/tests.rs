use std::path::Path;

use super::*;

fn settings() -> NoteTaskSettings {
    note_tasks::read_settings(Path::new("/no-bob-vault"))
}

fn note(lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn tidied(contents: &str) -> NoteTidy {
    let pass = tidy_note(contents, &settings());
    if let Some(after) = &pass.updated {
        content_preserved(
            contents,
            after,
            pass.drawers_created(),
            &pass.line_repairs(),
        )
        .expect("content preserved");
        settled(after, &settings()).expect("settled after one pass");
        assert_eq!(
            tidy_note(after, &settings()),
            NoteTidy {
                open_tasks: pass.open_tasks,
                updated: None,
                repairs: Vec::new(),
            },
            "a second pass reports nothing"
        );
    }
    pass
}

#[test]
fn a_canonical_note_plans_nothing() {
    let contents = note(&[
        "## Tasks",
        "- [ ] #task Ship the exporter ^export",
        "\t- ⛓️ **DEPENDS ON:** [[#^parser]]",
        "\t- [ ] Handles supported inputs",
        "\t\t- [ ] Handles Windows files",
        "\t- **Notes**",
        "\t\t- Morgan reported the original issue.",
        "- [ ] #task Plain task",
        "\t- a loose note",
    ]);
    let pass = tidied(&contents);
    assert_eq!(pass.open_tasks, 2);
    assert_eq!(pass.updated, None);
    assert!(pass.repairs.is_empty());
}

#[test]
fn a_req_owning_task_files_loose_notes_under_new_notes() {
    let contents = note(&[
        "- [ ] #task Ship the exporter ^export",
        "\t- Morgan reported the original issue.",
        "\t- [ ] Handles supported inputs",
        "\t\t- Fixture: windows.csv",
        "\t- ⛓️ **DEPENDS ON:** [[#^parser]]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Ship the exporter ^export",
                "\t- ⛓️ **DEPENDS ON:** [[#^parser]]",
                "\t- [ ] Handles supported inputs",
                "\t\t- Fixture: windows.csv",
                "\t- **Notes**",
                "\t\t- Morgan reported the original issue.",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 1);
    let repair = &pass.repairs[0];
    assert_eq!(repair.line_index, 0);
    assert_eq!(repair.text, "Ship the exporter");
    assert_eq!(repair.block_id.as_deref(), Some("export"));
    assert_eq!(repair.notes_filed, 1);
    assert!(repair.notes_created);
    assert!(repair.moves >= 1);
    assert_eq!(repair.before.len(), 5);
    assert_eq!(repair.after.len(), 6);
    assert_eq!(repair.after[4], "\t- **Notes**");
}

/// An ALL-CAPS `NOTES` header is ordinary content: tidy files it and the
/// loose note under a new bold header, never respelling the legacy line.
#[test]
fn legacy_caps_header_files_as_an_ordinary_note_under_new_notes() {
    let contents = note(&[
        "- [ ] #task Ship the exporter ^export",
        "\t- [ ] Handles supported inputs",
        "\t- NOTES",
        "\t\t- first entry",
        "\t- a loose note",
    ]);
    let pass = tidied(&contents);
    let updated = pass.updated.as_deref().expect("loose note files");
    assert_eq!(
        updated,
        note(&[
            "- [ ] #task Ship the exporter ^export",
            "\t- [ ] Handles supported inputs",
            "\t- **Notes**",
            "\t\t- NOTES",
            "\t\t\t- first entry",
            "\t\t- a loose note",
        ])
        .as_str()
    );
    assert!(updated.contains("\t- NOTES\n"));
    assert_eq!(pass.drawers_created(), 1);
    let repair = &pass.repairs[0];
    assert_eq!(repair.notes_filed, 2);
    assert!(repair.notes_created);
}

#[test]
fn closed_tasks_are_history_and_never_tidied() {
    let contents = note(&[
        "- [x] #task Shipped ✅ 2026-11-20",
        "\t- 🛠️ **WORK LOG**",
        "\t\t- *2026-11-20* — done",
        "\t- a note after the log",
        "- [-] #task Dropped",
        "\t- a note",
        "\t- [ ] a req after the note",
    ]);
    let pass = tidied(&contents);
    assert_eq!(pass.open_tasks, 0);
    assert_eq!(pass.updated, None);
}

#[test]
fn a_task_with_no_reqs_only_moves_logs_and_links() {
    let contents = note(&[
        "- [ ] #task Plain task",
        "\t- 🛠️ **WORK LOG**",
        "\t\t- *2026-11-20* — started",
        "\t- FUTURE WORK",
        "\t\t- later",
        "\t- a loose note after the drawer",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Plain task",
                "\t- FUTURE WORK",
                "\t\t- later",
                "\t- a loose note after the drawer",
                "\t- 🛠️ **WORK LOG**",
                "\t\t- *2026-11-20* — started",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs[0].notes_filed, 0);
    assert!(!pass.repairs[0].notes_created);
}

#[test]
fn every_open_task_in_a_note_is_repaired_with_shifted_lines() {
    let contents = note(&[
        "- [ ] #task First",
        "\t- first note",
        "\t- [ ] first req",
        "- [ ] #task Canonical",
        "\t- fine",
        "- [ ] #task Second",
        "\t- second note",
        "\t- [ ] second req",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task First",
                "\t- [ ] first req",
                "\t- **Notes**",
                "\t\t- first note",
                "- [ ] #task Canonical",
                "\t- fine",
                "- [ ] #task Second",
                "\t- [ ] second req",
                "\t- **Notes**",
                "\t\t- second note",
            ])
            .as_str()
        )
    );
    let lines: Vec<usize> = pass
        .repairs
        .iter()
        .map(|repair| repair.line_index)
        .collect();
    assert_eq!(lines, [0, 6], "lines are where the tasks sit after tidy");
    assert_eq!(pass.open_tasks, 3);
}

#[test]
fn a_nested_subtask_is_repaired_after_its_parent_moves_it() {
    let contents = note(&[
        "- [ ] #task Parent",
        "\t- 🛠️ **WORK LOG**",
        "\t\t- *2026-11-20* — started",
        "\t- [ ] #task Child",
        "\t\t- child note",
        "\t\t- [ ] child req",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Parent",
                "\t- [ ] #task Child",
                "\t\t- [ ] child req",
                "\t\t- **Notes**",
                "\t\t\t- child note",
                "\t- 🛠️ **WORK LOG**",
                "\t\t- *2026-11-20* — started",
            ])
            .as_str()
        )
    );
    let repaired: Vec<(&str, usize)> = pass
        .repairs
        .iter()
        .map(|repair| (repair.text.as_str(), repair.line_index))
        .collect();
    assert_eq!(repaired, [("Parent", 0), ("Child", 1)]);
}

#[test]
fn a_req_owning_prj_files_loose_notes_under_the_notes_section() {
    let contents = note(&[
        "---",
        "type: \"[[project]]\"",
        "---",
        "- [ ] #task #prj Pk root ^prj",
        "\t- [ ] hand req",
        "\t- loose",
        "\t\t- nested",
        "",
        "## Tasks",
        "- [ ] #task Row a",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "---",
                "type: \"[[project]]\"",
                "---",
                "- [ ] #task #prj Pk root ^prj",
                "\t- [ ] hand req",
                "",
                "## Tasks",
                "- [ ] #task Row a",
                "",
                "## Notes",
                "",
                "- loose",
                "\t- nested",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 1);
    assert_eq!(pass.repairs[0].notes_filed, 1);
    assert!(pass.repairs[0].notes_created);
}

#[test]
fn crlf_notes_keep_their_endings() {
    let contents = "- [ ] #task Crlf\r\n\t- a note\r\n\t- [ ] a req\r\n";
    let pass = tidied(contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            "- [ ] #task Crlf\r\n\t- [ ] a req\r\n\t- **Notes**\r\n\t\t- a note\r\n"
        )
    );
}

#[test]
fn content_check_refuses_dropped_or_invented_lines() {
    let before = note(&["- [ ] #task T", "\t- a", "\t- b"]);
    assert!(content_preserved(&before, &before, 0, &[]).is_ok());
    let dropped = note(&["- [ ] #task T", "\t- a"]);
    assert!(content_preserved(&before, &dropped, 0, &[])
        .unwrap_err()
        .contains("drop"));
    let invented = note(&["- [ ] #task T", "\t- a", "\t- b", "\t- c"]);
    assert!(content_preserved(&before, &invented, 0, &[])
        .unwrap_err()
        .contains("add"));
    let with_notes =
        note(&["- [ ] #task T", "\t- **Notes**", "\t\t- a", "\t\t- b"]);
    assert!(content_preserved(&before, &with_notes, 1, &[]).is_ok());
    assert!(content_preserved(&before, &with_notes, 0, &[]).is_err());
    let with_section = note(&[
        "- [ ] #task #prj Pk root ^prj",
        "\t- [ ] a req",
        "",
        "## Notes",
        "",
        "- a",
        "- b",
    ]);
    let before_prj = note(&[
        "- [ ] #task #prj Pk root ^prj",
        "\t- [ ] a req",
        "\t- a",
        "\t- b",
    ]);
    assert!(content_preserved(&before_prj, &with_section, 1, &[]).is_ok());
    assert!(content_preserved(&before_prj, &with_section, 0, &[]).is_err());
    let bullet =
        note(&["- [ ] #task T", "\t- ```sase", "\t  recipe", "\t  ```"]);
    let bare = note(&["- [ ] #task T", "\t```sase", "\trecipe", "\t```"]);
    assert!(content_preserved(&bullet, &bare, 0, &[]).is_ok());
    let empty = note(&["- [ ] #task T", "\t```sase", "\t```"]);
    let omitted = note(&["- [ ] #task T"]);
    assert!(content_preserved(&empty, &omitted, 0, &[]).is_ok());
}

#[test]
fn tidy_normalizes_bullet_sase_and_omits_empty_fences() {
    let contents = note(&[
        "- [ ] #task Draft ^draft",
        "\t- ```SASE",
        "\t  recipe",
        "\t  ```",
        "- [ ] #task Empty ^empty",
        "\t```sase",
        "\t```",
        "- [ ] #task Keep ^keep",
        "\t```sase",
        "\talready canonical",
        "\t```",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Draft ^draft",
                "\t```sase",
                "\trecipe",
                "\t```",
                "- [ ] #task Empty ^empty",
                "- [ ] #task Keep ^keep",
                "\t```sase",
                "\talready canonical",
                "\t```",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 2);
}

#[test]
fn fenced_lookalikes_are_not_tasks() {
    let contents = note(&[
        "```",
        "- [ ] #task Example",
        "\t- note",
        "\t- [ ] req",
        "```",
    ]);
    let pass = tidied(&contents);
    assert_eq!(pass.open_tasks, 0);
    assert_eq!(pass.updated, None);
}

#[test]
fn open_task_lines_repair_their_minute_companions() {
    let contents = note(&[
        "- [ ] #task Reopened [closed_at:: 2026-12-14T19:42] [created::2026-12-14] ^reopened",
        "- [ ] #task Stale host [created_at:: 2026-12-14T19:15] [fresh:: 2026-12-14] [created::2026-12-14] ^stale",
        "- [ ] #task Edited date [created_at:: 2026-12-13T09:00] [created::2026-12-14]",
        "- [ ] #task Already canonical [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Reopened [created::2026-12-14] ^reopened",
                "- [ ] #task Stale host [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^stale",
                "- [ ] #task Edited date [created::2026-12-14]",
                "- [ ] #task Already canonical [fresh:: 2026-12-14] [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
            ])
            .as_str()
        )
    );
    let summary: Vec<(usize, Vec<String>)> = pass
        .repairs
        .iter()
        .map(|repair| {
            (
                repair.line_index,
                repair
                    .instant_fixes()
                    .iter()
                    .map(|fix| {
                        format!("{} {}", fix.key.as_str(), fix.action.as_str())
                    })
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (0, vec!["closed_at dropped".to_string()]),
            (1, vec!["created_at placed".to_string()]),
            (2, vec!["created_at dropped".to_string()]),
        ]
    );
    assert!(pass.repairs.iter().all(|repair| repair.moves == 0));
    assert_eq!(
        pass.repairs[0].before,
        vec!["- [ ] #task Reopened [closed_at:: 2026-12-14T19:42] [created::2026-12-14] ^reopened"]
    );
    assert_eq!(
        pass.repairs[0].after,
        vec!["- [ ] #task Reopened [created::2026-12-14] ^reopened"]
    );
}

#[test]
fn closed_task_lines_keep_their_minute_companions() {
    let contents = note(&[
        "- [x] #task Done [created::2026-12-14] [created_at:: 2026-12-14T19:15] [completion:: 2026-12-14]",
        "- [-] #task Dropped [closed_at:: 2026-12-13T08:03] [cancelled:: 2026-12-14]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(pass.open_tasks, 0);
    assert_eq!(pass.updated, None, "history is never rewritten");
    assert!(pass.repairs.is_empty());
}

#[test]
fn one_repair_covers_a_task_line_and_its_block() {
    let contents = note(&[
        "- [ ] #task Ship [created::2026-12-14] [created_at:: 2026-12-14T19:15] ^ship",
        "\t- Morgan reported the original issue.",
        "\t- [ ] Handles supported inputs",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Ship [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ship",
                "\t- [ ] Handles supported inputs",
                "\t- **Notes**",
                "\t\t- Morgan reported the original issue.",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 1);
    let repair = &pass.repairs[0];
    assert_eq!(repair.notes_filed, 1);
    assert!(repair.notes_created);
    assert_eq!(repair.instant_fixes().len(), 1);
    assert_eq!(
        repair.before[0],
        "- [ ] #task Ship [created::2026-12-14] [created_at:: 2026-12-14T19:15] ^ship"
    );
    assert_eq!(
        repair.after[0],
        "- [ ] #task Ship [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ship"
    );
}

#[test]
fn content_check_accepts_only_minute_field_rewrites() {
    let before = note(&[
        "- [ ] #task T [closed_at:: 2026-12-14T19:42] [created::2026-12-14]",
    ]);
    let after = note(&["- [ ] #task T [created::2026-12-14]"]);
    let repair = |from: &str, to: &str| LineRepair {
        before: from.to_string(),
        after: to.to_string(),
        fixes: Vec::new(),
    };
    assert!(content_preserved(&before, &after, 0, &[]).is_err());
    assert!(content_preserved(
        &before,
        &after,
        0,
        &[repair(before.trim_end(), after.trim_end())]
    )
    .is_ok());
    let retitled = note(&["- [ ] #task Renamed [created::2026-12-14]"]);
    assert!(content_preserved(
        &before,
        &retitled,
        0,
        &[repair(before.trim_end(), retitled.trim_end())]
    )
    .unwrap_err()
    .contains("minute or leaked recurring fields"));
}

#[test]
fn open_recurring_lines_strip_leaked_occurrence_fields() {
    let contents = note(&[
        "- [ ] #task Pay salary [repeat:: every month] [fresh:: 2026-10-01] [keeps:: 2] [unblocked:: 2026-09-15] [created_at:: 2026-09-01T09:00] [scheduled:: 2026-10-01] [created:: 2026-09-01]",
        "- [ ] #task Ordinary [fresh:: 2026-10-01] [created:: 2026-09-01]",
        "- [x] #task Closed pay [repeat:: every month] [fresh:: 2026-09-01] [scheduled:: 2026-09-01] [completion:: 2026-09-01]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Pay salary [repeat:: every month] [scheduled:: 2026-10-01] [created:: 2026-09-01]",
                "- [ ] #task Ordinary [fresh:: 2026-10-01] [created:: 2026-09-01]",
                "- [x] #task Closed pay [repeat:: every month] [fresh:: 2026-09-01] [scheduled:: 2026-09-01] [completion:: 2026-09-01]",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 1);
    let repair = &pass.repairs[0];
    assert_eq!(
        repair.stale_fields,
        vec!["fresh", "keeps", "unblocked", "created_at"]
    );
    assert!(repair.moves == 0);
}

#[test]
fn content_check_accepts_stripped_recurring_fields() {
    let before = note(&[
        "- [ ] #task Pay [repeat:: every month] [fresh:: 2026-10-01] [scheduled:: 2026-10-01]",
    ]);
    let after = note(&[
        "- [ ] #task Pay [repeat:: every month] [scheduled:: 2026-10-01]",
    ]);
    let repair = |from: &str, to: &str| LineRepair {
        before: from.to_string(),
        after: to.to_string(),
        fixes: Vec::new(),
    };
    assert!(content_preserved(
        &before,
        &after,
        0,
        &[repair(before.trim_end(), after.trim_end())]
    )
    .is_ok());
    let ordinary_before = note(&["- [ ] #task Ordinary [fresh:: 2026-10-01]"]);
    let ordinary_after = note(&["- [ ] #task Ordinary"]);
    assert!(content_preserved(
        &ordinary_before,
        &ordinary_after,
        0,
        &[repair(
            ordinary_before.trim_end(),
            ordinary_after.trim_end()
        )]
    )
    .unwrap_err()
    .contains("minute or leaked recurring fields"));
}

#[test]
fn open_owners_repair_their_req_birth_minutes() {
    let contents = note(&[
        "- [ ] #task Ship [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ship",
        "\t- [ ] Valid [created_at:: 2026-12-15T12:24]",
        "\t- [ ] Moved ^m1 [created_at:: 2026-12-15T12:24]",
        "\t- [ ] Twice [created_at:: 2026-12-15T12:30] [created_at:: 2026-12-15T12:30]",
        "\t\t- [ ] Nested [created_at:: soon]",
        "\t- [-] Dropped [closed_at:: 2026-12-15T13:00] [created_at:: 2026-12-15T12:40]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Ship [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ship",
                "\t- [ ] Valid [created_at:: 2026-12-15T12:24]",
                "\t- [ ] Moved [created_at:: 2026-12-15T12:24] ^m1",
                "\t- [ ] Twice [created_at:: 2026-12-15T12:30]",
                "\t\t- [ ] Nested",
                "\t- [-] Dropped [closed_at:: 2026-12-15T13:00]",
            ])
            .as_str()
        )
    );
    assert_eq!(pass.repairs.len(), 1);
    let repair = &pass.repairs[0];
    assert!(repair.instant_fixes().is_empty());
    assert_eq!(repair.minutes_repaired(), 4);
    let reqs: Vec<(usize, &str, &str, &str)> = repair
        .req_minutes
        .iter()
        .map(|req| {
            (
                req.line_index,
                req.text.as_str(),
                req.fix.code.as_str(),
                req.fix.action.as_str(),
            )
        })
        .collect();
    assert_eq!(
        reqs,
        [
            (2, "Moved", "req_time_misplaced", "placed"),
            (3, "Twice", "req_time_duplicate", "placed"),
            (4, "Nested", "req_time_malformed", "dropped"),
            (
                5,
                "Dropped [closed_at:: 2026-12-15T13:00]",
                "req_time_with_closed_at",
                "dropped"
            ),
        ]
    );
    assert_eq!(
        repair.req_minutes[0].before,
        "\t- [ ] Moved ^m1 [created_at:: 2026-12-15T12:24]"
    );
    assert_eq!(
        repair.req_minutes[0].after,
        "\t- [ ] Moved [created_at:: 2026-12-15T12:24] ^m1"
    );
}

#[test]
fn closed_owners_keep_their_req_birth_minutes() {
    let contents = note(&[
        "- [x] #task Done [created::2026-12-14] [completion:: 2026-12-15]",
        "\t- [ ] Moved ^m1 [created_at:: 2026-12-15T12:24]",
        "\t- [ ] Broken [created_at:: soon]",
        "- [-] #task Cancelled [cancelled:: 2026-12-15]",
        "\t- [ ] Twice [created_at:: 2026-12-15T12:30] [created_at:: 2026-12-15T12:31]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(pass.open_tasks, 0);
    assert_eq!(pass.updated, None, "history is never rewritten");
}

#[test]
fn req_repair_and_block_order_repair_land_in_one_pass() {
    let contents = note(&[
        "- [ ] #task Ship [created::2026-12-14] ^ship",
        "\t- Morgan reported the original issue.",
        "\t- [ ] Handles CRLF ^crlf [created_at:: 2026-12-15T12:24]",
        "\t- note-like [created_at:: soon]",
    ]);
    let pass = tidied(&contents);
    assert_eq!(
        pass.updated.as_deref(),
        Some(
            note(&[
                "- [ ] #task Ship [created::2026-12-14] ^ship",
                "\t- [ ] Handles CRLF [created_at:: 2026-12-15T12:24] ^crlf",
                "\t- **Notes**",
                "\t\t- Morgan reported the original issue.",
                "\t\t- note-like [created_at:: soon]",
            ])
            .as_str()
        )
    );
    let repair = &pass.repairs[0];
    assert_eq!(repair.notes_filed, 2);
    assert_eq!(repair.req_minutes.len(), 1, "a note bullet is never a req");
    assert_eq!(repair.req_minutes[0].line_index, 2);
}
