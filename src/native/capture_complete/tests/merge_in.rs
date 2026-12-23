use super::{
    super::model::{Candidates, PickerScope},
    task_links::{task_link_fixture, task_link_result},
    write_file, TempDir,
};
use crate::native::capture_language::CompletionContext;

fn merge_in_fixture() -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-complete-merge-in");
    let day_file = task_link_fixture(temp.path());
    write_file(
        &temp.path().join("health.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "project_name_aliases: [\"clinic\"]\n",
            "---\n",
            "- [ ] #task Book dentist ^dentist\n",
            "  - Call clinic\n",
            "- [ ] #task Loose healthy task\n",
            "- [ ] #task Has open child ^parent\n",
            "  - [ ] #task Child task ^child\n",
            "- [ ] #task Project root ^prj\n",
        ),
    );
    (temp, day_file)
}

#[test]
fn merge_in_note_and_vault_pickers_keep_only_mergeable_rows() {
    let (temp, day_file) = merge_in_fixture();

    let raw = "New task < @health+";
    let note = task_link_result(temp.path(), &day_file, raw, raw.len());
    assert_eq!(note.context, Some(CompletionContext::Task));
    let Candidates::Task(note_rows) = &note.candidates else {
        panic!("expected note-scoped task candidates");
    };
    let loose = note_rows
        .iter()
        .find(|candidate| candidate.text == "Loose healthy task")
        .expect("ID-less mergeable task remains selectable");
    assert!(loose.requires_block_id);
    assert_eq!(loose.detail.as_deref(), Some("⤵ merge in · title only"));
    let dentist = note_rows
        .iter()
        .find(|candidate| candidate.text == "Book dentist")
        .expect("task with one authored note");
    assert_eq!(dentist.detail.as_deref(), Some("⤵ merge in · 1 note"));
    assert!(note_rows.iter().all(|candidate| {
        candidate.text != "Has open child" && candidate.text != "Project root"
    }));

    let raw = "New task < +";
    let vault = task_link_result(temp.path(), &day_file, raw, raw.len());
    assert_eq!(vault.context, Some(CompletionContext::TaskParent));
    assert_eq!(
        vault.picker.as_ref().map(|picker| picker.scope),
        Some(PickerScope::Vault)
    );
    assert_eq!(
        vault
            .picker
            .as_ref()
            .and_then(|picker| picker.continuation.as_deref()),
        Some(" +")
    );
    let Candidates::TaskParent(vault_rows) = &vault.candidates else {
        panic!("expected vault-wide task-parent candidates");
    };
    assert!(vault_rows.iter().any(|candidate| {
        candidate.text == "Loose healthy task"
            && candidate.requires_block_id
            && candidate.detail.as_deref() == Some("⤵ merge in · title only")
    }));
    assert!(vault_rows.iter().all(|candidate| {
        candidate.text != "Has open child" && candidate.text != "Project root"
    }));
}

#[test]
fn merge_in_excludes_typed_sources_through_project_aliases() {
    let (temp, day_file) = merge_in_fixture();
    let raw = "New task < @clinic+dentist +";
    let result = task_link_result(temp.path(), &day_file, raw, raw.len());
    assert_eq!(result.context, Some(CompletionContext::TaskParent));
    let Candidates::TaskParent(rows) = result.candidates else {
        panic!("expected vault-wide task-parent candidates");
    };
    assert!(
        rows.iter()
            .all(|candidate| candidate.text != "Book dentist"),
        "the aliased typed source must be excluded: {rows:?}"
    );
}

#[test]
fn transfer_source_picker_keeps_idless_rows_for_add_block_id() {
    let (temp, day_file) = merge_in_fixture();
    let raw = "@health+ > @mac_inbox";
    let cursor = "@health+".len();
    let result = task_link_result(temp.path(), &day_file, raw, cursor);
    assert_eq!(result.context, Some(CompletionContext::Task));
    let Candidates::Task(rows) = result.candidates else {
        panic!("expected transfer source task candidates");
    };
    assert!(rows.iter().any(|candidate| {
        candidate.text == "Loose healthy task" && candidate.requires_block_id
    }));
}

/// Rows of the `<` picker by title, with their Bob-authored detail.
fn merge_in_details(
    root: &std::path::Path,
    config: Option<&std::path::Path>,
    raw: &str,
) -> std::collections::BTreeMap<String, String> {
    let result = match config {
        Some(config) => super::result_with_config(root, config, raw, raw.len()),
        None => super::result(root, raw, raw.len()),
    };
    match result.candidates {
        Candidates::Task(rows) => rows
            .into_iter()
            .map(|row| (row.text, row.detail.unwrap_or_default()))
            .collect(),
        Candidates::TaskParent(rows) => rows
            .into_iter()
            .map(|row| (row.text, row.detail.unwrap_or_default()))
            .collect(),
        _ => panic!("expected task rows for {raw}"),
    }
}

#[test]
fn an_answer_the_new_question_adopts_is_no_moved_note() {
    let (temp, _) = merge_in_fixture();
    let root = temp.path();
    write_file(
        &root.join("old.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Only an answer ^only\n",
            "  - 🅰️ **ANSWER:** *2026-09-29 08:00* — Yes.\n",
            "    - Because.\n",
            "- [ ] #task Answer and a note ^both\n",
            "  - 🅰️ **ANSWER:** *2026-09-29 08:00* — No.\n",
            "  - A note\n",
            "- [ ] #task Just a note ^note\n",
            "  - A note\n",
        ),
    );
    write_file(
        &root.join("asks.md"),
        "---\ntype: [[area]]\ntask_type: QUESTION\n---\n",
    );
    let config = root.join("config.yml");
    write_file(
        &config,
        "types:\n  QUESTION: auto\n  BUILD: auto\nquestions:\n  type: QUESTION\n  album: question\n",
    );
    let counted = ["1 note", "2 notes", "1 note"];
    let adopted = ["title only", "1 note", "1 note"];
    for (raw, on, expected) in [
        // The draft names a question: by its type, or by where it goes.
        ("Ask? #question < @old+", true, adopted),
        ("Ask? #question < +", true, adopted),
        ("Ask? @asks < @old+", true, adopted),
        ("@@asks\nAsk? < @old+", true, adopted),
        // An earlier source without an answer changes nothing.
        ("Ask? #question < @health+dentist @old+", true, adopted),
        // It names an ordinary task.
        ("Do it < @old+", true, counted),
        ("Do it #build @asks < @old+", true, counted),
        ("Do it < +", true, counted),
        // Without a `questions:` block no task is a question.
        ("Ask? #question < @old+", false, counted),
        ("Ask? @asks < @old+", false, counted),
    ] {
        let details =
            merge_in_details(root, on.then_some(config.as_path()), raw);
        for (title, detail) in
            ["Only an answer", "Answer and a note", "Just a note"]
                .into_iter()
                .zip(expected)
        {
            assert_eq!(
                details.get(title).map(String::as_str),
                Some(format!("⤵ merge in · {detail}").as_str()),
                "{raw:?} with questions {on}: {title}"
            );
        }
    }
    // The first answer is the one adopted, so a second one is a note.
    let raw = "Ask? #question < @old+only @old+";
    let details = merge_in_details(root, Some(&config), raw);
    assert_eq!(details["Answer and a note"], "⤵ merge in · 2 notes");
}
