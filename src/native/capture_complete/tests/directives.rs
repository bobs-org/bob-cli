use super::{
    super::model::{Candidates, SCHEMA_VERSION},
    result, write_file, TempDir,
};
use crate::native::{
    capture_language::{self, CompletionContext},
    env::{self, TestEnvGuard},
};
use std::{ffi::OsStr, path::Path};

fn directive_rows(
    root: &Path,
    raw: &str,
) -> Vec<super::super::model::DirectiveCandidate> {
    directive_rows_at(root, raw, raw.len())
}

fn directive_rows_at(
    root: &Path,
    raw: &str,
    cursor: usize,
) -> Vec<super::super::model::DirectiveCandidate> {
    let value = result(root, raw, cursor);
    assert_eq!(value.context, Some(CompletionContext::Directive));
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };
    rows
}

fn task_priority_config(root: &Path) -> std::path::PathBuf {
    let path = root.join("config.yml");
    write_file(
        &path,
        concat!(
            "properties:\n",
            "  - name: Priority\n",
            "    values: priority\n",
            "    schedules: scheduled\n",
            "    levels:\n",
            "      - label: Urgent\n",
            "        value: high\n",
            "        min_days: 1\n",
            "        max_days: 2\n",
            "      - label: Later\n",
            "        value: low\n",
            "        min_days: 4\n",
            "        max_days: 8\n",
        ),
    );
    path
}

fn write_existing_task(root: &Path, line: &str) {
    super::write_settings(root);
    write_file(&root.join("jobs.md"), line);
}

fn configured_result(
    root: &Path,
    raw: &str,
) -> super::super::model::CaptureCompleteResult {
    crate::native::capture_complete::engine::build_result(
        root,
        raw,
        raw.len(),
        false,
        false,
    )
    .expect("configured completion result")
}

#[test]
fn bare_percent_opens_ordered_directive_menu_with_no_initial_selection() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-menu");
    let raw = "Remember this %";
    let value = result(temp.path(), raw, raw.len());

    assert_eq!(value.schema_version, SCHEMA_VERSION);
    assert_eq!(value.grammar, capture_language::GRAMMAR_REVISION);
    assert_eq!(value.context, Some(CompletionContext::Directive));
    assert_eq!(value.query.as_deref(), Some(""));
    assert_eq!(value.initial_selection, Some("none"));
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };
    assert_eq!(
        rows.iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%f", "%s", "%z", "%p", "%o", "%sase:"]
    );
    assert!(rows[..3].iter().all(|row| row.group == Some("item")));
    assert!(rows[3..].iter().all(|row| row.group == Some("task")));
    assert!(rows[0].disabled_reason.is_none());
    assert!(rows[1].disabled_reason.is_some());
    assert_eq!(rows[0].replacement, "%c");
    let sase = rows.iter().find(|row| row.token == "%sase:").unwrap();
    assert_eq!(sase.name, "SASE recipe");
    assert_eq!(sase.summary, "Save a recipe on this task");
    assert_eq!(
        sase.detail.as_deref(),
        Some("Type %sa to start. Writes the recipe on its own indented line.")
    );
    assert_eq!(sase.kind, Some("directive"));
    assert_eq!(sase.replacement, "\n  %sase: ");
    assert!(sase.continuation.is_none());
    assert_eq!(sase.cursor_after, raw.len() + "\n  %sase: ".len() - 1);
}

#[test]
fn non_task_items_omit_the_task_group_from_the_bare_percent_menu() {
    let temp = TempDir::new("bob-cli-capture-complete-non-task-percent");
    let rows = directive_rows(temp.path(), "https://example.com/article %");
    assert_eq!(
        rows.iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%l"]
    );
    assert!(rows.iter().all(|row| row.group == Some("item")));
    assert!(rows.iter().all(|row| {
        !["%f", "%s", "%z", "%p", "%o"].contains(&row.token.as_str())
    }));
}

#[test]
fn task_directive_menu_groups_rows_and_carries_continuation_metadata() {
    let temp = TempDir::new("bob-cli-capture-complete-task-directive-menu");
    write_existing_task(temp.path(), "- [*] #task Later ^later\n");
    let config = task_priority_config(temp.path());
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-11-30 12:00:00"))),
    ]);
    let raw = "@jobs:later %";
    let value = crate::native::capture_complete::engine::build_result(
        temp.path(),
        raw,
        raw.len(),
        false,
        false,
    )
    .expect("task directive menu");
    assert_eq!(value.initial_selection, Some("none"));
    let Candidates::Directive(rows) = &value.candidates else {
        panic!("expected directive rows");
    };
    assert_eq!(
        rows.iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%f", "%s", "%z", "%p", "%o"]
    );
    assert!(rows[..3].iter().all(|row| row.group == Some("item")));
    assert!(rows[3..].iter().all(|row| row.group == Some("task")));
    for row in &rows[3..] {
        if row.token == "%o" {
            // This colon link retains its existing behavior, so the
            // resolver's shape step disables the Tag row.
            assert_eq!(row.kind, Some("task_tag"));
            assert!(row.continuation.is_none());
            assert_eq!(
                row.disabled_reason.as_deref(),
                Some(
                    "`%o:` tags a new task; this item edits an existing task — press `g` on its Task Card (or edit the line) to add the tag"
                )
            );
            assert!(row.replacement.is_empty());
            continue;
        }
        assert_eq!(row.kind, Some("directive"));
        if row.disabled_reason.is_none() {
            assert_eq!(row.replacement, row.token);
            assert_eq!(
                row.continuation
                    .as_ref()
                    .map(|continuation| continuation.cursor),
                Some(row.cursor_after)
            );
            assert_eq!(
                row.continuation
                    .as_ref()
                    .map(|continuation| continuation.next_missing_field),
                Some(false)
            );
        }
    }
    let json = serde_json::to_value(&value).expect("completion JSON");
    let snooze_row = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["token"] == "%z")
        .unwrap();
    assert_eq!(snooze_row["group"], "task");
    assert_eq!(snooze_row["kind"], "directive");
    assert_eq!(snooze_row["continuation"]["next_missing_field"], false);

    let shell =
        super::super::shell::shell_completion(temp.path(), raw, raw.len())
            .expect("shell result")
            .expect("task directive completion");
    assert!(shell
        .rows
        .iter()
        .filter(|row| ["%f", "%s", "%z", "%p"]
            .iter()
            .any(|token| row.full.ends_with(token)))
        .all(|row| row.nospace));
    assert!(shell.rows.iter().any(|row| row.full == "%z"));
    let expected = rows
        .iter()
        .filter(|row| {
            row.disabled_reason.is_none() && !row.replacement.is_empty()
        })
        .map(|row| row.replacement.trim_end().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        shell
            .rows
            .iter()
            .map(|row| row.full.as_str())
            .collect::<Vec<_>>(),
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn directive_detail_stages_echo_schedule_and_priority_choices() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-details");
    let config = task_priority_config(temp.path());
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-11-30 12:00:00"))),
    ]);

    let fresh = configured_result(temp.path(), "- [ ] #task Draft a plan %f");
    let Candidates::Directive(fresh_rows) = fresh.candidates else {
        panic!("expected Fresh rows");
    };
    assert_eq!(
        fresh_rows
            .iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%f", "%f0"]
    );
    assert_eq!(fresh.initial_selection, Some("none"));
    assert!(fresh_rows.iter().all(|row| row.group == Some("task")));
    assert!(fresh_rows.iter().all(|row| row.kind == Some("fresh")));

    let schedule =
        configured_result(temp.path(), "- [ ] #task Draft a plan %s4");
    let Candidates::Directive(schedule_rows) = schedule.candidates else {
        panic!("expected Schedule rows");
    };
    assert_eq!(schedule_rows[0].token, "%s4");
    assert!(schedule_rows[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("2026-12-04"));
    assert_eq!(schedule_rows[0].replacement, "%s4");

    let today = configured_result(temp.path(), "- [ ] #task Draft a plan %s0");
    let Candidates::Directive(today_rows) = today.candidates else {
        panic!("expected today Schedule row");
    };
    assert_eq!(today_rows.len(), 1);
    assert!(today_rows[0].summary.contains("Schedule today"));
    assert!(today_rows[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("does not defer"));

    let priority =
        configured_result(temp.path(), "- [ ] #task Draft a plan %p2");
    let Candidates::Directive(priority_rows) = priority.candidates else {
        panic!("expected Priority rows");
    };
    assert_eq!(priority_rows[0].token, "%p2");
    assert_eq!(priority_rows[0].name, "Later");
    assert!(priority_rows[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("2026-12-04"));
    assert!(priority_rows[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("2026-12-08"));
}

#[test]
fn snooze_stage_one_checks_the_selected_tasks_status() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-snooze-status");
    write_existing_task(temp.path(), "- [x] #task Later ^later\n");
    let config = task_priority_config(temp.path());
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-11-30 12:00:00"))),
    ]);
    let value = configured_result(temp.path(), "@jobs:later %");
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected task directives");
    };
    let snooze = rows.iter().find(|row| row.token == "%z").unwrap();
    assert!(snooze.disabled_reason.as_deref().is_some_and(
        |reason| reason.contains("completed tasks cannot be snoozed")
    ));
    assert!(snooze.replacement.is_empty());
    assert!(snooze.continuation.is_none());
}

#[test]
fn schedule_presets_and_explicit_freshness_rows_remain_visible() {
    let temp = TempDir::new("bob-cli-capture-complete-disabled-task-rows");
    let schedule =
        configured_result(temp.path(), "- [ ] #task Draft a plan %s");
    let Candidates::Directive(rows) = schedule.candidates else {
        panic!("expected Schedule choices");
    };
    assert_eq!(
        rows.iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%s", "%s2", "%s3", "%s4", "%s5", "%s6", "%s7", "%s14", "%s30"]
    );
    assert!(rows.iter().all(|row| row.kind == Some("schedule")));

    write_existing_task(temp.path(), "- [*] #task Later ^later\n");
    let fresh = configured_result(temp.path(), "@jobs:later %f");
    let Candidates::Directive(fresh_rows) = fresh.candidates else {
        panic!("expected Fresh explanations");
    };
    assert_eq!(
        fresh_rows
            .iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%f", "%f0"]
    );
    assert!(fresh_rows.iter().all(|row| row.disabled_reason.is_some()));
    assert!(fresh_rows.iter().all(|row| row.replacement.is_empty()));
}

#[test]
fn fresh_new_task_colon_rows_stay_enabled_unless_a_pomodoro_modifier_is_present(
) {
    let temp = TempDir::new("bob-cli-capture-complete-fresh-colon");
    write_file(&temp.path().join("jobs.md"), "# Jobs\n");

    let fresh = configured_result(temp.path(), "@jobs:new-id Fix sink %f");
    let Candidates::Directive(fresh_rows) = fresh.candidates else {
        panic!("expected Fresh rows");
    };
    assert_eq!(
        fresh_rows
            .iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%f", "%f0"]
    );
    assert!(fresh_rows.iter().all(|row| row.disabled_reason.is_none()));

    let modified = configured_result(temp.path(), "@jobs:new-id=x Fix sink %f");
    let Candidates::Directive(modified_rows) = modified.candidates else {
        panic!("expected Fresh explanations");
    };
    assert_eq!(
        modified_rows
            .iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%f", "%f0"]
    );
    assert!(modified_rows.iter().all(|row| {
        row.disabled_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("`=x`"))
    }));
    assert!(modified_rows.iter().all(|row| row.replacement.is_empty()));
}

#[test]
fn shell_completion_exposes_safe_directive_rows_under_directives_group() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-shell");
    let _guard = TestEnvGuard::set(&[
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/bob-cli-test-config.yml")),
        ),
        ("BOB_NOW", Some(OsStr::new("2026-11-30 12:00:00"))),
    ]);
    let raw = "Remember %";
    let shell =
        super::super::shell::shell_completion(temp.path(), raw, raw.len())
            .expect("shell result")
            .expect("directive completion");

    assert_eq!(
        shell
            .rows
            .iter()
            .map(|row| row.full.as_str())
            .collect::<Vec<_>>(),
        ["%c", "%t", "%f", "%s", "%z", "%o:", "%sase:"]
    );
    assert!(shell.rows.iter().all(|row| row.group == "directives"));
    for row in &shell.rows {
        // Stage-2 rows and the Tag row's `%o:` keep typing.
        let task_token = ["%f", "%s", "%z", "%o:"].contains(&row.full.as_str());
        assert_eq!(row.nospace, task_token, "{row:?}");
    }
    assert!(shell.rows[0].description.contains("clipboard"));

    // A shell can't expand `%c*`, so it never offers one.
    for (raw, tokens) in
        [("Remember %c", &["%c", "%c!"][..]), ("Remember %c*", &[])]
    {
        let shell =
            super::super::shell::shell_completion(temp.path(), raw, raw.len())
                .expect("shell result")
                .expect("directive completion");
        let found = shell.rows.iter().map(|row| row.full.as_str());
        assert_eq!(found.collect::<Vec<_>>(), tokens, "{raw}");
    }
}

#[test]
fn typing_a_clip_offers_to_expand_it_now() {
    let temp = TempDir::new("bob-cli-capture-complete-expand-now");
    let tokens = |raw: &str| {
        directive_rows(temp.path(), raw)
            .into_iter()
            .map(|row| row.token)
            .collect::<Vec<_>>()
    };
    assert_eq!(tokens("Fix it %c"), ["%c", "%c!", "%c*"]);
    assert_eq!(tokens("Fix it %c*"), ["%c*"]);
    assert!(!tokens("Fix it %").contains(&"%c*".to_string()));

    // The star must end at the cursor, so the separator stays after it.
    for (raw, replacement) in
        [("Fix it %c", "%c*"), ("%c", "%c* "), ("- a\n- b %c", "%c*")]
    {
        let rows = directive_rows(temp.path(), raw);
        let row = rows.iter().find(|row| row.token == "%c*").expect("row");
        assert_eq!(row.name, "Expand now");
        assert_eq!(row.summary, "Put clipboard content in this draft now");
        assert_eq!(row.replacement, replacement, "{raw}");
        let next = row.continuation.as_ref().expect("continuation");
        assert_eq!(next.cursor, raw.len() + 1, "{raw}");
        assert!(next.rewrite && !next.next_missing_field, "{raw}");
        for other in rows.iter().filter(|row| row.token != "%c*") {
            assert_eq!(other.continuation, None, "{raw}: {}", other.token);
            assert_eq!(other.disabled_reason, row.disabled_reason, "{raw}");
        }
    }

    // A refused site keeps its sentence and has nothing to expand.
    let rows = directive_rows_at(temp.path(), "Fix it\n- %c\n  - x", 11);
    let row = rows.iter().find(|row| row.token == "%c*").expect("row");
    assert!(row
        .disabled_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("no nested children")));
    assert_eq!((row.replacement.as_str(), &row.continuation), ("", &None));
}

#[test]
fn directive_query_filters_by_letter_and_never_reads_clipboard() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-query");
    let raw = "Remember this %t";
    let value = result(temp.path(), raw, raw.len());

    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].token, "%t");
    assert_eq!(rows[0].replacement, "%t");
    assert_eq!(value.initial_selection, Some("none"));
}

#[test]
fn url_directive_menu_offers_listen_with_config_status() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-url");
    let raw = "https://example.com/article %";
    let rows = directive_rows(temp.path(), raw);

    assert_eq!(
        rows.iter()
            .map(|row| row.token.as_str())
            .collect::<Vec<_>>(),
        ["%c", "%n", "%t", "%l"]
    );
    let listen = rows.last().expect("Listen row");
    assert_eq!(listen.name, "Listen");
    assert!(listen
        .disabled_reason
        .as_deref()
        .unwrap()
        .contains("listen_command"));
    assert!(listen.replacement.is_empty());
}

#[test]
fn pomodoro_note_row_describes_the_selected_session() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-pomodoro");
    let day_file = temp.path().join("daily.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [x] (**0830-0855** [t:: 25m]) — PLAN\n",
    );
    let raw = "Remember this %";
    let value = env::with_var("BOB_DAY_FILE", day_file.as_os_str(), || {
        result(temp.path(), raw, raw.len())
    });
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };

    let note = rows.iter().find(|row| row.token == "%n").unwrap();
    assert_eq!(
        note.detail.as_deref(),
        Some("→ 08:30–08:55 PLAN · last completed")
    );
    assert!(note.disabled_reason.is_none(), "{:?}", note.disabled_reason);
    assert_eq!(note.replacement, "%n");
}

#[test]
fn pomodoro_note_row_names_a_trailing_range_as_running() {
    let temp =
        TempDir::new("bob-cli-capture-complete-directive-trailing-range");
    let day_file = temp.path().join("daily.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [x] (**1330-1355** [t:: 25m]) — PLAN\n- [ ] BUILD (1400-1425)\n",
    );
    let raw = "jot %n";
    let value = env::with_var("BOB_DAY_FILE", day_file.as_os_str(), || {
        result(temp.path(), raw, raw.len())
    });
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };

    let note = rows.iter().find(|row| row.token == "%n").unwrap();
    assert_eq!(
        note.detail.as_deref(),
        Some("→ BUILD (1400-1425) · running")
    );
    assert!(note.disabled_reason.is_none());
}

#[test]
fn pomodoro_note_row_disables_when_two_open_timed_entries_mix_formats() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-mixed-timed");
    let day_file = temp.path().join("daily.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] (**1330-1355** [t:: 25m]) — PLAN\n- [ ] BUILD (1400-1425)\n",
    );
    let raw = "jot %n";
    let value = env::with_var("BOB_DAY_FILE", day_file.as_os_str(), || {
        result(temp.path(), raw, raw.len())
    });
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };

    let note = rows.iter().find(|row| row.token == "%n").unwrap();
    assert_eq!(
        note.disabled_reason.as_deref(),
        Some("Today's note has multiple open timed Pomodoros.")
    );
}

#[test]
fn listen_row_activates_when_configured() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-listen");
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "highlights:\n  listen_command: 'sase-listen render {target}'\n",
    );
    let raw = "https://example.com/article %";
    let _guard =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    let value = crate::native::capture_complete::engine::build_result(
        temp.path(),
        raw,
        raw.len(),
        false,
        false,
    )
    .unwrap();
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };

    let listen = rows.iter().find(|row| row.token == "%l").unwrap();
    assert!(listen.disabled_reason.is_none());
    assert_eq!(listen.replacement, "%l");
}

#[test]
fn bare_hash_type_menu_also_has_no_initial_selection() {
    let temp = TempDir::new("bob-cli-capture-complete-task-type-selection");
    let raw = "Fix it #";
    let value = result(temp.path(), raw, raw.len());

    assert_eq!(value.context, Some(CompletionContext::TaskType));
    assert_eq!(value.query.as_deref(), Some(""));
    assert_eq!(value.initial_selection, Some("none"));
}

#[test]
fn notebook_creation_directive_enables_without_pomodoro() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-notebook");
    write_file(&temp.path().join("dev.md"), "---\ntype: [[area]]\n---\n");
    // Complete caret seals enable `%n` as a notebook row even with no
    // Pomodoro in today's note.
    for raw in [
        "New notes @dev^nvim@ %",
        "@dev^nvim@ New notes %",
        "New notes @dev^nvim@ %n",
    ] {
        let rows = directive_rows(temp.path(), raw);
        let note = rows.iter().find(|row| row.token == "%n").expect("%n row");
        assert_eq!(note.name, "New notebook", "{raw}");
        assert_eq!(note.summary, "Create a notebook", "{raw}");
        assert!(
            note.disabled_reason.is_none(),
            "{raw}: {:?}",
            note.disabled_reason
        );
        assert_eq!(note.replacement, "%n");
    }
    // Empty summary still offers the row; the creation validator teaches
    // the required summary later.
    let rows = directive_rows(temp.path(), "@dev^nvim@ %");
    let note = rows.iter().find(|row| row.token == "%n").expect("%n row");
    assert!(note.disabled_reason.is_none(), "{:?}", note.disabled_reason);
    // Ordinary `%n` keeps Pomodoro availability: no Pomodoro means disabled.
    let rows = directive_rows(temp.path(), "Remember this %");
    let note = rows.iter().find(|row| row.token == "%n").expect("%n row");
    assert_eq!(note.name, "Pomodoro note");
    assert!(note.disabled_reason.is_some());
    // Invalid seals stay refused.
    for raw in [
        "New notes @dev:nvim@ %",
        "New notes @dev^nvim %",
        "New notes @dev^nvim@#extra %",
    ] {
        let rows = directive_rows(temp.path(), raw);
        let note = rows.iter().find(|row| row.token == "%n").expect("%n row");
        assert_eq!(note.name, "Pomodoro note", "{raw}");
        assert!(note.disabled_reason.is_some(), "{raw} should refuse");
    }
}

#[test]
fn directive_containing_menu_does_not_preselect_a_row() {
    let temp = TempDir::new("bob-cli-capture-complete-directive-template");
    let raw = "Apply {0} %t\n\n- first\n- second %";
    let value = result(temp.path(), raw, raw.len());

    assert_eq!(value.context, Some(CompletionContext::Directive));
    assert_eq!(value.initial_selection, Some("none"));
    let Candidates::Directive(rows) = value.candidates else {
        panic!("expected directive candidates");
    };
    let clip = rows.iter().find(|row| row.token == "%c").unwrap();
    assert!(clip
        .disabled_reason
        .as_deref()
        .unwrap()
        .contains("template"));
    assert!(clip.replacement.is_empty());
}

#[test]
fn tag_row_inserts_the_directive_prefix_and_chains_into_the_tags_menu() {
    let temp = TempDir::new("bob-cli-capture-complete-tag-row");
    let raw = "Fix the build %";
    let rows = directive_rows(temp.path(), raw);
    let row = rows.iter().find(|row| row.token == "%o").expect("Tag row");
    assert_eq!(row.name, "Tag");
    assert_eq!(row.summary, "Add a tag to this task");
    assert_eq!(row.group, Some("task"));
    assert_eq!(row.kind, Some("task_tag"));
    assert_eq!(row.replacement, "%o:");
    assert_eq!(row.cursor_after, "Fix the build ".len() + 3);
    assert!(row.disabled_reason.is_none());
    assert_eq!(
        row.detail.as_deref(),
        Some("Writes a tag after the task text — #agent, #off, #on, …")
    );
    // Accepting it continues at the end of `%o:`, where the next
    // completion call opens the TAGS menu.
    let continuation = row.continuation.as_ref().expect("Tag continuation");
    assert_eq!(continuation.cursor, row.cursor_after);
    assert!(!continuation.next_missing_field);
    let mut accepted = raw.to_string();
    accepted.replace_range("Fix the build ".len()..raw.len(), &row.replacement);
    let chained = result(temp.path(), &accepted, continuation.cursor);
    assert_eq!(chained.context, Some(CompletionContext::TaskTag));
    assert_eq!(chained.initial_selection, Some("none"));
    let Candidates::TaskTag(tags) = chained.candidates else {
        panic!("expected TAGS rows");
    };
    assert_eq!(
        tags.iter().map(|tag| tag.tag.as_str()).collect::<Vec<_>>(),
        ["#agent", "#off", "#on", "#hide"]
    );

    // A malformed spelling keeps the Tag row, disabled with its teaching.
    let rows = directive_rows(temp.path(), "Fix the build %oagent");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].disabled_reason.as_deref(),
        Some("`%oagent` is invalid: write `%o:agent`")
    );
    assert!(rows[0].replacement.is_empty());
    let rows = directive_rows(temp.path(), "Fix the build %o:#agent");
    assert_eq!(
        rows[0].disabled_reason.as_deref(),
        Some("`%o:#agent` is invalid: write `%o:agent`")
    );
}

#[test]
fn sase_shortcut_offers_the_empty_recipe_instead_of_schedule() {
    let temp = TempDir::new("bob-cli-capture-complete-sase-shortcut");
    let pictured = "Fix @work:demo %o:agent %sa";
    let rows = directive_rows(temp.path(), pictured);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].token, "%sase:");
    assert_eq!(rows[0].name, "SASE recipe");
    assert_eq!(rows[0].replacement, "\n  %sase: ");
    assert_eq!(rows[0].cursor_after, 34);
    assert!(rows[0].continuation.is_none());

    // Alone on a line beneath the task, `%sa`/`%sas`/`%sase` stay in place and
    // add only missing indentation; indentation before the marker stays inert.
    for (raw, expected_replacement) in [
        ("Fix it\n%sa", "  %sase: "),
        ("Fix it\n %sa", " %sase: "),
        ("Fix it\n  %sa", "%sase: "),
        ("Fix it\n  %sas", "%sase: "),
        ("Fix it\n  %sase", "%sase: "),
        ("Fix it\n    %sa", "%sase: "),
    ] {
        let rows = directive_rows(temp.path(), raw);
        assert_eq!(rows.len(), 1, "{raw:?}: {rows:?}");
        assert_eq!(rows[0].token, "%sase:", "{raw:?}");
        assert_eq!(rows[0].replacement, expected_replacement, "{raw:?}");
    }
    assert!(
        result(temp.path(), "Fix it\n  %sa", 8)
            .candidates
            .is_empty(),
        "caret in indentation before lifted marker stays inert"
    );
    assert!(
        result(temp.path(), "Fix it\n  %sase: #plan", 8)
            .candidates
            .is_empty(),
        "caret in indentation before recipe line stays inert"
    );
    assert!(
        result(temp.path(), "Fix it\n  %sase!", "Fix it\n  %sase!".len())
            .candidates
            .is_empty(),
        "lifted clear marker offers no directive menu"
    );

    let schedule = directive_rows(temp.path(), "Fix sink %s");
    assert!(schedule.iter().any(|row| row.token == "%s"), "{schedule:?}");
    assert!(
        schedule.iter().all(|row| row.token != "%sase:"),
        "{schedule:?}"
    );

    let clear =
        result(temp.path(), "@work+demo %sase!", "@work+demo %sase!".len());
    match clear.candidates {
        Candidates::Directive(rows) => {
            assert!(rows.is_empty(), "{rows:?}");
        }
        other => assert!(
            other.is_empty(),
            "clear must not become Schedule: {other:?}"
        ),
    }

    let plus = directive_rows(temp.path(), "@work+demo %o:agent %");
    assert_eq!(
        plus.last().map(|row| row.token.as_str()),
        Some("%sase:"),
        "{plus:?}"
    );

    let leading = directive_rows_at(temp.path(), "% Fix sink", 1);
    assert!(
        leading.iter().all(|row| row.token != "%sase:"),
        "{leading:?}"
    );
    let url = directive_rows(temp.path(), "https://example.com/article %");
    assert!(url.iter().all(|row| row.token != "%sase:"), "{url:?}");
    let existing = directive_rows(temp.path(), "@jobs:later %");
    assert!(
        existing.iter().all(|row| row.token != "%sase:"),
        "{existing:?}"
    );
}

#[test]
fn sase_row_reads_the_real_caret_and_the_route() {
    let temp = TempDir::new("bob-cli-capture-complete-sase-caret");
    write_file(
        &temp.path().join("dev_tools.md"),
        "---\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# Tools\n",
    );
    let offers = |marked: &str| {
        let cursor = marked.find('|').expect("caret");
        let raw = marked.replacen('|', "", 1);
        directive_rows_at(temp.path(), &raw, cursor)
            .iter()
            .any(|row| row.token == "%sase:")
    };
    for marked in ["Fix %|", "Fix %sa|", "Fix %sase|", "@work+demo %sa|"] {
        assert!(offers(marked), "{marked}");
    }
    for marked in [
        "Fix |%",
        "Fix %s|a",
        "Fix %sa|se",
        "@work+ %sa|",
        "@work+ %|",
        "Fix @ %sa|",
        "Fix @dev_tools %sa|",
        "Fix @dev_tools %|",
    ] {
        assert!(!offers(marked), "{marked}");
    }
}
