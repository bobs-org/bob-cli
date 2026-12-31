//! Compare one locator against a complete queue projection.
use serde_json::{json, Value};

use super::*;
use crate::native::{
    conflict_journal,
    note_queue::{operation, projection::Projection, Queued, Target},
    ob,
    pref_journal::NOTE_QUEUE,
};

const WHEN: &str = "2026-12-22T12:00:00-05:00";
const PORT: &str = "- [ ] #task Which port? [type:: QUESTION] ^port";

fn enqueue(
    fixture: &Fixture,
    path: &str,
    id: &str,
    operation: Value,
    held: bool,
) {
    let root = fixture.root();
    // Git also searches untracked notes for moved tasks.
    assert!(std::process::Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(&root)
        .status()
        .unwrap()
        .success());
    let change = Queued {
        v: 1,
        host: "apollo".into(),
        ts: WHEN.into(),
        seq: 1,
        after: vec![],
        kind: "queued".into(),
        event: "q-test".into(),
        target: Target {
            path: path.to_owned(),
            block: Some(id.to_owned()),
        },
        operation,
    };
    if held {
        let record = operation::record(
            &root,
            &change,
            &note_tasks::read_settings(&root),
        );
        let event = conflict_journal::held(record, "mac", WHEN);
        conflict_journal::append(&root, "mac", &[event]).unwrap();
    }
    conflict_journal::append_to(&root, NOTE_QUEUE, "apollo", &[change])
        .unwrap();
}

fn compare(
    fixture: &Fixture,
    input: &FileInput,
    skips: bool,
) -> Result<Question, AgentsError> {
    let vault = QuestionVault::open(fixture.root())?;
    let full = vault.with_queue()?;
    let lookup = || QuestionLookup::load(&fixture.root()).unwrap().unwrap();
    let expected = plan_filing(&full, &mut lookup(), input, now());
    let actual = Attempt::plan(&vault, &mut lookup(), input, now());
    match (expected, actual) {
        (Ok(plan), Ok(attempt)) => {
            assert_eq!(attempt.skipped.is_some(), skips);
            assert_eq!(attempt.filing.form, plan.form);
            let question = attempt.vault.describe(
                &lookup(),
                &attempt.filing.asked,
                now().date(),
            );
            assert_eq!(
                question,
                full.describe(&lookup(), &plan.asked, now().date())
            );
            assert_eq!(attempt.filing.staged.len(), plan.staged.len());
            for (left, right) in attempt.filing.staged.iter().zip(plan.staged) {
                assert_eq!(left.target, right.target);
                assert_eq!(left.original_target, right.original_target);
                assert_eq!(left.updated_target, right.updated_target);
            }
            Ok(question)
        }
        (Err(expected), Err(actual)) => {
            assert_eq!(actual, expected);
            Err(actual)
        }
        _ => panic!("only one planner refused"),
    }
}

#[test]
fn unrelated_edits_skip_projection_but_same_note_and_moved_tasks_keep_it() {
    for (path, skip) in
        [("home.md", true), ("dev.md", false), ("home.md", false)]
    {
        let fixture = Fixture::new();
        let before = if skip {
            PORT.replace("port", "garden")
        } else {
            PORT.to_string()
        };
        if skip {
            fixture.write(path, &format!("{}\n{before}\n", fixture.read(path)));
        }
        let id = if skip { "garden" } else { "port" };
        let after = format!("{before}\n\t- queued detail");
        enqueue(
            &fixture,
            path,
            id,
            json!({"type": "edit_task", "v": 1, "before": before, "after": after}),
            false,
        );
        let input = input("dev:pair", None);
        let question = compare(&fixture, &input, skip).unwrap();
        assert_eq!(question.line, 5);
        let projected =
            Projection::read(&fixture.root(), &ob::child_env()).unwrap();
        assert!(projected
            .text(if skip { "home.md" } else { "dev.md" })
            .unwrap()
            .contains("queued detail"));
        let filed = fixture.file(&input, || {}).unwrap();
        let vault = QuestionVault::open(fixture.root())
            .unwrap()
            .with_queue()
            .unwrap();
        let mut lookup =
            QuestionLookup::load(&fixture.root()).unwrap().unwrap();
        let found = vault
            .resolve_question_anywhere(&mut lookup, "dev:pair")
            .unwrap();
        assert_eq!(
            filed.question,
            vault.describe(&lookup, &found, now().date())
        );
        assert_eq!(filed.question.line, 5);
        assert!(!fixture.read("dev.md").contains("queued detail"));
        assert!(!fixture.read("home.md").contains("queued detail"));
    }
}

#[test]
fn a_queued_or_held_id_never_authorizes_a_write() {
    for held in [false, true] {
        let fixture = Fixture::new();
        fs::write(
            fixture.temp.path().join("config.yml"),
            "questions:\n  type: QUESTION\n  album: question\n\
             agents:\n  writer: apollo\n",
        )
        .unwrap();
        let before = "- [ ] #task New question #agent [type:: QUESTION]";
        fixture.write("dev.md", &format!("{DEV}{before}\n"));
        let settings = note_tasks::read_settings(&fixture.root());
        let scan = note_tasks::scan(before, &settings);
        let intent_digest =
            requests::intent_digest(before, &scan.tasks()[0], "agents", &scan);
        let key = requests::stable_key(
            Path::new("dev.md"),
            &scan,
            &scan.tasks()[0],
            &settings,
        );
        let operation = json!({
            "type": "anchor_task",
            "v": 1,
            "before": before,
            "after": format!("{before} ^new-id"),
            "intent_digest": intent_digest,
            "twin": {"occurrence": 0, "of": 1},
        });
        enqueue(&fixture, "dev.md", "new-id", operation, held);
        let projection =
            Projection::read(&fixture.root(), &ob::child_env()).unwrap();
        assert_eq!(projection.text("dev.md").is_some(), !held);
        let draft = Projection::for_draft(&fixture.root(), &ob::child_env());
        assert_eq!(draft.is_some(), !held);
        if held {
            // The original, ID-less key still resolves on disk. The
            // hold must stop us minting a competing ID for that task.
            let original = input(&key, Some("Yes."));
            let error = compare(&fixture, &original, false).unwrap_err();
            assert_eq!(error.code, "note_queue_pending");
            assert_eq!(fixture.file(&original, || {}).unwrap_err(), error);
        }
        let input = input("dev:new-id", Some("Yes."));
        let error = compare(&fixture, &input, false).unwrap_err();
        assert_eq!(error.code, "note_queue_pending");
        assert_eq!(fixture.file(&input, || {}).unwrap_err(), error);
        assert_eq!(fixture.read("dev.md"), format!("{DEV}{before}\n"));
        assert_eq!(fixture.records(), 0);
    }
}

#[test]
fn ambiguous_disk_ids_still_refuse() {
    let fixture = Fixture::new();
    fixture.write("dev.md", &format!("{DEV}{PORT}\n"));
    let error =
        compare(&fixture, &input("dev:port", Some("Yes.")), false).unwrap_err();
    assert_eq!(error.code, "ambiguous_task");
}

#[test]
fn a_retry_sees_a_new_queue_and_the_new_file_lines() {
    let fixture = Fixture::new();
    let runs = Cell::new(0);
    let filed = fixture
        .file(&input("dev:pair", None), || {
            if runs.replace(runs.get() + 1) == 0 {
                fixture
                    .write("dev.md", &DEV.replace(PORT, &format!("\n{PORT}")));
                enqueue(
                    &fixture,
                    "dev.md",
                    "port",
                    json!({
                        "type": "edit_task", "v": 1,
                        "before": PORT,
                        "after": format!("{PORT}\n\t- queued detail"),
                    }),
                    false,
                );
            }
        })
        .unwrap();
    assert_eq!(runs.get(), 2);
    assert_eq!(filed.question.line, 6);
    assert_eq!(fixture.records(), 1);
    assert!(!fixture.read("dev.md").contains("queued detail"));
}
