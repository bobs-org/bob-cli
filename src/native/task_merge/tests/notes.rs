//! Merges into records, notebooks, and prose notes (`docs/task-merge.md` §4).

use super::{super::note_place::settle_container, *};
use crate::native::notebooks::rules::contains_checkbox_rows;

const ALBUM: &str = concat!(
    "---\n",
    "type: [[album]]\n",
    "parent: \"[[dev]]\"\n",
    "emoji: ❓\n",
    "summary: Open questions.\n",
    "record:\n",
    "  noun: question\n",
    "  label: Question\n",
    "  dated_notes: true\n",
    "  fields:\n",
    "    status:\n",
    "      required: true\n",
    "      values:\n",
    "        open: \"Open\"\n",
    "---\n",
    "# Questions\n",
);

const HEAD: &str = concat!(
    "---\n",
    "parent: \"[[question]]\"\n",
    "type: \"[[record]]\"\n",
    "title: How long will the disk last?\n",
    "status: open\n",
    "created: 2026-10-01T09:00\n",
    "---\n",
);

const ESSAY: &str = concat!(
    "---\ntype: [[prose]]\ntitle: On disks\n---\n",
    "Opening.\n\n",
    "## 1. Causes\n\n",
    "- Logs grow\n",
    "  - Nightly\n\n",
    "### Fixes\n\n",
    "Some text.\n",
);

const LAB: &str = concat!(
    "---\naliases:\n- Bench\ntype: \"[[notebook]]\"\n---\n",
    "# Lab\n\n",
    "- Old note [created::2026-10-01] ^old\n",
    "  - Detail ^detail\n\n",
    "## Ideas\n\n",
    "- First idea [created::2026-10-02]\n",
);

/// What `^watch` becomes at the top level or in a section of a notebook.
const STAMPED: &str = concat!(
    "- Watch the disk [created::2026-11-03]\n",
    "  - Ask Ana\n    - She has a graph\n",
);

const TASK: &str =
    "- [ ] #task Watch the disk ^watch\n\t- Ask Ana\n\t\t- She has a graph\n";

fn vault(record: &str) -> VaultSnapshot {
    let record = format!("{HEAD}{record}");
    snapshot(&[
        ("dev.md", "---\ntype: [[area]]\n---\n# Dev\n"),
        ("tasks.md", TASK),
        ("question.md", ALBUM),
        ("question/disk_life.md", &record),
        ("essay.md", ESSAY),
        ("lab.md", LAB),
    ])
}

fn beneath(parent: &str) -> MergeContainer {
    MergeContainer::NoteBullet(locator(parent))
}

fn note(address: &str) -> MergeContainer {
    MergeContainer::Note {
        note: address.to_string(),
    }
}

fn section(address: &str, title: &str) -> MergeContainer {
    MergeContainer::Section {
        note: address.to_string(),
        selector: DrawerSelector {
            text: title.to_string(),
            exact: false,
        },
    }
}

/// Plan as `signer`, on the same clock as [`plan`].
fn plan_as(
    snapshot: &VaultSnapshot,
    request: &MergeRequest,
    signer: Option<&str>,
) -> Result<MergePlan, MergeError> {
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let note_index = NoteIndex::from_paths(snapshot.notes.keys().cloned());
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
        signer,
        record_folder: None,
        record_areas: None,
    };
    plan_task_merge(snapshot, request, &context)
}

/// The text a merge leaves in `path`.
fn merged(
    before: &VaultSnapshot,
    target: MergeContainer,
    path: &str,
) -> String {
    let plan = plan(before, &request(&["tasks:watch"], target))
        .unwrap_or_else(|error| panic!("{path}: {error:?}"));
    plan.postimages[Path::new(path)].clone()
}

#[test]
fn mg41_a_bare_record_takes_dated_and_signed_notes() {
    let copied = "  - Ask Ana\n    - She has a graph\n";
    let titled = format!("- *2026-11-03 14:32* — Watch the disk\n{copied}");
    let disk = "question/disk_life.md";
    for (body, expected) in [
        ("", format!("\n## Notes\n\n{titled}")),
        (
            "\n## Notes\n\n- *2026-10-01 09:00* — It filled twice\n\n## Evidence\n\n- Graph\n",
            format!(
                "\n## Notes\n\n- *2026-10-01 09:00* — It filled twice\n{titled}\n## Evidence\n\n- Graph\n"
            ),
        ),
        (
            "\n## Evidence\n\n- Graph\n",
            format!("\n## Notes\n\n{titled}\n## Evidence\n\n- Graph\n"),
        ),
    ] {
        let after = merged(&vault(body), note("question/disk_life"), disk);
        assert_eq!(after, format!("{HEAD}{expected}"));
    }

    let request = request(&["tasks:watch"], note("question/disk_life"));
    let signed = plan_as(&vault(""), &request, Some("apollo.scout"))
        .expect("an agent's merge");
    assert!(signed.postimages[Path::new(disk)]
        .contains("- *2026-11-03 14:32 · 🤖 apollo.scout* — Watch the disk\n"));

    // An album that does not date its notes gets the bare title.
    let mut undated = vault("");
    undated.notes.insert(
        PathBuf::from("question.md"),
        ALBUM.replace("  dated_notes: true\n", ""),
    );
    let plain = plan_as(&undated, &request, Some("apollo.scout"))
        .expect("an undated album");
    assert_eq!(
        plain.postimages[Path::new(disk)],
        format!("{HEAD}\n## Notes\n\n- Watch the disk\n{copied}")
    );

    let record = &signed.records[0];
    let target = &record.target;
    assert_eq!(target.note_kind, Some(MergeNoteKind::Record));
    assert_eq!(target.kind, "section");
    assert_eq!(target.section.as_deref(), Some("Notes"));
    assert_eq!(
        target.title.as_deref(),
        Some("❓ How long will the disk last?")
    );
    assert!(target.created);
    assert_eq!(target.line, Some(9));
}

#[test]
fn mg42_a_record_section_takes_undated_notes() {
    let bullets = "- Watch the disk\n  - Ask Ana\n    - She has a graph\n";
    let body = "\n## Raw Evidence\n\n- Graph\n";
    let disk = "question/disk_life.md";
    for (title, expected) in [
        ("raw-evidence", format!("{body}{bullets}")),
        ("RAW EVIDENCE", format!("{body}{bullets}")),
        ("next steps", format!("{body}\n## Next Steps\n\n{bullets}")),
        (
            "\"raw evidnce\"",
            format!("{body}\n## raw evidnce\n\n{bullets}"),
        ),
    ] {
        let target = section("question/disk_life", title);
        assert_eq!(
            merged(&vault(body), target, disk),
            format!("{HEAD}{expected}"),
            "{title}"
        );
    }
    // `Notes` by name is the same place as the bare record.
    for title in ["notes", "\"Notes\""] {
        assert_eq!(
            merged(&vault(body), section("question/disk_life", title), disk),
            merged(&vault(body), note("question/disk_life"), disk),
            "{title}"
        );
    }
    for (body, title, code) in [
        (body, "raw evidnce", "record_section_near_miss"),
        (
            "\n## Evidence\n\n## evidence\n",
            "evidence",
            "record_section_ambiguous",
        ),
        (body, " ", "merge_section_reserved"),
    ] {
        let error = plan(
            &vault(body),
            &request(&["tasks:watch"], section("question/disk_life", title)),
        )
        .expect_err(title);
        assert_eq!(error.code, code, "{title}: {}", error.message);
    }
}

#[test]
fn mg43_a_prose_section_takes_plain_notes() {
    let bullets = "- Watch the disk\n  - Ask Ana\n    - She has a graph\n";
    let essay = |target| merged(&vault(""), target, "essay.md");
    assert_eq!(
        essay(section("essay", "causes")),
        ESSAY.replace("  - Nightly\n", &format!("  - Nightly\n{bullets}"))
    );
    assert_eq!(
        essay(section("essay", "fixes")),
        ESSAY.replace("### Fixes\n\n", &format!("### Fixes\n\n{bullets}\n"))
    );
    assert_eq!(
        essay(section("essay", "open questions")),
        format!("{ESSAY}\n## Open Questions\n\n{bullets}")
    );
    let mut windows = vault("");
    windows
        .notes
        .insert(PathBuf::from("essay.md"), ESSAY.replace('\n', "\r\n"));
    assert_eq!(
        merged(&windows, section("essay", "causes"), "essay.md"),
        essay(section("essay", "causes")).replace('\n', "\r\n")
    );

    let request = request(&["tasks:watch"], section("essay", "fixes"));
    let plan = plan(&vault(""), &request).expect("merge into prose");
    let target = &plan.records[0].target;
    assert_eq!(target.note_kind, Some(MergeNoteKind::Prose));
    assert_eq!(target.title.as_deref(), Some("On disks"));
    assert_eq!(target.section.as_deref(), Some("Fixes"));
    assert_eq!((target.line, target.created), (Some(12), false));
    assert_eq!(
        plan.write_order,
        [PathBuf::from("essay.md"), PathBuf::from("tasks.md")]
    );
}

#[test]
fn mg44_notes_without_tasks_take_no_checkboxes() {
    let task = concat!(
        "- [ ] #task Watch the disk ^watch\n",
        "\t- [ ] Open\n",
        "\t\t- [x] Done under it\n",
        "\t- [-] Dropped\n",
        "\t- [x] #task Filed [completion:: 2026-11-01] ^filed\n",
        "\t1. [ ] First\n",
        "\t- Example:\n",
        "\t\t```\n",
        "\t\t- [ ] sample\n",
        "\t\t```\n",
        "\t- [ ] Late [created_at:: 2026-11-02T08:15]\n",
        "\t\t- One\n",
        "\t\t\t- Two\n",
        "\t\t\t\t```\n",
        "\t\t\t\t- [ ] deep sample\n",
        "\t\t\t\t```\n",
    );
    let mut before = vault("");
    before
        .notes
        .insert(PathBuf::from("tasks.md"), task.to_string());
    let plain = concat!(
        "  - Open\n",
        "    - Done under it\n",
        "  - ~~Dropped~~\n",
        "  - Filed\n",
        "  1. First\n",
        "  - Example:\n",
        "    ```\n",
        "    - [ ] sample\n",
        "    ```\n",
        "  - *2026-11-02 08:15* — Late\n",
        "    - One\n",
        "      - Two\n",
        "        ```\n",
        "        - [ ] deep sample\n",
        "        ```\n",
    );
    let deeper = plain
        .lines()
        .map(|line| format!("  {line}\n"))
        .collect::<String>();
    for (target, path, plain) in [
        (note("question/disk_life"), "question/disk_life.md", plain),
        (section("essay", "causes"), "essay.md", plain),
        (note("lab"), "lab.md", plain),
        (section("lab", "ideas"), "lab.md", plain),
        (beneath("lab:old"), "lab.md", &deeper),
    ] {
        let plan = plan(&before, &request(&["tasks:watch"], target))
            .expect("merge checkboxes");
        let after = &plan.postimages[Path::new(path)];
        assert!(after.contains(plain), "{after}");
        assert!(!contains_checkbox_rows(after), "{after}");
        let info = &plan.records[0].consequences[0];
        assert_eq!(
            (info.kind.as_str(), info.tone.as_str(), info.text.as_str()),
            (
                "checkboxes_plain",
                "info",
                "6 checkboxes become plain bullets"
            )
        );
    }
    // Areas hold tasks, so their sections keep the boxes.
    let area =
        plan(&before, &request(&["tasks:watch"], section("dev", "ideas")))
            .expect("merge into an area");
    assert!(area.postimages[Path::new("dev.md")].contains("\t- [ ] Open\n"));
    assert!(area.records[0].consequences.is_empty());
    assert_eq!(area.records[0].target.note_kind, None);
    assert_eq!(area.records[0].target.title, None);
}

#[test]
fn mg45_a_note_that_takes_no_merge_says_what_to_name() {
    let mut before = vault("");
    for (path, text) in [
        ("other/disk_lfe.md", "---\ntype: [[area]]\n---\n"),
        ("root.md", "# Root\n"),
        ("loose.md", "Just text\n"),
        (
            "ref/harbor.md",
            "---\ntype: [[ref]]\nparent: \"[[dev]]\"\n---\n",
        ),
        ("daily/2026-11-03.md", "## Pomodoros\n"),
        ("bank/2026-11.md", "---\ntype: [[bank_month]]\n---\n"),
        ("mail/hello.md", "---\ntype: [[mail]]\n---\n"),
        ("done/dev.md", "---\ntype: [[done]]\n---\n"),
        ("broken.md", "---\ntype: [[album]]\n---\n"),
        ("broken/one.md", HEAD),
    ] {
        before.notes.insert(PathBuf::from(path), text.to_string());
    }
    let disk = section("question/disk_life", "evidence");
    let cases = [
        (
            note("question"),
            "album_holds_no_tasks",
            "question is an album; pick a record: @question/…",
        ),
        (
            section("question", "notes"),
            "album_holds_no_tasks",
            "question is an album; pick a record: @question/…",
        ),
        (
            note("question/^new"),
            "merge_creates_no_record",
            "> adds to an existing record; create it first, then merge",
        ),
        // A record that is missing is never another note of that name.
        (
            note("question/disk_lfe"),
            "record_not_found",
            "record `disk_lfe` does not exist in question; did you mean `@question/disk_life`?",
        ),
        (
            section("question/unknown", "notes"),
            "record_not_found",
            "record `unknown` does not exist in question",
        ),
        (
            note("question/tracks/open"),
            "merge_note_unsupported",
            "question/tracks/open is a track that Bob writes; pick a record: @question/…",
        ),
        (
            note("essay"),
            "prose_holds_no_tasks",
            "a prose note holds no tasks; name a section: @essay#…",
        ),
        (
            note("question/disk_life#Evidence"),
            "merge_into_note_without_section",
            "name the section on its own: -i question/disk_life -s 'Evidence'",
        ),
        (
            note("dev"),
            "merge_into_note_without_section",
            "a note holds tasks; use `bob task move -t dev`, or name a section with -s",
        ),
        (note("nowhere"), "task_not_found", "no note matches `nowhere`"),
        (
            note("ref/harbor"),
            "merge_note_unsupported",
            "ref/harbor is a reference note, so a merge cannot add to it; name a task or section of its home, @dev",
        ),
        (
            section("root", "notes"),
            "merge_note_unsupported",
            "root is the vault root, so a merge cannot add to it; name a task, a record, a notebook, or a section of an area, project, or prose note",
        ),
        (
            note("lab#Ideas"),
            "merge_into_note_without_section",
            "name the section on its own: -i lab -s 'Ideas'",
        ),
        (
            beneath("dev:old"),
            "notebook_parent_not_found",
            "dev is not a notebook",
        ),
    ];
    for (target, code, message) in cases {
        let error = plan(&before, &request(&["tasks:watch"], target))
            .expect_err(message);
        assert_eq!((error.code, error.message.as_str()), (code, message));
    }
    for (address, kind) in [
        ("daily/2026-11-03", "a daily note"),
        ("bank/2026-11", "a bank note"),
        ("mail/hello", "a mail note"),
        ("done/dev", "an archive note"),
        ("loose", "an untyped note"),
    ] {
        let error = plan(&before, &request(&["tasks:watch"], note(address)))
            .expect_err(address);
        assert_eq!(error.code, "merge_note_unsupported");
        assert!(
            error.message.starts_with(&format!("{address} is {kind}, ")),
            "{}",
            error.message
        );
    }
    let broken = plan(&before, &request(&["tasks:watch"], note("broken/one")))
        .expect_err("an album with no schema");
    assert_eq!(broken.code, "album_schema_invalid");

    // The refusals that guard a cancelled source still hold.
    before.notes.insert(
        PathBuf::from("waiting.md"),
        "- [ ] #task Waits ^waits\n\t- ⛓️ **DEPENDS ON:** [[tasks#^watch]]\n"
            .to_string(),
    );
    for target in [disk, note("lab"), beneath("lab:old")] {
        let error = plan(&before, &request(&["tasks:watch"], target))
            .expect_err("a dependent has no task to wait on");
        assert_eq!(error.code, "merge_section_has_dependents");
    }
}

#[test]
fn mg46_a_retry_finds_the_same_place_however_it_is_named() {
    let before = vault("\n## Evidence\n\n- Graph\n");
    for (first, link, retries) in [
        (
            note("question/disk_life"),
            "question/disk_life#Notes",
            vec![
                note("question/disk_life"),
                note("Question/Disk_Life.md"),
                note("disk_life"),
                note("question/disk_life|The disk"),
                section("question/disk_life", "notes"),
            ],
        ),
        (
            section("question/disk_life", "evidence"),
            "question/disk_life#Evidence",
            vec![
                section("disk_life", "EVIDENCE"),
                section("question/disk_life", "\"Evidence\""),
            ],
        ),
        (
            section("question/disk_life", "next-steps"),
            "question/disk_life#Next Steps",
            vec![
                section("question/disk_life", "next-steps"),
                section("question/disk_life", "Next Steps"),
            ],
        ),
        (
            section("essay", "cau"),
            "essay#1. Causes",
            vec![section("essay", "cau"), section("essay", "1. Causes")],
        ),
        (
            section("essay", "open questions"),
            "essay#Open Questions",
            vec![section("essay", "open-questions")],
        ),
        (
            note("lab"),
            "lab",
            vec![note("lab"), note("Lab.md"), note("lab|Bench")],
        ),
        (
            section("lab", "ideas"),
            "lab#Ideas",
            vec![section("lab", "IDEAS"), section("lab", "\"Ideas\"")],
        ),
        (
            section("lab", "open-questions"),
            "lab#Open Questions",
            vec![section("lab", "Open Questions")],
        ),
        (
            beneath("lab:old"),
            "lab#^old",
            vec![beneath("lab:old"), beneath("[[Lab#^old]]")],
        ),
    ] {
        let first = plan(&before, &request(&["tasks:watch"], first))
            .expect("first run");
        let source = &first.postimages[Path::new("tasks.md")];
        assert!(
            source.contains(&format!("📥 merged into [[{link}]]\n")),
            "{source}"
        );
        let after = after_merge(&before, &first);
        for target in retries {
            let label = format!("{target:?}");
            let again = plan(&after, &request(&["tasks:watch"], target))
                .unwrap_or_else(|error| panic!("{label}: {error:?}"));
            assert!(again.postimages.is_empty(), "{label}");
            assert_eq!(outcomes(&again), [MergeOutcome::Unchanged], "{label}");
            let target = &again.records[0].target;
            assert_eq!(
                target.section, first.records[0].target.section,
                "{label}"
            );
            assert!(!target.created, "{label}");
            assert_eq!(target.line.is_none(), link == "lab", "{label}");
            let place = match link.split_once('#') {
                Some((_, place)) => format!(" › {place}"),
                None => String::new(),
            };
            assert_eq!(
                again.records[0].message,
                format!(
                    "Already merged into “{}{place}”",
                    target.title.as_deref().expect("note title"),
                )
            );
        }
        // The same task cannot go to a second place.
        let elsewhere = plan(
            &after,
            &request(&["tasks:watch"], section("question/disk_life", "other")),
        )
        .expect_err("already merged elsewhere");
        assert_eq!(elsewhere.code, "merge_source_closed");
    }
}

#[test]
fn mg47_a_reading_is_linked_in_a_note_without_tasks() {
    let mut before = vault("");
    before
        .notes
        .insert(PathBuf::from("reads.md"), HARBOR_TASK.to_string());
    before
        .notes
        .insert(PathBuf::from(HARBOR), HARBOR_NOTE.to_string());
    let link = HARBOR_BULLET.trim_end().trim_start_matches("- ");
    for (target, path, bullet) in [
        (
            note("question/disk_life"),
            "question/disk_life.md",
            format!("- *2026-11-03 14:32* — {link}\n"),
        ),
        (
            section("question/disk_life", "evidence"),
            "question/disk_life.md",
            format!("- {link}\n"),
        ),
        (
            section("essay", "causes"),
            "essay.md",
            format!("- {link}\n"),
        ),
        (
            note("lab"),
            "lab.md",
            format!("\n- {link} [created::2026-11-03]\n"),
        ),
        (
            section("lab", "ideas"),
            "lab.md",
            format!("\n- {link} [created::2026-11-03]\n"),
        ),
        (
            beneath("lab:old"),
            "lab.md",
            format!("  - Detail ^detail\n  - {link}\n"),
        ),
    ] {
        let request = request(&["reads:ref-harbor"], target);
        let first = plan(&before, &request).expect("link a reading");
        assert_eq!(outcomes(&first), [MergeOutcome::Linked]);
        assert!(!first.postimages.contains_key(Path::new("reads.md")));
        let after = &first.postimages[Path::new(path)];
        assert!(after.contains(&bullet), "{after}");
        let again =
            plan(&after_merge(&before, &first), &request).expect("second run");
        assert_eq!(outcomes(&again), [MergeOutcome::Unchanged]);
        assert!(again.postimages.is_empty(), "{:?}", again.postimages);
    }
}

#[test]
fn mg48_the_album_index_lands_between_the_record_and_the_source() {
    let before = vault("");
    let request = request(&["tasks:watch"], note("question/disk_life"));
    let first = plan(&before, &request).expect("stage the index");
    assert_eq!(
        first.write_order,
        [
            PathBuf::from("question/disk_life.md"),
            PathBuf::from("question.md"),
            PathBuf::from("tasks.md"),
        ]
    );
    let album = &first.postimages[Path::new("question.md")];
    assert!(
        album.contains("[[question/disk_life|How long will the disk last?]]"),
        "{album}"
    );
    // A current index is left alone.
    let mut current = before.clone();
    current
        .notes
        .insert(PathBuf::from("question.md"), album.clone());
    let second = plan(&current, &request).expect("a current index");
    assert_eq!(
        second.write_order,
        [
            PathBuf::from("question/disk_life.md"),
            PathBuf::from("tasks.md")
        ]
    );
}

#[test]
fn mg49_several_sources_land_in_typed_order() {
    let mut before = vault("");
    before.notes.insert(
        PathBuf::from("tasks.md"),
        format!("{TASK}\n- [ ] #task Clean up ^clean\n\t- [ ] Script it\n"),
    );
    for (target, path, stamp) in [
        (
            note("question/disk_life"),
            "question/disk_life.md",
            "*2026-11-03 14:32* — ",
        ),
        (
            section("question/disk_life", "evidence"),
            "question/disk_life.md",
            "",
        ),
        (section("essay", "causes"), "essay.md", ""),
    ] {
        let plan =
            plan(&before, &request(&["tasks:clean", "tasks:watch"], target))
                .expect("merge both");
        let after = &plan.postimages[Path::new(path)];
        assert!(after.contains(&format!("- {stamp}Clean up\n")), "{after}");
        assert!(
            after.contains(&format!(
                "  - Script it\n- {stamp}Watch the disk\n  - Ask Ana\n"
            )),
            "{after}"
        );
        assert_eq!(plan.records[0].consequences.len(), 1);
        assert!(plan.records[1].consequences.is_empty());
    }
}

#[test]
fn mg50_a_notebook_takes_stamped_notes() {
    let detail = "  - Detail ^detail\n";
    let top = LAB.replace(detail, &format!("{detail}\n{STAMPED}"));
    for (target, expected) in [
        (note("lab"), top.clone()),
        (section("lab", "ideas"), format!("{LAB}\n{STAMPED}")),
        (
            section("lab", "open questions"),
            format!("{LAB}\n## Open Questions\n\n{STAMPED}"),
        ),
        (
            section("lab", "\"idea\""),
            format!("{LAB}\n## idea\n\n{STAMPED}"),
        ),
    ] {
        let label = format!("{target:?}");
        assert_eq!(merged(&vault(""), target, "lab.md"), expected, "{label}");
    }
    // With no note yet, a YAML list is not taken for one, and children nest
    // with a tab because there is no indentation to match.
    let mut before = vault("");
    let empty = "---\naliases:\n- Bench\ntype: \"[[notebook]]\"\n---\n";
    before
        .notes
        .insert(PathBuf::from("lab.md"), empty.to_string());
    assert_eq!(
        merged(&before, note("lab"), "lab.md"),
        format!("{empty}\n{}", STAMPED.replace("  ", "\t"))
    );
    before
        .notes
        .insert(PathBuf::from("lab.md"), LAB.replace('\n', "\r\n"));
    assert_eq!(
        merged(&before, note("lab"), "lab.md"),
        top.replace('\n', "\r\n")
    );

    for (lab, title, code) in [
        (LAB, "idea", "notebook_section_near_miss"),
        (LAB, " ", "merge_section_reserved"),
        (
            "---\ntype: \"[[notebook]]\"\n---\n## A\n\n## A\n",
            "a",
            "notebook_section_ambiguous",
        ),
    ] {
        before
            .notes
            .insert(PathBuf::from("lab.md"), lab.to_string());
        let error =
            plan(&before, &request(&["tasks:watch"], section("lab", title)))
                .expect_err(code);
        assert_eq!(error.code, code, "{}", error.message);
    }
}

#[test]
fn mg51_a_notebook_note_takes_unstamped_notes_beneath_it() {
    let detail = "  - Detail ^detail\n";
    let nested = |indent: &str| {
        STAMPED
            .replace(" [created::2026-11-03]", "")
            .lines()
            .map(|line| format!("{indent}{line}\n"))
            .collect::<String>()
    };
    for (parent, indent) in [("lab:old", "  "), ("lab:detail", "    ")] {
        assert_eq!(
            merged(&vault(""), beneath(parent), "lab.md"),
            LAB.replace(detail, &format!("{detail}{}", nested(indent))),
            "{parent}"
        );
    }

    // `note:id` is a task everywhere but in a notebook.
    let before = vault("");
    let index = NoteIndex::from_paths(before.notes.keys().cloned());
    let settle = |address: &str| {
        let task = MergeContainer::Task(locator(address));
        settle_container(&before, &index, task)
    };
    assert_eq!(settle("lab:old"), beneath("lab:old"));
    for address in ["tasks:watch", "nowhere:x"] {
        assert_eq!(settle(address), MergeContainer::Task(locator(address)));
    }

    let mut stray = before.clone();
    stray.notes.insert(
        PathBuf::from("lab.md"),
        format!("{LAB}- [ ] #task Stray ^stray\n"),
    );
    for (parent, message) in [
        ("lab:odl", "no note ^odl in lab.md — did you mean ^old?"),
        ("lab:gone", "no note ^gone in lab.md"),
        (
            "lab:stray",
            "no note ^stray in lab.md: tasks cannot parent notebook notes — use @lab",
        ),
    ] {
        let error = plan(&stray, &request(&["tasks:watch"], beneath(parent)))
            .expect_err(parent);
        assert_eq!(error.code, "notebook_parent_not_found");
        assert_eq!(error.message, message);
    }
}

#[test]
fn mg52_a_notebook_target_reports_its_place() {
    for (target, kind, section, parent, line) in [
        (note("lab"), "notebook", None, None, None),
        (
            section("lab", "ideas"),
            "section",
            Some("Ideas"),
            None,
            Some(11),
        ),
        (
            beneath("lab:old"),
            "note_bullet",
            None,
            Some("old"),
            Some(8),
        ),
    ] {
        let plan = plan(&vault(""), &request(&["tasks:watch"], target))
            .unwrap_or_else(|error| panic!("{kind}: {error:?}"));
        let target = &plan.records[0].target;
        assert_eq!(target.note_kind, Some(MergeNoteKind::Notebook));
        assert_eq!(target.title.as_deref(), Some("📓 Lab"));
        assert_eq!(target.kind, kind);
        assert_eq!(target.section.as_deref(), section);
        assert_eq!(target.block_id.as_deref(), parent);
        assert_eq!((target.line, target.created), (line, false), "{kind}");
        assert_eq!(
            plan.write_order,
            [PathBuf::from("lab.md"), PathBuf::from("tasks.md")]
        );
    }
}

#[test]
fn mg53_several_sources_stay_apart_in_a_notebook() {
    let mut before = vault("");
    before.notes.insert(
        PathBuf::from("tasks.md"),
        format!("{TASK}\n- [ ] #task Clean up ^clean\n\t- [ ] Script it\n"),
    );
    let sources = ["tasks:clean", "tasks:watch"];
    let clean = "- Clean up [created::2026-11-03]\n  - Script it\n";
    let created = plan(&before, &request(&sources, section("lab", "later")))
        .expect("merge both into a new section");
    assert_eq!(
        created.postimages[Path::new("lab.md")],
        format!("{LAB}\n## Later\n\n{clean}\n{STAMPED}")
    );
    let nested = plan(&before, &request(&sources, beneath("lab:old")))
        .expect("merge both beneath a note");
    assert!(nested.postimages[Path::new("lab.md")].contains(concat!(
        "  - Detail ^detail\n",
        "  - Clean up\n    - Script it\n",
        "  - Watch the disk\n    - Ask Ana\n      - She has a graph\n",
        "\n## Ideas\n",
    )));
}

#[test]
fn mg54_a_task_in_a_notebook_is_no_source() {
    let mut before = vault("");
    before.notes.insert(
        PathBuf::from("lab.md"),
        format!("{LAB}\n- [ ] #task Stray ^stray\n"),
    );
    for target in [section("dev", "ideas"), note("question/disk_life")] {
        let error = plan(&before, &request(&["lab:stray"], target.clone()))
            .expect_err("a stray task");
        assert_eq!(error.code, "notebook_holds_no_tasks");
        assert_eq!(
            error.message,
            "lab is a notebook and holds no tasks; move ^stray out first with `bob task move -t NOTE lab:stray`"
        );
        let error = plan(&before, &request(&["lab:old"], target))
            .expect_err("a note bullet");
        assert_eq!(error.code, "not_a_task");
    }
}
