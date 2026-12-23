//! The drawer menu: `task`, `recent`, and `new` rows, bob-authored copy,
//! refusals from the commit's own resolver, and the `#`-covering
//! replacement.

use super::{
    super::{
        drawers::target_drawer_candidates,
        model::{
            Candidates, CaptureCompleteResult, DrawerCandidate, Replacement,
        },
    },
    result, write_file, write_settings, TempDir,
};
use crate::native::{
    capture_language::CompletionContext, env::TestEnvGuard, test_dir::TestDir,
};

const TASK_NOTE: &str = concat!(
    "---\ntype: [[area]]\n---\n",
    "- [ ] #task Parent task ^bar\n",
    "\t- **Requirements**\n",
    "\t\t- 2 GB RAM\n",
    "\t\t- fast disk\n",
    "\t- **Future Workflow**\n",
    "\t- **Notes**\n",
    "\t\t- one\n",
    "\t- **Future Work**\n",
    "- [ ] #task Plain task ^plain\n",
);

/// A vault with the target note plus catalog notes: Motivation in three
/// notes, Acceptance in two, and Performance in one.
fn vault(prefix: &str) -> TempDir {
    let temp = TempDir::new(prefix);
    write_settings(temp.path());
    write_file(&temp.path().join("foo.md"), TASK_NOTE);
    write_file(
        &temp.path().join("other1.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task One ^o1\n",
            "\t- **Motivation**\n",
            "\t- **Acceptance**\n",
            "\t- **Performance**\n",
        ),
    );
    write_file(
        &temp.path().join("other2.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Two ^o2\n",
            "\t- **Motivation**\n",
            "\t- **Acceptance**\n",
        ),
    );
    write_file(
        &temp.path().join("other3.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Three ^o3\n",
            "\t- **Motivation**\n",
        ),
    );
    temp
}

/// Keep the drawer catalog's cache out of the developer's real cache root.
/// The directory returns alive so the cache lasts as long as the override.
fn isolate_cache() -> (TestEnvGuard, TestDir) {
    let cache = TestDir::new("bob-cli-drawer-menu-cache-");
    let guard =
        TestEnvGuard::set(&[("XDG_CACHE_HOME", Some(cache.as_os_str()))]);
    (guard, cache)
}

fn menu(temp: &TempDir, raw: &str) -> CaptureCompleteResult {
    let _cache = isolate_cache();
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::Drawer), "{raw}");
    value
}

fn rows(value: &CaptureCompleteResult) -> &[DrawerCandidate] {
    let Candidates::Drawer(rows) = &value.candidates else {
        panic!("expected drawer candidates");
    };
    rows
}

/// `group:title` for each row, in order.
fn shape(value: &CaptureCompleteResult) -> Vec<String> {
    rows(value)
        .iter()
        .map(|row| format!("{}:{}", row.group, row.title))
        .collect()
}

fn row<'a>(
    value: &'a CaptureCompleteResult,
    group: &str,
    title: &str,
) -> &'a DrawerCandidate {
    rows(value)
        .iter()
        .find(|row| row.group == group && row.title == title)
        .unwrap_or_else(|| panic!("no {group} row {title}: {:?}", shape(value)))
}

#[test]
fn empty_query_lists_task_then_recent_rows_and_opens_unselected() {
    let temp = vault("bob-cli-drawer-menu-empty");
    let raw = "note @foo+bar#";
    let value = menu(&temp, raw);

    assert_eq!(value.initial_selection, Some("none"));
    assert_eq!(value.query.as_deref(), Some(""));
    assert_eq!(value.replacement, Replacement { start: 13, end: 14 });
    assert_eq!(
        shape(&value),
        [
            "task:Requirements",
            "task:Future Workflow",
            "task:Notes",
            "task:Future Work",
            // Used in at least two notes; PERFORMANCE (one note) stays off.
            "recent:Motivation",
            "recent:Acceptance",
        ]
    );
    let target = value.target.as_ref().expect("target");
    assert_eq!(target.route, "foo.md");
    assert_eq!(target.block_id.as_deref(), Some("bar"));
    assert_eq!(target.text, "Parent task");
    assert!(value.warnings.is_empty());
}

#[test]
fn typed_query_drops_the_unselected_open_and_filters_every_group() {
    let temp = vault("bob-cli-drawer-menu-typed");
    let value = menu(&temp, "note @foo+bar#future");

    assert_eq!(value.initial_selection, None);
    assert_eq!(value.query.as_deref(), Some("future"));
    assert_eq!(
        shape(&value)[..3],
        ["task:Future Workflow", "task:Future Work", "new:Future"]
    );

    // A typed query searches the whole catalog, even single-note keys.
    let perf = menu(&temp, "note @foo+bar#perf");
    assert_eq!(shape(&perf), ["recent:Performance", "new:Perf"]);
}

#[test]
fn rows_rank_prefix_before_substring_in_document_order() {
    let temp = vault("bob-cli-drawer-menu-rank");
    let value = menu(&temp, "note @foo+bar#work");
    let task_titles: Vec<&str> = rows(&value)
        .iter()
        .filter(|row| row.group == "task")
        .map(|row| row.title.as_str())
        .collect();
    assert_eq!(task_titles, ["Future Workflow", "Future Work"]);

    // A quoted partial matches the hyphenated slug of a multi-word title.
    let quoted = menu(&temp, "note @foo+bar#\"FUTURE W");
    assert_eq!(quoted.query.as_deref(), Some("FUTURE W"));
    assert_eq!(
        shape(&quoted)[..2],
        ["task:Future Workflow", "task:Future Work"]
    );
}

#[test]
fn task_rows_carry_counts_singular_plural_detail_and_consequences() {
    let temp = vault("bob-cli-drawer-menu-task-copy");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **Requirements**\n",
            "\t\t- 2 GB RAM\n",
            "\t\t- fast disk\n",
            "\t- **Notes**\n",
            "\t\t- only one\n",
            "\t\t\t- nested detail\n",
            "\t- **Empty**\n",
            "\t- **Long**\n",
            "\t\t- a very long entry text that keeps on going past the cap\n",
            "\t\t- 🗓️ **SCHEDULE LOG**\n",
        ),
    );
    let value = menu(&temp, "note @foo+bar#");

    let requirements = row(&value, "task", "Requirements");
    assert_eq!(requirements.entry_count, 2);
    assert_eq!(requirements.detail, "2 notes");
    assert_eq!(
        requirements.consequence.as_deref(),
        Some("Adds after \"fast disk\" in Requirements")
    );
    assert!(!requirements.creates);

    let notes = row(&value, "task", "Notes");
    assert_eq!(notes.detail, "1 note");
    // Nested detail is not an entry: the capture lands after "only one".
    assert_eq!(
        notes.consequence.as_deref(),
        Some("Adds after \"only one\" in Notes")
    );

    let empty = row(&value, "task", "Empty");
    assert_eq!(empty.detail, "empty");
    assert_eq!(empty.consequence.as_deref(), Some("Adds to Empty"));

    let long = row(&value, "task", "Long");
    let consequence = long.consequence.as_deref().expect("consequence");
    assert!(consequence.contains('…'), "{consequence}");
    assert!(consequence.ends_with("\" in Long"), "{consequence}");
}

#[test]
fn recent_rows_are_catalog_keys_the_task_lacks() {
    let temp = vault("bob-cli-drawer-menu-recent");
    let value = menu(&temp, "note @foo+bar#");

    let motivation = row(&value, "recent", "Motivation");
    assert!(motivation.creates);
    assert_eq!(motivation.note_count, Some(3));
    assert!(motivation.last_seen.is_some_and(|seen| seen > 0));
    assert_eq!(motivation.detail, "used in 3 notes · today");
    assert_eq!(motivation.replacement, "#motivation");
    assert_eq!(
        motivation.consequence.as_deref(),
        Some("Creates Motivation under ^bar")
    );
    assert_eq!(motivation.refused, None);
    assert_eq!(motivation.line, 0);

    let acceptance = row(&value, "recent", "Acceptance");
    assert_eq!(acceptance.detail, "used in 2 notes · today");

    // Keys already on the task never repeat as recent rows.
    assert!(
        !rows(&value)
            .iter()
            .any(|row| row.group == "recent" && row.title == "Requirements"),
        "{:?}",
        shape(&value)
    );

    let single = menu(&temp, "note @foo+bar#perfo");
    assert_eq!(
        row(&single, "recent", "Performance").detail,
        "used in 1 note · today"
    );
}

#[test]
fn empty_query_recent_is_capped_at_eight_keys() {
    let temp = vault("bob-cli-drawer-menu-cap");
    for index in 0..12 {
        let body = format!(
            "- [ ] #task N ^n\n\t- **Topic {}**\n",
            char::from(b'A' + u8::try_from(index).expect("small"))
        );
        write_file(&temp.path().join(format!("a{index}.md")), &body);
        write_file(&temp.path().join(format!("b{index}.md")), &body);
    }
    let value = menu(&temp, "note @foo+bar#");
    let recent = rows(&value)
        .iter()
        .filter(|row| row.group == "recent")
        .count();
    assert_eq!(recent, 8);
}

#[test]
fn new_row_needs_a_typed_name_no_other_row_claims() {
    let temp = vault("bob-cli-drawer-menu-new");

    let empty = menu(&temp, "note @foo+bar#");
    assert!(!shape(&empty).iter().any(|row| row.starts_with("new:")));

    let typed = menu(&temp, "note @foo+bar#budget");
    assert_eq!(shape(&typed), ["new:Budget"]);
    let new = row(&typed, "new", "Budget");
    assert!(new.creates);
    assert_eq!(new.replacement, "#budget");
    assert_eq!(
        new.consequence.as_deref(),
        Some("Creates Budget under ^bar")
    );
    assert_eq!(new.detail, "");
    assert_eq!(new.refused, None);

    // An exact key on the task or in Recent claims the name.
    for raw in [
        "note @foo+bar#requirements",
        "note @foo+bar#future-work",
        "note @foo+bar#motivation",
        "note @foo+bar#\"MOTIVATION\"",
    ] {
        let value = menu(&temp, raw);
        assert!(
            !shape(&value).iter().any(|row| row.starts_with("new:")),
            "{raw}: {:?}",
            shape(&value)
        );
    }

    // A name that cannot be a drawer title offers nothing to create.
    let invalid = menu(&temp, "note @foo+bar#\"?!\"");
    assert!(shape(&invalid).is_empty(), "{:?}", shape(&invalid));
}

#[test]
fn new_row_hints_at_a_near_catalog_key() {
    let temp = vault("bob-cli-drawer-menu-near-catalog");
    let value = menu(&temp, "note @foo+bar#motivaton");
    let new = row(&value, "new", "Motivaton");
    assert_eq!(new.refused, None);
    assert_eq!(new.detail, "did you mean Motivation?");
}

#[test]
fn refused_rows_carry_the_commit_resolvers_reason() {
    let temp = vault("bob-cli-drawer-menu-refused");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **Requirements**\n",
            "\t- **Notes**\n",
            "\t- **Notes**\n",
        ),
    );

    // Reserved: the reason names the key the writer would use.
    let reserved = menu(&temp, "note @foo+bar#tasks");
    let tasks = row(&reserved, "new", "Tasks");
    assert_eq!(
        tasks.refused.as_deref(),
        Some("`TASKS` is managed by Bob; name the drawer something else")
    );
    assert_eq!(tasks.consequence, None);
    let links = menu(&temp, "note @foo+bar#\"links\"");
    assert_eq!(
        row(&links, "new", "links").refused.as_deref(),
        Some("`LINKS` is managed by Bob; name the drawer something else")
    );

    // Near-duplicate: a strict prefix of an existing key, with the
    // quoted override spelled out.
    let near = menu(&temp, "note @foo+bar#req");
    let req = row(&near, "new", "Req");
    assert_eq!(
        req.refused.as_deref(),
        Some("did you mean `#requirements`? write `#\"Req\"` to create Req")
    );

    // Ambiguous: duplicate drawers are both listed, both refused.
    let ambiguous = menu(&temp, "note @foo+bar#notes");
    let duplicates: Vec<&DrawerCandidate> = rows(&ambiguous)
        .iter()
        .filter(|row| row.group == "task")
        .collect();
    assert_eq!(duplicates.len(), 2);
    for duplicate in duplicates {
        assert_eq!(duplicate.replacement, "#\"Notes\"");
        assert_eq!(
            duplicate.refused.as_deref(),
            Some("drawer `Notes` matches more than one drawer (lines 6, 7); rename one")
        );
        assert_eq!(duplicate.consequence, None);
    }
}

#[test]
fn replacement_is_a_slug_only_when_it_resolves_back_to_the_same_drawer() {
    let temp = vault("bob-cli-drawer-menu-quoting");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **Future Work**\n",
            "\t- **Future-Work**\n",
            "\t- **Q&A**\n",
            "\t- **2 GB**\n",
            "\t- **Plain**\n",
        ),
    );
    let value = menu(&temp, "note @foo+bar#");

    // Both hyphen interpretations collide on the slug: quote each.
    assert_eq!(
        row(&value, "task", "Future Work").replacement,
        "#\"Future Work\""
    );
    assert_eq!(
        row(&value, "task", "Future-Work").replacement,
        "#\"Future-Work\""
    );
    // A title no slug can spell is quoted.
    assert_eq!(row(&value, "task", "Q&A").replacement, "#\"Q&A\"");
    assert_eq!(row(&value, "task", "2 GB").replacement, "#\"2 GB\"");
    assert_eq!(row(&value, "task", "Plain").replacement, "#plain");
    // Ambiguity is judged against the whole list, not the filtered rows.
    let filtered = menu(&temp, "note @foo+bar#future-work");
    assert!(
        rows(&filtered)
            .iter()
            .filter(|row| row.group == "task")
            .all(|row| row.replacement.starts_with("#\"")),
        "{:?}",
        rows(&filtered)
            .iter()
            .map(|row| &row.replacement)
            .collect::<Vec<_>>()
    );
}

#[test]
fn replacement_covers_the_hash_and_the_name_and_reports_cursor_after() {
    let temp = vault("bob-cli-drawer-menu-replacement");
    let raw = "note @foo+bar#req";
    let hash = raw.find('#').expect("hash");
    let value = menu(&temp, raw);
    assert_eq!(
        value.replacement,
        Replacement {
            start: hash,
            end: raw.len()
        }
    );
    let requirements = row(&value, "task", "Requirements");
    assert_eq!(requirements.replacement, "#requirements");
    assert_eq!(
        requirements.cursor_after,
        Some(hash + "#requirements".len())
    );

    // A quoted partial replaces the quotes too, and the cursor lands after
    // the quoted replacement.
    let quoted_raw = "note @foo+bar#\"FUTURE W";
    let quoted = menu(&temp, quoted_raw);
    assert_eq!(
        quoted.replacement,
        Replacement {
            start: hash,
            end: quoted_raw.len()
        }
    );
    assert_eq!(
        row(&quoted, "task", "Future Work").cursor_after,
        Some(hash + "#future-work".len())
    );
}

#[test]
fn unresolvable_targets_report_a_diagnostic_and_no_rows() {
    let temp = vault("bob-cli-drawer-menu-diagnostics");
    write_file(
        &temp.path().join("dup.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task One ^same\n",
            "- [ ] #task Two ^same\n",
            "\t- **Requirements**\n",
            "- plain bullet ^notatask\n",
        ),
    );

    let cases = [
        ("note @foo+nope#", "no task with block ID ^nope in foo.md"),
        ("note @nonote+bar#", "note does not exist: nonote.md"),
        (
            "note @dup+same#",
            "block ID ^same appears 2 times in dup.md",
        ),
        ("note @dup+notatask#", "^notatask in dup.md is not a task"),
    ];
    for (raw, warning) in cases {
        for typed in ["", "req"] {
            let draft = format!("{raw}{typed}");
            let value = menu(&temp, &draft);
            assert_eq!(rows(&value).len(), 0, "{draft}");
            assert_eq!(value.warnings, [warning], "{draft}");
        }
    }

    // An empty block ID is a successful empty list, without a warning.
    let empty = menu(&temp, "note @foo+#");
    assert_eq!(rows(&empty).len(), 0);
    assert!(empty.warnings.is_empty());
}

#[test]
fn a_task_without_drawers_lists_recent_and_new_only() {
    let temp = vault("bob-cli-drawer-menu-plain");
    let value = menu(&temp, "note @foo+plain#");
    assert_eq!(shape(&value), ["recent:Motivation", "recent:Acceptance"]);
    assert_eq!(
        row(&value, "recent", "Motivation").consequence.as_deref(),
        Some("Creates Motivation under ^plain")
    );
}

#[test]
fn project_note_prj_target_lists_sections_and_creates_title_case_sections() {
    let temp = vault("bob-cli-drawer-menu-prj");
    write_file(
        &temp.path().join("proj.md"),
        concat!(
            "---\ntype: \"[[project]]\"\n---\n\n",
            "# Project\n\n",
            "- [ ] #task #prj Ship it ^prj\n\n",
            "## Requirements\n\n",
            "- first\n",
            "- second\n\n",
            "## Pomodoros\n\n",
            "- [ ] (0900-0930) Work\n\n",
            "## Future Work\n\n",
            "- existing\n",
        ),
    );
    let value = menu(&temp, "note @proj+prj#");
    assert_eq!(value.initial_selection, Some("none"));
    assert_eq!(
        shape(&value),
        [
            "task:Requirements",
            "task:Future Work",
            "recent:Motivation",
            "recent:Acceptance",
        ]
    );
    let requirements = row(&value, "task", "Requirements");
    assert_eq!(requirements.detail, "2 notes");
    assert_eq!(
        requirements.consequence.as_deref(),
        Some("Adds to ## Requirements")
    );
    assert_eq!(requirements.replacement, "#requirements");
    assert_eq!(
        row(&value, "recent", "Motivation").consequence.as_deref(),
        Some("Creates ## Motivation")
    );

    // A structural heading refuses, and points at the section syntax.
    let structural = menu(&temp, "note @proj+prj#pomodoros");
    assert_eq!(
        row(&structural, "new", "Pomodoros").refused.as_deref(),
        Some("use `@proj#<Heading>` to capture into a project `##` section")
    );
}

#[test]
fn shell_drawer_rows_are_the_targets_own_unrefused_drawers() {
    let temp = vault("bob-cli-drawer-menu-shell");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **Requirements**\n",
            "\t- **Notes**\n",
            "\t- **Notes**\n",
        ),
    );
    let (candidates, warnings) =
        target_drawer_candidates(temp.path(), "foo", Some("bar"))
            .expect("shell rows");
    let Candidates::Drawer(items) = candidates else {
        panic!("expected drawer candidates");
    };
    // Duplicates are refused; no catalog rows join the shell list.
    let titles: Vec<&str> =
        items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Requirements"]);
    assert_eq!(items[0].replacement, "#requirements");
    assert!(warnings.is_empty());
}

// ---------------------------------------------------------------------------
// The drawer menu at a first-level bullet's leading `#`.
// ---------------------------------------------------------------------------

/// A bullet menu with the cursor at the end of the draft.
fn bullet(temp: &TempDir, raw: &str) -> CaptureCompleteResult {
    menu(temp, raw)
}

/// `true` when the draft's cursor offers no completion at all.
fn is_empty_success(temp: &TempDir, raw: &str, cursor: usize) -> bool {
    let _cache = isolate_cache();
    let value = result(temp.path(), raw, cursor);
    value.context.is_none() && value.candidates.is_empty()
}

#[test]
fn bullet_menu_on_an_existing_task_offers_bold_titles_with_the_glued_copy() {
    let temp = vault("bob-cli-bullet-menu-existing");
    let raw = "@foo+bar\n- #";
    let value = bullet(&temp, raw);

    assert_eq!(value.initial_selection, Some("none"));
    assert_eq!(value.query.as_deref(), Some(""));
    assert_eq!(
        value.replacement,
        Replacement {
            start: raw.len() - 1,
            end: raw.len()
        }
    );
    assert_eq!(
        shape(&value),
        [
            "task:Requirements",
            "task:Future Workflow",
            "task:Notes",
            "task:Future Work",
            "recent:Motivation",
            "recent:Acceptance",
        ]
    );
    let target = value.target.as_ref().expect("target");
    assert_eq!(target.route, "foo.md");
    assert_eq!(target.block_id.as_deref(), Some("bar"));
    assert_eq!(target.text, "Parent task");

    let requirements = row(&value, "task", "Requirements");
    assert_eq!(requirements.replacement, "**Requirements**\n  - ");
    assert_eq!(
        requirements.consequence.as_deref(),
        Some("Adds after \"fast disk\" in Requirements")
    );
    assert_eq!(requirements.detail, "2 notes");
    assert_eq!(
        row(&value, "recent", "Motivation").consequence.as_deref(),
        Some("Creates Motivation under ^bar")
    );
    // Every replacement is a whole-bold title: never `#slug` or `#"TITLE"`.
    for item in rows(&value) {
        assert!(!item.replacement.starts_with('#'), "{item:?}");
    }
}

#[test]
fn bullet_replacement_continues_with_a_nested_bullet_only_when_nothing_follows()
{
    let temp = vault("bob-cli-bullet-menu-continuation");
    let hash = "@foo+bar\n- ".len();

    // Token last on its line, nothing after: the continuation opens the
    // drawer's first note and the caret lands past it.
    let end = bullet(&temp, "@foo+bar\n- #req");
    let requirements = row(&end, "task", "Requirements");
    assert_eq!(requirements.replacement, "**Requirements**\n  - ");
    assert_eq!(
        requirements.cursor_after,
        Some(hash + "**Requirements**\n  - ".len())
    );

    // A nested bullet already follows: bold header, caret after the title.
    let nested_raw = "@foo+bar\n- #req\n  - already";
    let _cache = isolate_cache();
    let nested = result(temp.path(), nested_raw, hash + "#req".len());
    let requirements = row(&nested, "task", "Requirements");
    assert_eq!(requirements.replacement, "**Requirements**");
    assert_eq!(
        requirements.cursor_after,
        Some(hash + "**Requirements**".len())
    );

    // A sibling first-level bullet is not a nested bullet.
    let sibling_raw = "@foo+bar\n- #req\n- other";
    let sibling = result(temp.path(), sibling_raw, hash + "#req".len());
    assert_eq!(
        row(&sibling, "task", "Requirements").replacement,
        "**Requirements**\n  - "
    );

    // Text after the token on the line: no continuation.
    let trailing_raw = "@foo+bar\n- #req tail";
    let trailing = result(temp.path(), trailing_raw, hash + "#req".len());
    assert_eq!(
        row(&trailing, "task", "Requirements").replacement,
        "**Requirements**"
    );
}

#[test]
fn bullet_menu_filters_by_the_typed_name_and_decodes_a_quoted_literal() {
    let temp = vault("bob-cli-bullet-menu-typed");
    let value = bullet(&temp, "@foo+bar\n- #future");
    assert_eq!(value.initial_selection, None);
    assert_eq!(value.query.as_deref(), Some("future"));
    assert_eq!(
        shape(&value),
        ["task:Future Workflow", "task:Future Work", "new:Future"]
    );

    // A closed literal queries the whole decoded name and its replacement
    // covers the quotes too.
    let raw = "@foo+bar\n- #\"FUTURE WORK\"";
    let quoted = bullet(&temp, raw);
    assert_eq!(quoted.query.as_deref(), Some("FUTURE WORK"));
    assert_eq!(
        quoted.replacement,
        Replacement {
            start: raw.len() - "#\"Future Work\"".len(),
            end: raw.len()
        }
    );
    assert_eq!(
        row(&quoted, "task", "Future Work").replacement,
        "**Future Work**\n  - "
    );
}

#[test]
fn bullet_new_row_spells_a_typed_slug_as_the_title_the_shortcut_creates() {
    let temp = vault("bob-cli-bullet-menu-new");
    let value = bullet(&temp, "@foo+bar\n- #brand-new");
    let created = row(&value, "new", "Brand New");
    assert_eq!(created.replacement, "**Brand New**\n  - ");
    assert_eq!(
        created.consequence.as_deref(),
        Some("Creates Brand New under ^bar")
    );

    // A quoted literal keeps its hyphen and authored case.
    let literal = bullet(&temp, "@foo+bar\n- #\"brand-new\"");
    assert_eq!(
        row(&literal, "new", "brand-new").replacement,
        "**brand-new**\n  - "
    );
}

#[test]
fn bullet_menu_on_a_new_task_offers_recent_and_new_rows_only() {
    let temp = vault("bob-cli-bullet-menu-new-task");
    let value = bullet(&temp, "Ship it\n- #");
    assert_eq!(shape(&value), ["recent:Motivation", "recent:Acceptance"]);
    let target = value.target.as_ref().expect("target");
    assert_eq!(target.route, "mac_inbox.md");
    assert_eq!(target.block_id, None);
    assert_eq!(target.text, "Ship it");
    assert_eq!(
        row(&value, "recent", "Motivation").consequence.as_deref(),
        Some("Starts Motivation on the new task")
    );

    // The item's route, and a global `@@route`, name the destination.
    let routed = bullet(&temp, "Ship it @foo\n- #mot");
    assert_eq!(routed.target.as_ref().expect("target").route, "foo.md");
    assert_eq!(
        shape(&routed),
        ["recent:Motivation", "new:Mot"],
        "a prefix of a catalog key still gets its own new row"
    );
    let global = bullet(&temp, "@@foo\nShip it\n- #");
    assert_eq!(global.target.as_ref().expect("target").route, "foo.md");

    // A new task owns no drawers, so a repeated name never shows a task
    // row, only the create rows.
    let typed = bullet(&temp, "Ship it\n- #brand-new");
    assert_eq!(shape(&typed), ["new:Brand New"]);
}

#[test]
fn punctuated_drawer_lists_under_task_with_exact_slug_reach() {
    // `punctuation = sentence`, `slug_reach = exact`.
    let temp = TempDir::new("bob-cli-punctuated-drawer-menu");
    write_settings(temp.path());
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **What Is Sase?**\n",
            "\t\t- first\n",
            "\t\t- second\n",
            "\t\t- third\n",
        ),
    );

    // Bullet-start `- #` lists it under the task group with a bold title.
    let value = bullet(&temp, "@foo+bar\n- #");
    let sase = row(&value, "task", "What Is Sase?");
    assert_eq!(sase.replacement, "**What Is Sase?**\n  - ");
    assert_eq!(sase.refused, None);
    assert_eq!(sase.detail, "3 notes");

    // Typing `- #what` keeps it as a prefix match.
    let typed = bullet(&temp, "@foo+bar\n- #what");
    assert_eq!(shape(&typed), ["task:What Is Sase?", "new:What"]);

    // Glued `@route+id#what`: the title's slug is not a valid slug, so the
    // row keeps the quoted fallback (`slug_reach = exact`).
    let glued = menu(&temp, "note @foo+bar#what");
    let sase = row(&glued, "task", "What Is Sase?");
    assert_eq!(sase.replacement, "#\"What Is Sase?\"");
    assert_eq!(sase.refused, None);
}

#[test]
fn bullet_menu_on_a_new_project_note_preserves_section_titles() {
    let temp = vault("bob-cli-bullet-menu-project-note");
    let value = bullet(&temp, "@foo^fresh@ Plan it\n- #");
    assert_eq!(shape(&value), ["recent:Motivation", "recent:Acceptance"]);
    let target = value.target.as_ref().expect("target");
    assert_eq!(target.route, "foo_fresh.md");
    assert_eq!(target.block_id.as_deref(), Some("prj"));
    assert_eq!(target.text, "Plan it");
    let motivation = row(&value, "recent", "Motivation");
    assert_eq!(
        motivation.consequence.as_deref(),
        Some("Creates ## Motivation")
    );
    assert_eq!(motivation.replacement, "**Motivation**\n  - ");

    // The offer form `@route:id@` is also a new project note.
    let offer = bullet(&temp, "@foo:fresh@ Plan it\n- #");
    assert_eq!(offer.target.as_ref().expect("target").route, "foo_fresh.md");
}

#[test]
fn bullet_menu_on_a_prj_task_lists_sections_and_refuses_structural_ones() {
    let temp = vault("bob-cli-bullet-menu-prj");
    write_file(
        &temp.path().join("proj.md"),
        concat!(
            "---\ntype: \"[[project]]\"\n---\n\n",
            "# Project\n\n",
            "- [ ] #task #prj Ship it ^prj\n\n",
            "## Requirements\n\n",
            "- first\n",
            "- second\n\n",
            "## Pomodoros\n\n",
            "- [ ] (0900-0930) Work\n\n",
            "## Future Work\n\n",
            "- existing\n",
        ),
    );
    let value = bullet(&temp, "@proj+prj\n- #");
    assert_eq!(
        shape(&value),
        [
            "task:Requirements",
            "task:Future Work",
            "recent:Motivation",
            "recent:Acceptance",
        ]
    );
    let requirements = row(&value, "task", "Requirements");
    assert_eq!(requirements.replacement, "**Requirements**\n  - ");
    assert_eq!(
        requirements.consequence.as_deref(),
        Some("Adds to ## Requirements")
    );

    let structural = bullet(&temp, "@proj+prj\n- #pomodoros");
    assert!(
        !shape(&structural).iter().any(|row| row == "new:Pomodoros"),
        "a reserved bullet name is omitted rather than a refused bold header: {:?}",
        shape(&structural)
    );
}

#[test]
fn bullet_rows_refuse_with_the_exact_resolvers_reason() {
    let temp = vault("bob-cli-bullet-menu-refused");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **Requirements**\n",
            "\t- **Notes**\n",
            "\t- **Notes**\n",
        ),
    );

    let reserved = bullet(&temp, "@foo+bar\n- #tasks");
    assert!(
        !shape(&reserved).iter().any(|row| row == "new:Tasks"),
        "a reserved bullet name is omitted rather than a refused bold header: {:?}",
        shape(&reserved)
    );

    // Exact resolution has no near-duplicate guard: `REQ` is a plain new
    // drawer for a bullet, just like typing `- REQ` with notes under it.
    let near = bullet(&temp, "@foo+bar\n- #req");
    let req = row(&near, "new", "Req");
    assert_eq!(req.refused, None);
    assert_eq!(req.consequence.as_deref(), Some("Creates Req under ^bar"));

    // Duplicate drawers are both listed and both refused.
    let ambiguous = bullet(&temp, "@foo+bar\n- #notes");
    let duplicates: Vec<&DrawerCandidate> = rows(&ambiguous)
        .iter()
        .filter(|row| row.group == "task")
        .collect();
    assert_eq!(duplicates.len(), 2);
    for duplicate in duplicates {
        assert_eq!(duplicate.replacement, "**Notes**\n  - ");
        assert_eq!(
            duplicate.refused.as_deref(),
            Some("drawer `Notes` matches more than one drawer (lines 6, 7); rename one")
        );
    }
}

#[test]
fn bullet_starts_that_cannot_name_a_drawer_are_empty_successes() {
    let temp = vault("bob-cli-bullet-menu-positions");
    for raw in [
        // The bullets nest under a same-line note.
        "@foo+bar fix it\n- #",
        // A glued drawer already files every bullet.
        "@foo+bar#requirements\n- #",
        // A Pomodoro note, a close, and an adjustment own their bullets.
        "%n\n- #",
        "x\n- #",
        "+5\n- #",
        // An explicit toggle refuses bullets.
        "@foo+bar!\n- #",
        // An escaped hash is prose.
        "Ship it\n- \\#",
    ] {
        assert!(
            is_empty_success(&temp, raw, raw.len()),
            "{raw:?} must not open a menu"
        );
    }

    // The cursor must sit after the `#`.
    let before = "Ship it\n- #fu";
    assert!(is_empty_success(&temp, before, before.len() - 3));
}

#[test]
fn nested_bullet_hash_still_offers_task_types() {
    let temp = vault("bob-cli-bullet-menu-nested-types");
    let _cache = isolate_cache();
    let raw = "Ship it\n- check\n  - #";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::TaskType));

    let parent = "Ship it #";
    let value = result(temp.path(), parent, parent.len());
    assert_eq!(value.context, Some(CompletionContext::TaskType));
}

#[test]
fn shell_completion_never_reaches_a_bullet_start() {
    // A shell command line is one line, so a bullet start (which needs a
    // second physical line) is outside shell completion.
    let temp = vault("bob-cli-bullet-menu-shell");
    let _cache = isolate_cache();
    let raw = "@foo+bar\n- #";
    let shell = crate::native::capture_complete::shell::shell_completion(
        temp.path(),
        raw,
        raw.len(),
    )
    .expect("shell completion");
    assert_eq!(shell, None);
}

#[test]
fn menu_rows_agree_with_the_resolver_for_every_row_kind() {
    let temp = vault("bob-cli-drawer-menu-round-trip");
    write_file(
        &temp.path().join("foo.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Parent task ^bar\n",
            "\t- **API Design**\n",
            "\t\t- existing\n",
            "\t- **Notes**\n",
            "\t\t- one\n",
        ),
    );
    write_file(
        &temp.path().join("bold.md"),
        concat!(
            "---\ntype: [[area]]\n---\n",
            "- [ ] #task Seed ^s\n",
            "\t- **Future Work**\n",
            "\t\t- catalog\n",
            "\t- Future Work\n",
            "\t\t- legacy\n",
        ),
    );

    let glued = menu(&temp, "note @foo+bar#");
    let api = row(&glued, "task", "API Design");
    assert_eq!(api.replacement, "#\"API Design\"");
    assert_eq!(api.refused, None);
    let notes = row(&glued, "task", "Notes");
    assert_eq!(notes.replacement, "#notes");
    assert_eq!(notes.refused, None);
    let recent = menu(&temp, "note @foo+bar#future");
    let recent = row(&recent, "recent", "Future Work");
    assert_eq!(recent.replacement, "#future-work");
    assert_eq!(
        recent.consequence.as_deref(),
        Some("Creates Future Work under ^bar")
    );

    let quoted = menu(&temp, "note @foo+bar#\"C++\"");
    let created = row(&quoted, "new", "C++");
    assert_eq!(created.replacement, "#\"C++\"");
    assert_eq!(created.refused, None);

    let existing = bullet(&temp, "@foo+bar\n- #api-design");
    assert_eq!(
        row(&existing, "task", "API Design").replacement,
        "**API Design**\n  - "
    );
    let fresh = bullet(&temp, "Ship it\n- #git");
    assert_eq!(row(&fresh, "new", "Git").replacement, "**Git**\n  - ");
    assert_eq!(
        row(&fresh, "new", "Git").consequence.as_deref(),
        Some("Starts Git on the new task")
    );
}
