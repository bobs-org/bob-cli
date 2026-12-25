//! Section bullets whose selector matches no heading: what is created, what
//! is refused, and the exact bytes.
use super::*;

fn created(contents: &str, selector: &str, exact: bool) -> BulletInsertion {
    plan_bullet(contents, Some(selector), exact)
        .unwrap_or_else(|error| panic!("{selector}: {}", error.message))
}

fn refused(contents: &str, selector: &str, exact: bool) -> CaptureError {
    plan_bullet(contents, Some(selector), exact).expect_err(selector)
}

/// A project note shaped like the one behind the original report.
const PROJECT_NOTE: &str = concat!(
    "---\n",
    "type: \"[[project]]\"\n",
    "---\n",
    "\n",
    "- [ ] #task Land the job ^prj\n",
    "\n",
    "## Tasks\n",
    "\n",
    "### Next & In Progress\n",
    "\n",
    "- [*] #task Apply ^apply\n",
    "\n",
    "### Blocked\n",
    "\n",
    "- [?] #task Hear back ^hear\n",
);

#[test]
fn a_project_note_gains_the_section_below_its_tasks() {
    assert_eq!(
        created(PROJECT_NOTE, "Notes", false),
        BulletInsertion {
            updated: format!("{PROJECT_NOTE}\n## Notes\n\n{BULLET}\n"),
            placement: Placement::Appended,
            created_section: Some("Notes".to_string()),
        }
    );
}

#[test]
fn appended_bytes_follow_the_end_of_the_note() {
    for (contents, before_heading, ending) in [
        ("", "", "\n"),
        ("Intro", "Intro\n\n", "\n"),
        ("Intro\n", "Intro\n\n", "\n"),
        ("Intro\n\n", "Intro\n\n", "\n"),
        ("Intro\n\n\n\n", "Intro\n\n\n\n", "\n"),
        ("A\r\nIntro", "A\r\nIntro\r\n\r\n", "\r\n"),
        ("Intro\r\n", "Intro\r\n\r\n", "\r\n"),
        ("Intro\r\n\r\n", "Intro\r\n\r\n", "\r\n"),
        ("Intro\r\n\r\n\r\n", "Intro\r\n\r\n\r\n", "\r\n"),
        // A bullet above the first heading no longer attracts the capture.
        ("- old\n\n# Title\n", "- old\n\n# Title\n\n", "\n"),
    ] {
        let heading = format!("{before_heading}## Notes{ending}");
        assert_eq!(
            append_h2_at_end(contents, "Notes"),
            heading,
            "{contents:?}"
        );
        assert_eq!(
            created(contents, "notes", false).updated,
            format!("{heading}{ending}{BULLET}{ending}"),
            "{contents:?}"
        );
    }
}

#[test]
fn a_multi_line_block_keeps_the_note_line_endings() {
    let insertion = plan_bullet_insertion(
        "Intro\r\n",
        "- parent\n\t- child",
        Some("Notes"),
        false,
        "note.md",
    )
    .expect("creates");
    assert_eq!(
        insertion.updated,
        "Intro\r\n\r\n## Notes\r\n\r\n- parent\r\n\t- child\r\n"
    );
}

#[test]
fn titles_follow_the_selector_spelling() {
    for (selector, exact, title) in [
        ("future-work", false, "Future Work"),
        ("API-keys", false, "API Keys"),
        ("C#", false, "C#"),
        ("1.3", false, "1.3"),
        ("future-work", true, "future-work"),
        ("open questions", true, "open questions"),
        ("C#", true, "C#"),
    ] {
        let insertion = created("Intro\n", selector, exact);
        assert_eq!(insertion.created_section.as_deref(), Some(title));
        // The next bullet with the same selector joins the first.
        let again = plan_bullet_insertion(
            &insertion.updated,
            "- second",
            Some(selector),
            exact,
            "note.md",
        )
        .expect("reuses the new section");
        assert_eq!(again.created_section, None);
        assert_eq!(again.placement, Placement::Inserted);
        assert_eq!(
            again.updated,
            format!("Intro\n\n## {title}\n\n{BULLET}\n- second\n")
        );
    }
}

#[test]
fn managed_titles_are_never_created() {
    for (selector, exact) in [
        ("tasks", false),
        ("Tasks", true),
        ("blocked", false),
        ("Blocked", true),
        ("Next & In Progress", true),
        ("Done & Canceled", true),
        ("work-log", false),
        ("Work Log", true),
        ("schedule  log", true),
        ("depends-on", false),
        ("pomodoros", false),
        ("highlights", false),
        ("Snoozed", true),
        ("gaps", false),
        ("events", false),
    ] {
        for contents in ["", "Intro\n", "## Ideas\n"] {
            let error = refused(contents, selector, exact);
            assert_eq!(
                error.code(),
                Some("section_reserved"),
                "{selector}: {}",
                error.message
            );
            assert!(error.message.contains("note.md"), "{}", error.message);
        }
    }
}

#[test]
fn near_misses_of_task_headings_refuse_until_quoted() {
    let blocked = "## Tasks\n### Blocked\n- [?] #task wait\n";
    for (selector, managed, title) in [
        ("Bl", "Blocked", "Bl"),
        ("blockd", "Blocked", "Blockd"),
        ("Ta", "Tasks", "Ta"),
        ("task", "Tasks", "Task"),
    ] {
        let error = refused(blocked, selector, false);
        assert_eq!(error.code(), Some("section_reserved"), "{selector}");
        assert!(
            error.message.contains(&format!("`{managed}`")),
            "{}",
            error.message
        );
        assert!(
            error.message.contains(&format!("`#\"{title}\"`")),
            "{}",
            error.message
        );
        assert_eq!(
            created(blocked, title, true).created_section.as_deref(),
            Some(title)
        );
    }
    // Without those headings in the note, the same selectors are free.
    assert_eq!(
        created("## Ideas\n", "Bl", false)
            .created_section
            .as_deref(),
        Some("Bl")
    );
}

/// `Review`, `In Progress` and `Next` name lanes only below Tasks. A note's
/// own section with one of these titles stays a target like any other.
#[test]
fn split_lane_titles_are_managed_only_under_tasks() {
    let split = "## Tasks\n### Review\n- [/] #task a\n### In Progress\n- [/] #task b\n### Next\n- [*] #task c\n";
    for (selector, title) in [
        ("review", "Review"),
        ("in-progress", "In Progress"),
        ("Next", "Next"),
    ] {
        let error = refused(split, selector, false);
        assert_eq!(error.code(), Some("section_reserved"), "{selector}");
        assert!(
            error.message.contains(&format!("`#\"{title}\"`")),
            "{}",
            error.message
        );
        // Quoted, or without the lanes, it is a section of the note's own.
        for (contents, selector, exact) in
            [(split, title, true), ("Intro\n", selector, false)]
        {
            let insertion = created(contents, selector, exact);
            assert_eq!(insertion.created_section.as_deref(), Some(title));
            assert_eq!(
                insertion.updated,
                format!("{contents}\n## {title}\n\n{BULLET}\n")
            );
            let again = plan_bullet(&insertion.updated, Some(title), false)
                .expect("the new section is a target");
            assert_eq!(again.created_section, None);
            assert!(
                again.updated.starts_with(contents),
                "nothing goes in a lane: {}",
                again.updated
            );
        }
    }
}

#[test]
fn quoted_hints_are_only_offered_when_they_would_create() {
    // The open fence makes every new heading unreadable, quoted or not.
    let unclosed = "## Tasks\n### Blocked\n```sh\n";
    let error = refused(unclosed, "Bl", false);
    assert_eq!(error.code(), Some("section_reserved"));
    assert!(!error.message.contains("#\""), "{}", error.message);
    // `Future Work` exists, so quoting that title would not create it.
    let error = refused("## Future Work\n", "future--work", false);
    assert_eq!(error.code(), Some("section_near_miss"));
    assert!(!error.message.contains("#\""), "{}", error.message);
}

#[test]
fn one_edit_from_an_eligible_heading_is_a_near_miss() {
    let contents = "# Page\n## Notes\n## Future Work\n";
    for (selector, near, title) in [
        ("Notess", "Notes", "Notess"),
        ("nots", "Notes", "Nots"),
        ("future-wark", "Future Work", "Future Wark"),
        // H1 sections are eligible too.
        ("pagr", "Page", "Pagr"),
    ] {
        let error = refused(contents, selector, false);
        assert_eq!(error.code(), Some("section_near_miss"), "{selector}");
        assert!(
            error.message.contains(&format!("Did you mean `{near}`?")),
            "{}",
            error.message
        );
        assert!(
            error.message.contains(&format!("`#\"{title}\"`")),
            "{}",
            error.message
        );
        assert_eq!(
            created(contents, title, true).updated,
            format!("{contents}\n## {title}\n\n{BULLET}\n")
        );
    }
    // Two edits is a different name.
    assert_eq!(
        created(contents, "Notessy", false)
            .created_section
            .as_deref(),
        Some("Notessy")
    );
    // The first match in document order is the one named.
    let error = refused("## Cats\n## Bats\n", "rats", false);
    assert!(error.message.contains("`Cats`"), "{}", error.message);
}

#[test]
fn headings_that_would_not_read_back_are_refused() {
    for (contents, selector, exact) in [
        // No title at all.
        ("## Notes\n", "--", false),
        ("## Notes\n", "  ", true),
        ("Intro\n", "two\nlines", true),
        ("Intro\n", "two\rlines", true),
        // Swallowed by an open block.
        ("Intro\n```sh\n", "Notes", false),
        ("---\ntype: area\n", "Notes", false),
        // Markdown strips the closing hashes and outer spaces.
        ("Intro\n", "Title ##", true),
        ("Intro\n", " Notes ", true),
        // The formatted title cannot be reached by the typed selector.
        ("Intro\n", "future--work", false),
    ] {
        let error = refused(contents, selector, exact);
        assert_eq!(
            error.code(),
            Some("section_unwritable"),
            "{selector:?}: {}",
            error.message
        );
        assert!(!error.message.contains('\n'), "{}", error.message);
    }
}

#[test]
fn a_bare_marker_never_creates() {
    for contents in ["", "Intro\n", "## Tasks\n- [ ] #task t\n"] {
        for exact in [false, true] {
            let insertion =
                plan_bullet(contents, None, exact).expect("bare marker");
            assert_eq!(insertion.created_section, None);
            assert!(insertion.updated.starts_with(BULLET), "{contents:?}");
        }
    }
}

#[test]
fn created_heading_rows_precede_the_block() {
    assert_eq!(
        serde_json::to_value(output::PreviewRowJson::section_heading("Notes"))
            .expect("serialize"),
        serde_json::json!([
            {"text": "## Notes", "depth": 0, "role": "section"},
            {"text": "", "depth": 0, "role": "section"},
        ])
    );
}
