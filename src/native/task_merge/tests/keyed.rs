//! Sources named by a stable key (`docs/task-merge.md` §4, Sources without an
//! ID).

use super::{
    super::{
        command::section_selector,
        keyed::{KeyedSources, SourceName, TEMPORARY_ID},
        note_place::{landing_lines, settle_container},
    },
    *,
};
use sha2::{Digest, Sha256};

const AREA: &str = "---\ntype: [[area]]\n---\n\n";

fn key(note: &str, title: &str) -> String {
    let digest = hex::encode(Sha256::digest(title.as_bytes()));
    format!("{note}@{}", &digest[..8])
}

/// Plan as `bob task merge` does: name the sources, plan, and take the
/// temporary IDs back out. Errors come back explained.
fn plan_named(
    before: &VaultSnapshot,
    names: &[&str],
    target: &MergeContainer,
) -> Result<MergePlan, MergeError> {
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let note_index = NoteIndex::from_paths(before.notes.keys().cloned());
    let catalog = BTreeMap::new();
    let context = MergeContext {
        today: NaiveDate::from_ymd_opt(2026, 11, 3).expect("valid date"),
        stamp: "2026-11-03 14:32".to_string(),
        close_minute: None,
        target_born_in_gesture: false,
        target_is_question: false,
        daily_path: PathBuf::from("daily/2026-11-03.md"),
        daily_read: DailyNoteReadState::NotRead,
        task_settings: &settings,
        note_index: &note_index,
        drawer_catalog: &catalog,
        relation_policy: MergeRelationPolicy::default(),
        successor_labels: &[],
        signer: None,
        record_folder: None,
        record_areas: None,
    };
    let target = settle_container(before, &note_index, target.clone());
    let names = names
        .iter()
        .map(|name| SourceName::parse(name).expect("a source name"))
        .collect::<Vec<_>>();
    let mut planted = before.clone();
    let (sources, keyed) =
        KeyedSources::plant(&mut planted, &names, &target, &context)?;
    let request = MergeRequest {
        sources,
        target,
        label: String::new(),
        gesture: MergeGesture::Explicit,
        selection: SuccessorSelection::None,
    };
    let plan = plan_task_merge(&planted, &request, &context)
        .map_err(|error| keyed.explain(error))?;
    keyed.finish(plan)
}

fn section(note: &str, title: &str) -> MergeContainer {
    MergeContainer::Section {
        note: note.to_string(),
        selector: section_selector(title),
    }
}

fn after(before: &VaultSnapshot, plan: &MergePlan) -> VaultSnapshot {
    let mut after = before.clone();
    after.notes.extend(plan.postimages.clone());
    after
}

fn refusal(
    before: &VaultSnapshot,
    names: &[&str],
    target: &MergeContainer,
) -> (&'static str, String) {
    let error = plan_named(before, names, target).expect_err("a refusal");
    assert!(!error.message.contains(TEMPORARY_ID), "{error:?}");
    (error.code, error.message)
}

#[test]
fn a_keyed_source_plans_what_its_id_would() {
    let inbox = format!(
        "{AREA}## Notes\n\n- Old ^kept\n\n## Tasks\n\n\
         - [ ] #task Watch the disk [p:: 1] ^watch\n\
         \t- [ ] Ask [[#^kept|Ana]]\n\
         - [ ] #task Clean up ^clean\n"
    );
    let dev = format!("{AREA}## Ideas\n\n- one\n\n### Later\n\n- two\n");
    let lab = "---\ntype: [[notebook]]\n---\n# Lab\n\n- Old note ^old\n";
    let ids = |text: &str| text.replace(" ^watch", "").replace(" ^clean", "");
    for line_ending in ["\n", "\r\n"] {
        let vault = |inbox: &str| {
            snapshot(&[
                ("inbox.md", &inbox.replace('\n', line_ending)),
                ("dev.md", &dev),
                ("lab.md", lab),
            ])
        };
        let (with, without) = (vault(&inbox), vault(&ids(&inbox)));
        let watch = key("inbox", "Watch the disk");
        let clean = key("inbox.md", "Clean up");
        for target in [
            section("dev", "ideas"),
            section("dev", "Fresh"),
            section("inbox", "notes"),
            section("inbox", "Fresh"),
            section("lab", "Ideas"),
            MergeContainer::Note { note: "lab".into() },
            MergeContainer::Task(locator("lab:old")),
        ] {
            let expected =
                plan_named(&with, &["inbox:watch", "inbox:clean"], &target)
                    .expect("a plan with IDs");
            let plan = plan_named(&without, &[&watch, &clean], &target)
                .expect("a plan with keys");
            assert!(!format!("{plan:?}").contains(TEMPORARY_ID), "{plan:?}");
            let expected_notes = expected
                .postimages
                .iter()
                .map(|(path, text)| (path.clone(), ids(text)))
                .collect::<BTreeMap<_, _>>();
            assert_eq!(plan.postimages, expected_notes, "{target:?}");
            assert_eq!(plan.write_order, expected.write_order);
            for (record, expected) in plan.records.iter().zip(&expected.records)
            {
                let key = record.source.key.as_deref().expect("a key");
                assert!(record.source.block_id.is_empty());
                assert!(key.starts_with("inbox.md@"), "{key}");
                let mut same = record.clone();
                same.source = expected.source.clone();
                assert_eq!(&same, expected, "{target:?}");

                // Both reported lines name the text they claim to.
                let line = |path: &Path, line: Option<usize>| {
                    plan.postimages[path]
                        .lines()
                        .nth(line.expect("a line"))
                        .expect("text")
                        .to_string()
                };
                let title = &record.source.title;
                let landed = line(&record.target.path, record.landing_line);
                assert!(
                    landed.trim_start().starts_with(&format!("- {title}")),
                    "{landed}"
                );
                let retired = line(&record.source.path, record.retired_line);
                assert!(
                    retired.starts_with(&format!("- [-] #task {title}")),
                    "{retired}"
                );
            }
            // The same keys again write nothing.
            let filed = after(&without, &plan);
            let again = plan_named(&filed, &[&watch, &clean], &target)
                .expect("a repeat");
            assert!(again.postimages.is_empty(), "{target:?}");
            assert!(again
                .records
                .iter()
                .all(|record| record.outcome == MergeOutcome::Unchanged
                    && record.landing_line.is_none()
                    && record.retired_line.is_none()));
        }
    }
}

#[test]
fn equal_tasks_are_never_filed_twice() {
    let twin = "- [ ] #task Clean up\n";
    let before = snapshot(&[
        ("inbox.md", &format!("{AREA}## Tasks\n\n{twin}{twin}")),
        ("dev.md", &format!("{AREA}## Ideas\n")),
    ]);
    let target = section("dev", "ideas");
    let first = key("inbox", "Clean up");
    let second = format!("{first}~2");
    let filed = |notes: &VaultSnapshot| {
        notes.notes[Path::new("dev.md")]
            .matches("- Clean up")
            .count()
    };

    let both = plan_named(&before, &[&first, &second], &target).expect("both");
    let both = after(&before, &both);
    assert_eq!(filed(&both), 2);
    let again = plan_named(&both, &[&first, &second], &target).expect("again");
    assert!(again.postimages.is_empty());

    for (name, line) in [(&first, 6), (&second, 7)] {
        let plan = plan_named(&before, &[name], &target).expect("one");
        assert_eq!(plan.records[0].source.line, line + 1);
        assert_eq!(plan.records[0].retired_line, Some(line));
        let one = after(&before, &plan);
        assert_eq!(filed(&one), 1);
        // Settling puts open tasks above cancelled ones, which swaps the keys
        // when the first twin was the one filed. Try both orders.
        let mut swapped = one.clone();
        let inbox = swapped.notes.get_mut(Path::new("inbox.md")).unwrap();
        let open = twin;
        *inbox = format!("{}{open}", inbox.replacen(open, "", 1),);
        for notes in [&one, &swapped] {
            for name in [&first, &second] {
                match plan_named(notes, &[name], &target) {
                    Ok(plan) => assert!(plan.postimages.is_empty(), "{plan:?}"),
                    Err(error) => {
                        assert_eq!(error.code, "merge_source_twin_filed");
                        assert!(
                            error.message.contains("add a block ID"),
                            "{error:?}"
                        );
                    }
                }
            }
        }
        // Another place is not a repeat.
        let elsewhere = section("dev", "Fresh");
        assert!(
            plan_named(&one, &[&first], &elsewhere).is_ok_and(|plan| {
                plan.records[0].outcome == MergeOutcome::Merged
            }) || plan_named(&one, &[&second], &elsewhere).is_ok()
        );
    }
}

#[test]
fn a_keyed_refusal_names_the_task_by_its_title() {
    let before = snapshot(&[
        (
            "inbox.md",
            &format!(
                "{AREA}## Tasks\n\n- [ ] #task Clean up\n- [x] #task Done one\n\
                 - [ ] #task Water plants [repeat:: every day]\n\
                 - [ ] #task Big job\n\t- [ ] #task Small job\n"
            ),
        ),
        (
            "db.md",
            "- [ ] #task Upgrade ^upgrade\n\t- **Later**\n\t\t- one\n",
        ),
        ("dev.md", &format!("{AREA}## Ideas\n")),
        (
            "lab.md",
            "---\ntype: [[notebook]]\n---\n# Lab\n\n- [ ] #task Stray\n",
        ),
        ("x/dup.md", ""),
        ("y/dup.md", ""),
    ]);
    let clean = key("inbox", "Clean up");
    let ideas = section("dev", "ideas");
    let refused = |names: &[&str], target: &MergeContainer| {
        refusal(&before, names, target)
    };

    for target in [
        MergeContainer::Task(locator("db:upgrade")),
        MergeContainer::Drawer(
            locator("db:upgrade"),
            section_selector("Later"),
        ),
    ] {
        let (code, message) = refused(&[&clean], &target);
        assert_eq!(code, "merge_source_needs_id");
        assert!(
            message.starts_with("“Clean up” has no block ID"),
            "{message}"
        );
    }
    let stale = key("inbox", "Clean up now");
    let (code, message) = refused(&[&stale], &ideas);
    assert_eq!(code, "task_not_found");
    assert!(message.contains("the line changed since"), "{message}");
    assert_eq!(refused(&["inbox@1234abcd~2"], &ideas).0, "task_not_found");
    assert_eq!(refused(&["nope@1234abcd"], &ideas).0, "task_not_found");
    assert_eq!(refused(&["dup@1234abcd"], &ideas).0, "ambiguous_note");

    // The place is checked before the key, as it is before any other source.
    let bare = MergeContainer::Note { note: "dev".into() };
    let (code, _) = refused(&[&stale], &bare);
    assert_eq!(code, "merge_into_note_without_section");

    let by_path = key("inbox.md", "Clean up");
    let (code, message) = refused(&[&clean, &by_path], &ideas);
    assert_eq!(code, "merge_duplicate_source");
    assert_eq!(message, "source “Clean up” was selected more than once");
    for (title, code, says) in [
        ("Done one", "merge_source_closed", "“Done one” is closed"),
        (
            "Water plants",
            "merge_source_recurring",
            "“Water plants” is recurring",
        ),
        (
            "Big job",
            "merge_source_open_subtasks",
            "move or close “Big job” first",
        ),
    ] {
        let refused = refused(&[&key("inbox", title)], &ideas);
        assert_eq!(refused.0, code);
        assert!(refused.1.contains(says), "{refused:?}");
    }
    let (code, message) = refused(&[&key("lab", "Stray")], &ideas);
    assert_eq!(code, "notebook_holds_no_tasks");
    assert!(
        message.contains("“Stray”") && message.contains("`bob task move lab "),
        "{message}"
    );
}

#[test]
fn a_vault_that_holds_the_temporary_id_is_left_alone() {
    let said =
        format!("- {TEMPORARY_ID} and {TEMPORARY_ID}-1n-0x ^{TEMPORARY_ID}\n");
    let before = snapshot(&[
        (
            "inbox.md",
            &format!("{AREA}## Tasks\n\n- [ ] #task Clean up\n\t{said}"),
        ),
        ("dev.md", &format!("{AREA}## Ideas\n\n{said}")),
    ]);
    let plan = plan_named(
        &before,
        &[&key("inbox", "Clean up")],
        &section("dev", "ideas"),
    )
    .expect("a plan");
    let after = after(&before, &plan);
    for path in ["inbox.md", "dev.md"] {
        assert!(after.notes[Path::new(path)].contains(&said), "{after:?}");
    }
    assert_eq!(plan.records[0].source.block_id, "");
}

#[test]
fn a_landing_follows_an_equal_bullet() {
    let blocks = |texts: &[&str]| {
        texts
            .iter()
            .map(|text| text.to_string())
            .collect::<Vec<_>>()
    };
    for (before, after, written, expected) in [
        (
            "## A\n\n- x\n\n### B\n\n- x\n",
            "## A\n\n- x\n- x\n  - y\n- x\n\n### B\n\n- x\n",
            blocks(&["- x\n  - y\n", "- x\n"]),
            vec![Some(3), Some(5)],
        ),
        (
            "# T\n",
            "# T\n\n## A\n\n- x\n",
            blocks(&["- x\r\n"]),
            vec![Some(4)],
        ),
        ("- x\n", "- x\n", blocks(&["- x\n"]), vec![None]),
    ] {
        assert_eq!(landing_lines(before, after, &written), expected, "{after}");
    }
}
