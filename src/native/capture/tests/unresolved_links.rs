//! The `unresolved_block_link` warning: which typed links it reports, what it
//! suggests, and everything it must stay quiet about.

use super::draft_forward::{plan, plan_request, staged_map, Fixture};
use super::note_stamp_gate::request;
use super::project_rows::project_fixture;
use super::*;

const CODE: &str = "unresolved_block_link";

/// The project fixture with `bob` as an area, so it can take moved tasks,
/// plus a note with one task, `^ship`.
fn vault() -> Fixture {
    let fixture = project_fixture();
    note(
        &fixture,
        "bob.md",
        "---\ntype: \"[[area]]\"\n---\n\n# Bob\n",
    );
    note(
        &fixture,
        "sase_bob.md",
        "## Tasks\n- [ ] #task Ship ^ship\n",
    );
    fixture
}

fn note(fixture: &Fixture, relative: &str, contents: &str) {
    let path = fixture.vault.join(relative);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, contents).expect("note");
}

fn messages(batch: &PlannedCaptureBatch) -> Vec<String> {
    batch
        .warnings
        .iter()
        .filter_map(|warning| match warning {
            CaptureWarning::Structured(warning) if warning.code == CODE => {
                Some(warning.message.clone())
            }
            _ => None,
        })
        .collect()
}

fn planned(fixture: &Fixture, draft: &str) -> PlannedCaptureBatch {
    plan(fixture, draft)
        .unwrap_or_else(|error| panic!("{draft}\nmust plan: {error:?}"))
}

fn warned(fixture: &Fixture, draft: &str) -> Vec<String> {
    messages(&planned(fixture, draft))
}

#[test]
fn each_message_names_what_is_missing() {
    for (draft, message) in [
        (
            "Plan [[bob#^add-card]]\n\nAdd card @sase_bob^add-card",
            "[[bob#^add-card]] finds nothing. Did you mean [[sase_bob#^add-card]]?",
        ),
        (
            "Add card @sase_bob^add-card\n\nPlan [[bob_trip#^add-card]]",
            "[[bob_trip#^add-card]] finds nothing. Did you mean [[sase_bob#^add-card]]?",
        ),
        (
            "Plan [[sase_bob#^nope]]",
            "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.",
        ),
        (
            "Plan [[bob_trip#^prj]]",
            "[[bob_trip#^prj]] finds nothing. There is no bob_trip note.",
        ),
        (
            "Plan [[bob_trip#^prj]]\n\nSpring clean @home^spring-clean@\n- Buy soap",
            "[[bob_trip#^prj]] finds nothing. Did you mean [[home_spring_clean#^prj]]?",
        ),
        (
            "Plan [[home#^soap]]\n\nSpring clean @home^spring-clean@\n- Buy soap ^soap",
            "[[home#^soap]] finds nothing. Did you mean [[home_spring_clean#^soap]]?",
        ),
    ] {
        let fixture = vault();
        let batch = planned(&fixture, draft);
        assert_eq!(messages(&batch), [message], "{draft}");
        let typed = message.split(" finds").next().expect("link");
        assert!(
            staged_map(&batch, &fixture)
                .values()
                .any(|text| text.contains(typed)),
            "{draft}\nthe text stays as typed"
        );
    }
}

#[test]
fn links_that_resolve_stay_quiet() {
    let fixture = vault();
    note(&fixture, "areas/deep.md", "- [ ] #task Deep ^deep\n");
    note(&fixture, "done/old.md", "- [x] #task Old ^old\n");
    note(
        &fixture,
        "blocks.md",
        "# Heading ^head\n\nA paragraph.\n^para\n\n> A quote ^quote\n\n- A bullet ^item\n\n> Another\n> ^inner\n",
    );
    for draft in [
        "Plan [[sase_bob#^ship]]",
        // Same capture: below, above, a new project, and its bullet.
        "Plan [[sase_bob#^card]]\n\nAdd card @sase_bob^card",
        "Add card @sase_bob^card\n\nPlan [[sase_bob#^card]]",
        "Plan [[home_spring_clean#^prj]] and [[home_spring_clean#^soap]]\n\nSpring clean @home^spring-clean@\n- Buy soap ^soap",
        // Any block, a unique name, an archive, and Obsidian's loose case.
        "See [[blocks#^head]] [[blocks#^para]] [[blocks#^quote]] [[blocks#^item]] [[blocks#^inner]]",
        "See [[deep#^deep]] [[areas/deep#^deep]] [[done/old#^old]]",
        "See [[Sase_Bob#^Ship]] [[sase_bob.md#^ship|the ship task]]",
    ] {
        assert_eq!(warned(&fixture, draft), [""; 0], "{draft}");
    }
}

#[test]
fn uncertain_and_foreign_targets_stay_quiet() {
    let fixture = vault();
    note(&fixture, "a/twin.md", "# Twin\n");
    note(&fixture, "b/twin.md", "# Twin\n");
    note(&fixture, "open_fence.md", "```\nhidden ^x\n");
    std::fs::write(fixture.vault.join("latin.md"), b"caf\xe9 ^y\n")
        .expect("invalid UTF-8");
    for link in [
        "[[#^nope]]",
        "[[sase_bob#Tasks]]",
        "[[sase_bob#Tasks#^nope]]",
        "[[diagram.png#^nope]]",
        "[[paper.pdf#^nope]]",
        "[[../sase_bob#^nope]]",
        "[[/sase_bob#^nope]]",
        "[[twin#^nope]]",
        "[[open_fence#^nope]]",
        "[[latin#^nope]]",
    ] {
        let draft = format!("See {link}");
        assert_eq!(warned(&fixture, &draft), [""; 0], "{draft}");
    }
}

#[test]
fn protected_text_is_not_a_link() {
    for draft in [
        "See `[[bob#^nope]]`",
        r"See \[[bob#^nope]]",
        "See %%[[bob#^nope]]%% here",
        "See <!-- [[bob#^nope]] --> here",
        "Fix it @bob\n```sase\nread [[bob#^nope]] first\n```",
        "Fix it @bob %sase:read [[bob#^nope]] first",
        "See $[[bob#^nope]]$ here",
        "See %%one two\n- [[bob#^nope]]\n- three%%",
    ] {
        let fixture = vault();
        assert_eq!(warned(&fixture, draft), [""; 0], "{draft}");
    }
    // Next to protected text, or between two prices, a link is live.
    for draft in [
        "See %%one%% [[bob#^nope]]",
        "See %%one two\n- three%% [[bob#^nope]]",
        "Pay $5 for [[bob#^nope]] or $6 each",
    ] {
        assert_eq!(
            warned(&vault(), draft),
            ["[[bob#^nope]] finds nothing. bob has no ^nope."],
            "{draft}"
        );
    }
}

#[test]
fn a_comment_marker_in_code_hides_nothing() {
    let fixture = vault();
    note(
        &fixture,
        "mac_inbox.md",
        "Type `%%` to comment.\n\n## Tasks\n",
    );
    assert_eq!(warned(&fixture, "See [[bob#^nope]]").len(), 1);
}

#[test]
fn each_target_and_id_is_reported_once_in_draft_order() {
    let fixture = vault();
    assert_eq!(
        warned(
            &fixture,
            "See [[bob_trip#^x]] and [[sase_bob#^nope|this]]\n- [[sase_bob#^nope]] [[sase_bob.md#^nope]]\n\nThen [[Sase_Bob#^NOPE]] [[Bob_Trip#^x]] [[sase_bob#^other]]",
        ),
        [
            "[[bob_trip#^x]] finds nothing. There is no bob_trip note.",
            "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.",
            "[[sase_bob#^other]] finds nothing. sase_bob has no ^other.",
        ]
    );
}

/// Make `alias` open the note at `relative`, as it already does on a disk that
/// ignores case. A hard link stands in for that elsewhere.
fn respell(fixture: &Fixture, relative: &str, alias: &str) {
    let alias = fixture.vault.join(alias);
    if !alias.exists() {
        std::fs::hard_link(fixture.vault.join(relative), alias).expect("alias");
    }
}

#[test]
fn spellings_that_open_one_note_are_one_note() {
    let fixture = vault();
    note(&fixture, "areas/deep.md", "- [ ] #task Deep ^deep\n");
    respell(&fixture, "sase_bob.md", "Sase_Bob.md");
    respell(&fixture, "areas/deep.md", "areas/Deep.md");
    for (draft, expected) in [
        (
            "See [[sase_bob#^nope]] [[Sase_Bob#^NOPE]] [[Sase_Bob#^other]]",
            &[
                "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.",
                "[[Sase_Bob#^other]] finds nothing. Sase_Bob has no ^other.",
            ][..],
        ),
        (
            "See [[areas/Deep#^NOPE]] [[areas/deep#^nope]]",
            &["[[areas/Deep#^NOPE]] finds nothing. areas/Deep has no ^NOPE."],
        ),
        // The draft's own text for the note counts, not the text on disk.
        ("Plan [[Sase_Bob#^card]]\n\nAdd card @sase_bob^card", &[]),
        (
            "Plan [[Sase_Bob#^nope]] [[sase_bob#^nope]]\n\nAdd card @sase_bob^card",
            &["[[Sase_Bob#^nope]] finds nothing. Sase_Bob has no ^nope."],
        ),
    ] {
        assert_eq!(warned(&fixture, draft), expected, "{draft}");
    }
}

#[test]
fn notes_that_differ_only_in_case_stay_apart() {
    let fixture = vault();
    let other = fixture.vault.join("Sase_Bob.md");
    // A disk that ignores case cannot hold both, so there they are one note.
    let one_note = other.exists();
    if !one_note {
        std::fs::write(other, "# Another note\n").expect("note");
    }
    let mut expected =
        vec!["[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope."];
    if !one_note {
        expected
            .push("[[Sase_Bob#^nope]] finds nothing. Sase_Bob has no ^nope.");
    }
    assert_eq!(
        warned(&fixture, "See [[sase_bob#^nope]] [[Sase_Bob#^nope]]"),
        expected
    );
}

#[test]
fn only_links_this_capture_wrote_are_checked() {
    let fixture = vault();
    note(
        &fixture,
        "bob.md",
        "---\ntype: \"[[area]]\"\n---\n\nOld [[sase_bob#^gone]]\n\n## Tasks\n- [ ] #task Stale [[sase_bob#^gone]] ^stale\n  - More [[bob_trip#^gone]]\n",
    );
    // `^stale` gains a child here, and moves to a new project below.
    for draft in [
        "@bob+stale See [[sase_bob#^nope]]",
        "Tidy @bob^tidy@\n- ^stale\n- See [[sase_bob#^nope]]",
    ] {
        assert_eq!(
            warned(&fixture, draft),
            ["[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope."],
            "{draft}"
        );
    }
}

#[test]
fn a_suggestion_needs_exactly_one_new_task() {
    for (draft, message) in [
        (
            "Plan [[bob#^card]]\n\nOne @sase_bob^card\n\nTwo @home^card",
            "[[bob#^card]] finds nothing. bob has no ^card.",
        ),
        // An existing task the draft selects is not one this capture made.
        (
            "Plan [[bob#^ship]]\n\n@sase_bob+ship With a note",
            "[[bob#^ship]] finds nothing. bob has no ^ship.",
        ),
    ] {
        assert_eq!(warned(&vault(), draft), [message], "{draft}");
    }
}

#[test]
fn a_suggestion_must_open_the_new_task_alone() {
    for note_text in ["\n> Existing ^other\n", "\n```\nExisting ^card\n```\n"] {
        let fixture = vault();
        note(
            &fixture,
            "sase_bob.md",
            &format!("## Tasks\n- [ ] #task Ship ^ship\n{note_text}"),
        );
        let batch = planned(
            &fixture,
            "Plan [[bob#^card]]\n\nThen [[bob#^CARD]] [[home#^card]]\n\nAdd @sase_bob^card",
        );
        let expected = ["bob", "home"].map(|typed| {
            format!(
                "[[{typed}#^card]] finds nothing. Did you mean [[sase_bob#^card]]?"
            )
        });
        assert_eq!(messages(&batch), expected, "{note_text}");
        assert_eq!(batch.catalog_walks, 0, "{note_text}");
    }
}

#[test]
fn a_new_task_cannot_take_a_name_any_row_answers_to() {
    for (row, id) in [
        ("- Existing ^CARD\n", "CARD"),
        ("\n> Existing ^card\n", "card"),
        ("\n> Existing ^CARD\n", "CARD"),
    ] {
        let fixture = vault();
        note(
            &fixture,
            "sase_bob.md",
            &format!("## Tasks\n- [ ] #task Ship ^ship\n{row}"),
        );
        let error = plan(&fixture, "Add @sase_bob^card")
            .err()
            .expect("a row already uses the name");
        assert!(
            error
                .message
                .contains(&format!("block ID ^{id} already exists")),
            "{row}: {}",
            error.message
        );
    }
}

#[test]
fn a_moved_task_is_judged_where_it_lands() {
    // The move repairs links already written, not ones typed after it.
    for (draft, expected) in [
        (
            "Call @home^call\n\nSee [[home#^call]]\n\n@home+call > @bob",
            &[][..],
        ),
        (
            "Call @home^call\n\n@home+call > @bob\n\nSee [[home#^call]]",
            &["[[home#^call]] finds nothing. Did you mean [[bob#^call]]?"][..],
        ),
        (
            "Call @home^call\n\n@home+call > @bob\n\nSee [[sase_bob#^call]]",
            &["[[sase_bob#^call]] finds nothing. Did you mean [[bob#^call]]?"]
                [..],
        ),
    ] {
        assert_eq!(warned(&vault(), draft), expected, "{draft}");
    }
}

#[test]
fn an_inbox_move_repairs_the_link() {
    for (link, expected) in [
        ("[[mac_inbox#^call]]", &[][..]),
        // The routed task was there before, so it is no suggestion.
        (
            "[[bob#^call]]",
            &["[[bob#^call]] finds nothing. bob has no ^call."][..],
        ),
    ] {
        let fixture = vault();
        note(&fixture, "inbox.md", "# Inbox\n");
        note(
            &fixture,
            "health.md",
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n",
        );
        note(
            &fixture,
            "mac_inbox.md",
            "---\ntype: \"[[area]]\"\nparent: \"[[inbox]]\"\n---\n## Tasks\n- [ ] #task Call ^call\n",
        );
        let draft = format!("@mac_inbox:call\n\nPrepare {link} @bob");
        let mut request = request(&fixture.vault, &draft);
        request.inbox_routes = vec![InboxRoutePick::Answer {
            selector: "1".to_string(),
            destination: Some("health".to_string()),
        }];
        let batch = plan_request(&fixture, &request).expect("plan move");
        assert_eq!(batch.inbox_route.routed_count, 1, "{draft}");
        assert_eq!(messages(&batch), expected, "{draft}");
    }
}

#[test]
fn a_template_checks_the_links_it_expands_to() {
    assert_eq!(
        warned(
            &vault(),
            "%t See [[{0}#^{1}]]\n\nsase_bob ship\nsase_bob nope\nbob_trip prj",
        ),
        [
            "[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.",
            "[[bob_trip#^prj]] finds nothing. There is no bob_trip note.",
        ]
    );
}

#[test]
fn the_vault_is_walked_once_and_only_for_a_name() {
    for mentions in [false, true] {
        let fixture = vault();
        note(&fixture, "areas/deep.md", "- [ ] #task Deep ^deep\n");
        std::fs::write(
            &fixture.config,
            format!("relations:\n  linked_from_mentions: {mentions}\n"),
        )
        .expect("config");
        for (draft, warnings, walks) in [
            ("Buy milk", 0, 0),
            ("See [[sase_bob#^ship]] [[areas/deep#^deep]]", 0, 0),
            ("See [[sase_bob#^nope]] [[areas/deep#^nope]]", 2, 0),
            ("Plan [[bob#^card]]\n\nAdd @sase_bob^card", 1, 0),
            ("See [[deep#^deep]] [[deep#^nope]] [[deep#^x]]", 2, 1),
            ("See [[gone#^a]] [[gone#^b]] [[lost#^a]]", 3, 1),
        ] {
            let batch = planned(&fixture, draft);
            assert_eq!(messages(&batch).len(), warnings, "{draft}");
            // Mirroring a mention may walk too; the walk is shared.
            let most = if mentions { 1 } else { walks };
            assert!(
                (walks..=most).contains(&batch.catalog_walks),
                "{draft}: {} walks, mentions {mentions}",
                batch.catalog_walks
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn an_incomplete_walk_proves_nothing() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = vault();
    let closed = fixture.vault.join("closed");
    std::fs::create_dir(&closed).expect("closed dir");
    let mode = |bits| {
        std::fs::set_permissions(
            &closed,
            std::fs::Permissions::from_mode(bits),
        )
        .expect("permissions");
    };
    mode(0o000);
    let readable = std::fs::read_dir(&closed).is_ok();
    let found = warned(&fixture, "See [[bob_trip#^prj]] [[closed/a#^b]]");
    mode(0o755);
    // Root reads everything, so there the walk is complete.
    if !readable {
        assert_eq!(found, [""; 0]);
    }
}
