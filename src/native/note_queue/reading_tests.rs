//! A queued reading task where it is made, and what becomes of its reference.
//! `tests/cli/reading_queue.rs` has the commands.

use super::{
    super::{
        operation::Operation,
        projection::Projection,
        tests::{queued, vault, Vault},
        Target,
    },
    *,
};

const REFERENCE: &str = "ref/chat/seeds.md";
const LINE: &str = "- [ ] #task #ref [[ref/chat/seeds|Seeds]] [created::2026-12-22] ^ref-seeds";
const SHED: &str = "---\ntype: \"[[area]]\"\n---\n\n# Shed\n";

fn reference(parent: &str, embed: &str) -> String {
    format!(
        "---\ntype: \"[[ref]]\"\nstatus: ready # so far\nparent: \"[[{parent}]]\"\n---\n\n# Seeds\n\n![[{embed}]]\n"
    )
}

fn shed(shed: &str) -> Vault {
    let vault = vault();
    vault.put("shed.md", shed);
    vault.put(REFERENCE, &reference("shed", "shed#^ref-seeds"));
    vault.commit();
    vault
}

fn insert() -> InsertReading {
    InsertReading {
        block: format!("{LINE}\n  - a warning"),
        reference: REFERENCE.to_string(),
        reading: None,
        preferred_id: None,
        is_reopened: false,
        creates_note: false,
    }
}

fn change(insert: InsertReading) -> Queued {
    Queued {
        target: Target {
            path: "shed.md".to_string(),
            block: Some("ref-seeds".to_string()),
        },
        operation: Operation::InsertReading(insert).to_value(),
        ..queued("q-1", 1, &[])
    }
}

fn read_again() -> Queued {
    change(InsertReading {
        is_reopened: true,
        ..insert()
    })
}

/// Why the change is held, or the files it makes.
fn outcome(
    vault: &Vault,
    change: &Queued,
) -> Result<BTreeMap<String, String>, String> {
    match vault.plan(change) {
        Plan::Make { files, .. } => Ok(files
            .into_iter()
            .map(|(path, bytes)| (path, String::from_utf8(bytes).unwrap()))
            .collect()),
        Plan::Hold(reason) => Err(reason),
        other => panic!("{other:?}"),
    }
}

fn settled(vault: &Vault, change: &Queued) -> Result<Option<Settled>, String> {
    let settings = note_tasks::read_settings(&vault.root);
    let record = operation::record(&vault.root, change, &settings);
    let evidence = Evidence::gather(&vault.root, &vault.env, [record].iter());
    settle(&vault.root, &evidence, change)
}

#[test]
fn the_task_goes_in_with_everything_under_it() {
    let vault = shed(SHED);
    let files = outcome(&vault, &change(insert())).unwrap();
    assert_eq!(
        files,
        BTreeMap::from([(
            "shed.md".to_string(),
            format!("{SHED}{LINE}\n  - a warning\n")
        )]),
        "the reference is right already"
    );
}

#[test]
fn an_id_that_was_given_away_changes_the_reference_with_the_task() {
    let vault = shed(&format!("{SHED}\n- [ ] #task Sort seeds ^ref-seeds\n"));
    vault.put(
        "garden.md",
        "# Garden\n\n- [ ] #task Sow [[ref/chat/seeds#^h-1|this]] [[shed#^ref-seeds]] ^sow\n- See [[shed#^ref-seeds]]\n",
    );
    vault.commit();
    let files = outcome(&vault, &change(insert())).unwrap();
    assert!(files["shed.md"].contains("Sort seeds ^ref-seeds\n"));
    assert!(files["shed.md"].contains("[created::2026-12-22] ^ref-seeds-2\n"));
    assert_eq!(
        files[REFERENCE],
        reference("shed", "shed#^ref-seeds-2"),
        "with the comment and all"
    );
    assert_eq!(
        files["garden.md"],
        "# Garden\n\n- [ ] #task Sow [[ref/chat/seeds#^h-1|this]] [[shed#^ref-seeds-2]] ^sow\n- See [[shed#^ref-seeds]]\n",
        "only a follow-up of the reference meant the reading task"
    );
}

#[test]
fn an_id_in_the_archive_is_taken_too() {
    let vault = shed(SHED);
    vault.put(
        "done/shed_done.md",
        "---\nparent: \"[[shed]]\"\n---\n\n- [x] #task Sort seeds ^ref-seeds\n",
    );
    vault.commit();
    let files = outcome(&vault, &change(insert())).unwrap();
    assert!(files["shed.md"].contains(" ^ref-seeds-2\n"), "{files:?}");
}

#[test]
fn an_id_promised_in_the_other_note_of_a_pair_is_taken_too() {
    let vault = shed(
        "---\ntype: \"[[area]]\"\nidea_note: \"[[shed_ideas]]\"\n---\n\n# Shed\n\n- [ ] #task Sort seeds ^ref-seeds\n",
    );
    vault.put(
        "shed_ideas.md",
        "---\nparent: \"[[shed]]\"\ntype: \"[[idea_note]]\"\n---\n\n## Tasks\n",
    );
    vault.commit();
    let parked = Queued {
        target: Target {
            path: "shed_ideas.md".to_string(),
            block: Some("ref-seeds-2".to_string()),
        },
        ..queued("q-2", 2, &[])
    };
    vault.append(&[change(insert()), parked]);
    let files = outcome(&vault, &change(insert())).unwrap();
    assert!(files["shed.md"].contains(" ^ref-seeds-3\n"), "{files:?}");
}

#[test]
fn a_reading_task_that_is_there_is_taken_over_once() {
    let known = LINE.replace("ref-seeds", "ref-kernels");
    let vault = shed(&format!("{SHED}\n{known}\n"));
    let files = outcome(&vault, &change(insert())).unwrap();
    assert_eq!(
        files,
        BTreeMap::from([(
            REFERENCE.to_string(),
            reference("shed", "shed#^ref-kernels")
        )])
    );

    vault.put(REFERENCE, &files[REFERENCE]);
    vault.commit();
    let plan = vault.plan(&change(insert()));
    assert!(matches!(plan, Plan::Done { .. }), "{plan:?}");

    vault.put("garden.md", &format!("# Garden\n\n{LINE}\n"));
    vault.commit();
    let reason = outcome(&vault, &change(insert())).unwrap_err();
    assert!(reason.contains("has 2 open reading tasks"), "{reason}");
}

#[test]
fn a_finished_reading_only_counts_when_it_is_not_read_again() {
    let read = LINE.replace("- [ ]", "- [x]");
    let vault = shed(SHED);
    vault.put(
        "done/shed_done.md",
        &format!("---\nparent: \"[[shed]]\"\n---\n\n{read}\n"),
    );
    vault.commit();
    let files = outcome(&vault, &change(insert())).unwrap();
    assert!(!files.contains_key("shed.md"), "{files:?}");
    let files = outcome(&vault, &read_again()).unwrap();
    assert!(files["shed.md"].contains(" ^ref-seeds-2\n"), "{files:?}");

    let open = LINE.replace("- [ ]", "- [/]");
    vault.put(
        "done/shed_done.md",
        &format!("---\nparent: \"[[shed]]\"\n---\n\n{open}\n"),
    );
    vault.commit();
    let reason = outcome(&vault, &read_again()).unwrap_err();
    assert!(
        reason.contains("is in the archive done/shed_done"),
        "{reason}"
    );
}

#[test]
fn the_task_follows_a_renamed_note_that_both_links_name() {
    let vault = shed(SHED);
    fs::remove_file(vault.root.join("shed.md")).unwrap();
    vault.put("barn.md", SHED);
    vault.commit();
    let gone = "shed no longer exists.";
    assert_eq!(outcome(&vault, &change(insert())).unwrap_err(), gone);
    for (parent, embed) in [
        ("barn", "shed#^ref-seeds"),
        ("shed", "barn#^ref-seeds"),
        ("barn", "barn#^something-else"),
    ] {
        vault.put(REFERENCE, &reference(parent, embed));
        vault.commit();
        let found = outcome(&vault, &change(insert()));
        assert_eq!(found.unwrap_err(), gone, "{parent} {embed}");
    }

    vault.put(REFERENCE, &reference("barn", "barn#^ref-seeds"));
    vault.commit();
    let files = outcome(&vault, &change(insert())).unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), ["barn.md"]);
}

#[test]
fn a_note_that_takes_no_tasks_and_a_reference_that_went_need_an_answer() {
    let vault = shed(SHED);
    vault.put("shed.md", "---\ntype: \"[[dash]]\"\n---\n\n# Shed\n");
    vault.commit();
    assert_eq!(
        outcome(&vault, &change(insert())).unwrap_err(),
        "shed is no longer an area or project note."
    );
    vault.put("shed.md", SHED);
    fs::remove_file(vault.root.join(REFERENCE)).unwrap();
    vault.commit();
    assert_eq!(
        outcome(&vault, &change(insert())).unwrap_err(),
        "ref/chat/seeds no longer exists."
    );
    assert_eq!(settled(&vault, &change(insert())), Ok(None));
}

#[test]
fn a_new_inbox_starts_with_the_task() {
    let vault = shed(SHED);
    let said = reference("mac_inbox", "mac_inbox#^ref-seeds");
    vault.put(REFERENCE, &said);
    vault.commit();
    let inbox = |creates_note| {
        let mut change = change(InsertReading {
            creates_note,
            ..insert()
        });
        change.target.path = "mac_inbox.md".to_string();
        change
    };
    assert_eq!(
        outcome(&vault, &inbox(false)).unwrap_err(),
        "mac_inbox no longer exists."
    );
    let files = outcome(&vault, &inbox(true)).unwrap();
    assert!(files["mac_inbox.md"].contains(LINE), "{files:?}");
}

#[test]
fn what_makes_no_sense_is_not_added() {
    let vault = shed(SHED);
    let is_refused = |change: &Queued| outcome(&vault, change).is_err();
    let wrong = |edit: &dyn Fn(&mut InsertReading)| {
        let mut insert = insert();
        edit(&mut insert);
        change(insert)
    };
    for change in [
        wrong(&|it| it.reference = "ref/chat/kernels.md".to_string()),
        wrong(&|it| it.reference = "../seeds.md".to_string()),
        wrong(&|it| it.reference = "seeds.md".to_string()),
        wrong(&|it| it.block = it.block.replace(" #ref", "")),
        wrong(&|it| it.block = format!("{}\n{LINE}", it.block)),
        wrong(&|it| it.preferred_id = Some("no id".to_string())),
    ] {
        assert!(is_refused(&change), "{:#}", change.operation);
    }
    let mut elsewhere = change(insert());
    elsewhere.target.path = "ref/chat/seeds.md".to_string();
    assert!(is_refused(&elsewhere));
    let mut unnamed = change(insert());
    unnamed.target.block = None;
    assert!(is_refused(&unnamed));
}

#[test]
fn a_dropped_task_settles_the_status_of_its_reference() {
    let vault = shed(SHED);
    let after = |vault: &Vault, change: &Queued| {
        let settled = settled(vault, change).unwrap().unwrap();
        assert_eq!(settled.reference, REFERENCE);
        (settled.status, settled.after)
    };
    let with = |status: &str| {
        let text = reference("shed", "shed#^ref-seeds");
        Some(text.replace("status: ready #", &format!("status: {status} #")))
    };
    assert_eq!(
        after(&vault, &change(insert())),
        ("abandoned", with("abandoned"))
    );

    // Something read before stays read.
    let archive = |mark: &str| {
        format!(
            "---\nparent: \"[[shed]]\"\n---\n\n{}\n",
            LINE.replace("- [ ]", mark)
        )
    };
    vault.put("done/shed_done.md", &archive("- [x]"));
    vault.commit();
    assert_eq!(after(&vault, &read_again()), ("read", with("read")));
    vault.put("done/shed_done.md", &archive("- [-]"));
    vault.commit();
    assert_eq!(
        after(&vault, &read_again()),
        ("abandoned", with("abandoned"))
    );

    // Another reading task decides about the status itself.
    vault.put("garden.md", &format!("# Garden\n\n{LINE}\n"));
    vault.commit();
    assert_eq!(settled(&vault, &read_again()), Ok(None));

    vault.put("garden.md", "# Garden\n");
    vault.put(REFERENCE, "# Seeds\n");
    vault.commit();
    assert_eq!(
        settled(&vault, &change(insert())).unwrap_err(),
        "Bob cannot set the status of ref/chat/seeds to abandoned; do that by hand first."
    );
}

#[test]
fn a_reader_finds_the_queued_task_and_what_a_note_will_be() {
    let vault = shed(SHED);
    vault.append(&[change(insert())]);
    let folder = vault.root.join("ref");
    let index = RefTaskIndex::build(&vault.root, &folder);
    let [task] = index.candidates(REFERENCE) else {
        panic!("{index:?}");
    };
    let queued = task.queued.as_ref().unwrap();
    assert_eq!((queued.host.as_str(), queued.is_held), ("apollo", false));
    assert_eq!(task.place(), "shed.md (still queued)");
    assert!(!is_made(&vault.root, &insert()));

    let projection = Projection::read(&vault.root, &vault.env).unwrap();
    assert!(projection.stuck.is_empty(), "{projection:?}");

    vault.put("shed.md", &format!("{SHED}\n{LINE}\n"));
    let index = RefTaskIndex::build(&vault.root, &folder);
    let [task] = index.candidates(REFERENCE) else {
        panic!("{index:?}");
    };
    assert_eq!(task.queued, None, "the note's own task counts");
    assert!(is_made(&vault.root, &insert()));
}
