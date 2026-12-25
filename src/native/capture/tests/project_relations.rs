//! `~` and `~~` between a new project's task rows and any other task, and
//! the effects of their labels. A row must do what an ordinary new task
//! does, whichever end of the draft holds the related task.

use super::draft_forward::{plan, staged_map, test_env, Fixture};
use super::note_stamp_gate::request;
use super::project_links::{
    day, day_links, guards, linked, offers, pick, status, summary,
};
use super::project_rows::{
    files, no_litter, project_fixture, task_block, waits_on,
};
use super::*;

use std::collections::{BTreeMap, BTreeSet};

const LABELS: &str = "relations:
  cancel_labels:
    - superseded by
    - {label: replaced by, dependents: move}
  complete_labels:
    - implemented by
  merge_labels:
    - merged into
  successor_labels:
    - then
";

/// The project fixture with one label for every effect.
fn relation_fixture() -> Fixture {
    let fixture = project_fixture();
    std::fs::write(&fixture.config, LABELS).expect("config");
    describe_labels(&fixture.vault, &["needs", "part of", "x", "y"]);
    fixture
}

fn staged(fixture: &Fixture, draft: &str) -> BTreeMap<String, String> {
    staged_map(&planned(fixture, draft), fixture)
}

/// Plan a draft and check what must hold for all of them: every reported
/// endpoint names the line its task ends up on.
fn planned(fixture: &Fixture, draft: &str) -> PlannedCaptureBatch {
    let batch = plan(fixture, draft)
        .unwrap_or_else(|error| panic!("{draft}\nmust plan: {error:?}"));
    let staged = staged_map(&batch, fixture);
    for update in batch
        .items
        .iter()
        .flat_map(|item| &item.result.relation_updates)
    {
        for end in [&update.source, &update.target] {
            if end.block_id.is_empty() {
                continue;
            }
            let line = staged[&end.path].lines().nth(end.line - 1);
            assert!(
                line.is_some_and(
                    |line| line.ends_with(&format!(" ^{}", end.block_id))
                ),
                "{end:?} is not on {line:?}\n{draft}"
            );
        }
    }
    batch
}

/// The one draft item a refusal is checked on, with the vault untouched.
fn refusal(draft: &str) -> CaptureError {
    let fixture = relation_fixture();
    let before = files(&fixture.vault);
    let error = plan(&fixture, draft)
        .err()
        .unwrap_or_else(|| panic!("must refuse\n{draft}"));
    assert_eq!(before, files(&fixture.vault), "{draft}");
    error
}

/// Each update's `(source, target, draft item of the related task)`.
fn related(item: &PlannedCaptureItem) -> Vec<(&str, &str, Option<usize>)> {
    item.result
        .relation_updates
        .iter()
        .map(|update| {
            assert_eq!(update.in_draft, update.draft_item.is_some());
            (
                update.source.block_id.as_str(),
                update.target.block_id.as_str(),
                update.draft_item,
            )
        })
        .collect()
}

fn warning_codes(batch: &PlannedCaptureBatch) -> Vec<&'static str> {
    batch
        .warnings
        .iter()
        .filter_map(|warning| match warning {
            CaptureWarning::Structured(warning) => Some(warning.code),
            _ => None,
        })
        .collect()
}

/// Write each `(source, target)` link on one of its ends. `on_source` says
/// which, and `name` spells the other end.
fn spell(
    tasks: &[(&str, &str, &str); 3],
    links: &[(usize, usize)],
    on_source: impl Fn(usize, usize) -> bool,
    name: impl Fn(usize) -> String,
) -> [String; 3] {
    let mut lines = tasks.map(|(title, id, _)| format!("{title} ^{id}"));
    for &(source, target) in links {
        let (owner, sigil, other) = if on_source(source, target) {
            (source, "~", target)
        } else {
            (target, "~~", source)
        };
        let label = match (source + 2 * target) % 3 {
            0 => "",
            1 => "|\"part of\"",
            _ => "|needs",
        };
        lines[owner].push_str(&format!(" {sigil}{}{label}", name(other)));
    }
    lines
}

/// The notes with each task's own links in one order. A link keeps the
/// place it was written at, and a forward reference is written last.
fn sort_links(notes: BTreeMap<String, String>) -> BTreeMap<String, String> {
    let sort = |line: &str| match line.split_once(":** ") {
        Some((head, links)) if head.contains("🪢 **LINK") => {
            let mut links: Vec<&str> = links.split(" • ").collect();
            links.sort_unstable();
            format!("{head}:** {}", links.join(" • "))
        }
        _ => line.to_string(),
    };
    notes
        .into_iter()
        .map(|(note, text)| {
            (note, text.lines().map(sort).collect::<Vec<_>>().join("\n"))
        })
        .collect()
}

/// Any two links between three new tasks stage the same notes from either
/// end, forward or backward, as typed locators do. A locator can
/// only name an earlier item, so it decides who owns each control link.
#[test]
fn every_spelling_of_links_between_new_tasks_stages_the_same_notes() {
    type Draft = fn([String; 3]) -> String;
    let one_project: Draft =
        |[a, b, c]| format!("Plan trip @home^trip@\n- {a}\n- {b}\n- {c}");
    let across_items: Draft = |[a, b, c]| {
        format!(
            "Plan trip @home^trip@\n- {a}\n\n@bob\n- {b}\n\nMove out @home^move@\n- {c}"
        )
    };
    let pairs = [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)];
    for (homes, draft) in [
        (["home_trip", "home_trip", "home_trip"], one_project),
        (["home_trip", "bob", "home_move"], across_items),
    ] {
        let tasks = [
            ("Alpha", "a", homes[0]),
            ("Beta", "b", homes[1]),
            ("Gamma", "c", homes[2]),
        ];
        let anchor = |task: usize| format!("^{}", tasks[task].1);
        let locator =
            |task: usize| format!("{}:{}", tasks[task].2, tasks[task].1);
        // Any two links can meet at a task; the full graph has every meeting
        // at once, and is enough to show that mirrors can be off.
        let full = 63u8;
        let small = (1..full).filter(|mask| mask.count_ones() <= 2);
        for (mask, mirrors) in small
            .map(|mask| (mask, true))
            .chain([(full, true), (full, false)])
        {
            let links: Vec<(usize, usize)> = pairs
                .iter()
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .map(|(_, pair)| *pair)
                .collect();
            let plan_one = |lines: [String; 3]| {
                let fixture = project_fixture();
                std::fs::write(
                    &fixture.config,
                    format!("relations: {{linked_from_lines: {mirrors}}}"),
                )
                .expect("config");
                describe_labels(&fixture.vault, &["needs", "part of"]);
                let draft = draft(lines);
                let batch = planned(&fixture, &draft);
                assert_eq!(batch.graph_builds, 0, "{draft}");
                (sort_links(staged_map(&batch, &fixture)), draft)
            };
            let (control, typed) =
                plan_one(spell(&tasks, &links, |s, t| s > t, locator));
            assert_eq!(
                control.values().any(|note| note.contains("LINKED FROM")),
                mirrors,
                "{typed}"
            );
            for lines in [
                spell(&tasks, &links, |_, _| true, anchor),
                spell(&tasks, &links, |_, _| false, anchor),
                spell(&tasks, &links, |s, t| s < t, anchor),
            ] {
                let (notes, draft) = plan_one(lines);
                assert_eq!(notes, control, "{draft}\n---\n{typed}");
            }
        }
    }
}

/// The same modifiers on a row and on an ordinary new task change the
/// vault's own tasks in the same way, with no extra vault pass.
#[test]
fn vault_tasks_react_to_a_row_as_to_any_new_task() {
    for modifiers in [
        "~home:milk ~~home:bank",
        "~home:milk|\"part of\" ~~home:milk|needs",
        "~~home:milk|\"superseded by\"",
        "~~home:milk|\"replaced by\" ~home:bank",
        "~~home:milk|\"implemented by\" *home:bank",
        "~~home:hotel|\"merged into\"",
        "&home:milk ~~home:hotel|\"merged into\" ~home:bank|then",
        "~~home:milk|\"superseded by\" ~~home:bank|\"implemented by\" ~~home:hotel|\"merged into\"",
        "~home:milk||\"odd label\"",
    ] {
        let row_fixture = relation_fixture();
        let item_fixture = relation_fixture();
        for fixture in [&row_fixture, &item_fixture] {
            std::fs::write(
                fixture.vault.join("bob.md"),
                "# Bob\n\n- [?] #task Wait [id:: bob__wait] [dependsOn:: home__milk] ^wait\n\t- ⛓️ **DEPENDS ON:** [[home#^milk]]\n",
            )
            .expect("dependent");
        }
        let row = planned(
            &row_fixture,
            &format!("Plan trip @home^trip@\n- Book ^book {modifiers}"),
        );
        let item =
            planned(&item_fixture, &format!("Book @new^book {modifiers}"));
        assert_eq!(row.graph_builds, item.graph_builds, "{modifiers}");
        assert_eq!(warning_codes(&row), warning_codes(&item), "{modifiers}");

        let rename = |text: String| {
            text.replace("new.md", "home_trip.md")
                .replace("new#^book", "home_trip#^book")
                .replace("new__book", "home_trip__book")
        };
        let row_notes = staged_map(&row, &row_fixture);
        let item_notes = staged_map(&item, &item_fixture);
        let item_home = rename(item_notes["home.md"].clone());
        for id in ["milk", "bank", "hotel"] {
            assert_eq!(
                task_block(&row_notes["home.md"], id),
                task_block(&item_home, id),
                "{modifiers}"
            );
        }
        assert_eq!(
            row_notes.get("bob.md"),
            item_notes.get("bob.md").cloned().map(rename).as_ref(),
            "{modifiers}"
        );
        assert_eq!(
            task_block(&row_notes["home_trip.md"], "book"),
            task_block(&rename(item_notes["new.md"].clone()), "book"),
            "{modifiers}"
        );

        // Same reports, too: once each, with only the new task renamed.
        let (row, item) = (&row.items[0].result, &item.items[0].result);
        let effects = |result: &CaptureItemResult| {
            let updates: Vec<_> = result
                .relation_updates
                .iter()
                .map(|update| {
                    (
                        update.direction,
                        update.label.clone(),
                        update.action,
                        update.cancel_effect,
                        update.complete_effect,
                        update.merge_effect,
                        update.offer_effect,
                    )
                })
                .collect();
            let unblocked: Vec<_> = result
                .relation_completes
                .iter()
                .flat_map(|complete| &complete.task_complete.unblocked)
                .map(|row| row.block_id.clone())
                .collect();
            (
                updates,
                result.relation_cancels.len(),
                result.relation_completes.len(),
                result.relation_merge_output.merges.len(),
                unblocked,
                result.relation_label_hides.clone(),
                result.mirror_skipped.clone(),
            )
        };
        assert_eq!(effects(row), effects(item), "{modifiers}");
    }
}

/// `in_draft` marks the related task, never the task that typed the link.
#[test]
fn a_report_names_the_related_new_task_and_its_item() {
    let fixture = relation_fixture();
    let batch = planned(
        &fixture,
        "Plan trip @home^trip@\n- Fly ^fly ~^hotel ~~home:milk\n- Hotel ^hotel ~~- ~home:bank\n- Pay ^pay ~~^call\n\nCall @bob^call ~^fly ~~^pay",
    );
    assert_eq!(
        related(&batch.items[0]),
        [
            ("fly", "hotel", Some(0)),
            ("milk", "fly", None),
            ("fly", "hotel", Some(0)),
            ("hotel", "bank", None),
            ("call", "pay", Some(1)),
        ]
    );
    assert_eq!(
        related(&batch.items[1]),
        [("call", "fly", Some(0)), ("pay", "call", Some(0))]
    );
}

/// The planner knows each new task's own note, so a vault note with the
/// same name cannot stand in for it.
#[test]
fn a_same_named_vault_note_is_not_the_related_task() {
    let fixture = relation_fixture();
    let decoy = "- [ ] #task Decoy ^a\n- [ ] #task Decoy too ^b\n";
    std::fs::create_dir(fixture.vault.join("old")).expect("folder");
    std::fs::write(fixture.vault.join("old/home_trip.md"), decoy)
        .expect("decoy");
    let staged = staged(
        &fixture,
        "Plan trip @home^trip@\n- A ^a ~^b\n- B ^b\n- C ^c ~~^a|\"superseded by\"\n\nCall @bob^call ~^a ~~^b",
    );
    assert!(!staged.contains_key("old/home_trip.md"), "{staged:?}");
    let trip = &staged["home_trip.md"];
    assert_eq!(status(trip, "a"), '-');
    assert!(task_block(trip, "b").len() > 1, "{trip}");
}

/// A relation that lands on a moved task follows it into the project, and
/// a label can close it there.
#[test]
fn relations_follow_a_task_the_project_moves_in() {
    let fixture = relation_fixture();
    let batch = planned(
        &fixture,
        "Plan trip @home:trip@\n- :milk\n- ^bank\n- ^hotel\n- New ^new ~~home:milk|\"superseded by\" ~home:hotel\n- Pay ^pay ~~home:bank|\"merged into\"",
    );
    let staged = staged_map(&batch, &fixture);
    assert!(!staged["home.md"].contains("Buy milk"));
    let trip = &staged["home_trip.md"];
    assert_eq!(
        ["milk", "bank", "hotel"].map(|id| status(trip, id)),
        ['-', '-', ' ']
    );
    assert!(task_block(trip, "new")
        .contains(&"\t- 🪢 **LINKS:** [[#^hotel]]".to_string()));
    // What the project closes itself is neither linked nor offered, and
    // the close says why, so no guard has to.
    let note = summary(&batch, 0);
    assert!(linked(note).is_empty() && guards(note).is_empty());
    assert!(note.moved_tasks.iter().all(|moved| moved.link.is_none()));
    assert_eq!(
        offers(&batch)
            .iter()
            .map(|(n, text, _)| (*n, text.as_str()))
            .collect::<Vec<_>>(),
        [(1, "Book hotel"), (2, "New"), (3, "Pay")]
    );
    let moved = &note.moved_tasks[0];
    assert_eq!(
        (moved.block_id.as_str(), moved.status_symbol),
        ("milk", '-')
    );
}

/// Rows are written in order, so a label frees the rows below it and
/// leaves the rows above it held, as it would between ordinary items.
#[test]
fn a_label_frees_only_the_rows_written_after_it() {
    let new = "New ~~home:milk|\"superseded by\"";
    let wait = "Wait :wait &home:milk";
    for (rows, links, held) in [
        ([wait, new], vec![], vec!["wait"]),
        ([new, wait], vec!["wait"], vec![]),
    ] {
        let fixture = relation_fixture();
        let draft =
            format!("Plan trip @home^trip@\n- {}\n- {}", rows[0], rows[1]);
        let batch = planned(&fixture, &draft);
        let note = summary(&batch, 0);
        assert_eq!(linked(note), links, "{draft}");
        assert_eq!(day_links(&day(&batch, &fixture), "home_trip"), links);
        let trip = staged_map(&batch, &fixture)["home_trip.md"].clone();
        let open = if links.is_empty() { ' ' } else { '*' };
        assert_eq!(status(&trip, "wait"), open, "free either way: {draft}");
        let guards = guards(note);
        assert_eq!(
            guards.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            held,
            "{draft}"
        );
        if let [(_, guard)] = guards[..] {
            assert_eq!(
                guard.detail.as_deref(),
                Some("not linked (waits on [[home.md#^milk]])")
            );
        }

        // Items do the same, with the same reason.
        let fixture = relation_fixture();
        let item = |row: &str| {
            row.replace(":wait", "@bob:wait").replace("New", "New @bob")
        };
        let batch = planned(
            &fixture,
            &format!("{}\n\n{}", item(rows[0]), item(rows[1])),
        );
        assert_eq!(day_links(&day(&batch, &fixture), "bob"), links);
        let reasons: Vec<_> = batch
            .items
            .iter()
            .filter_map(|item| item.result.link_guard.as_ref()?.detail.clone())
            .collect();
        assert_eq!(reasons.len(), held.len(), "{reasons:?}");
    }
}

/// A sibling can close what a row waits on, or the row itself.
#[test]
fn a_row_closed_by_its_project_is_never_linked_or_offered() {
    for (rows, links, held) in [
        (
            "- Old :old\n- New ~~^old|\"superseded by\"\n- Off :off &^old",
            vec!["off"],
            vec![],
        ),
        (
            "- Off :off &^old\n- Old :old\n- New ~~^old|\"implemented by\"",
            vec![],
            vec!["off"],
        ),
        (
            "- New ~~^old|\"merged into\"\n- Old :old\n- Off :off &^old",
            vec!["off"],
            vec![],
        ),
        // An inert label and the other direction close nothing.
        (
            "- Old :old\n- New ~~^old|then ~home:milk|needs\n- Off :off",
            vec!["old", "off"],
            vec![],
        ),
    ] {
        let fixture = relation_fixture();
        let draft = format!("Plan trip @home:trip@\n{rows}");
        let batch = planned(&fixture, &draft);
        let note = summary(&batch, 0);
        assert_eq!(linked(note), links, "{draft}");
        assert_eq!(
            day_links(&day(&batch, &fixture), "home_trip"),
            links,
            "{draft}"
        );
        assert_eq!(
            guards(note).iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            held,
            "{draft}"
        );
        for (_, guard) in guards(note) {
            assert_eq!(
                guard.detail.as_deref(),
                Some("not linked (waits on [[home_trip.md#^old]])"),
                "{draft}"
            );
        }
        assert_eq!(
            offers(&batch)
                .iter()
                .map(|(n, text, _)| (*n, text.as_str()))
                .collect::<Vec<_>>(),
            [(1, "New")],
            "{draft}"
        );
    }
}

/// Completing a task from a row offers what it unblocks, and a pick links
/// that task exactly once.
#[test]
fn a_rows_completion_offers_what_it_unblocks() {
    let draft = "Plan trip @home^trip@\n- Wait ^wait &home:milk\n- Done ~~home:milk|\"implemented by\"";
    let fixture = relation_fixture();
    let unblocked = |batch: &PlannedCaptureBatch| {
        let [complete] = &batch.items[0].result.relation_completes[..] else {
            panic!("one completion");
        };
        complete
            .task_complete
            .unblocked
            .iter()
            .map(|row| {
                let offer = row.offer.as_ref().expect("offer");
                (offer.n, row.block_id.clone(), offer.selected)
            })
            .collect::<Vec<_>>()
    };
    let (batch, _) = pick(&fixture, draft, None).expect("probe");
    assert_eq!(unblocked(&batch), [(1, "wait".to_string(), false)]);
    assert!(day_links(&day(&batch, &fixture), "home_trip").is_empty());
    let (batch, report) =
        pick(&fixture, draft, super::project_links::numbers(&[1]))
            .expect("pick");
    assert_eq!(report.picked_count, 1);
    assert_eq!(unblocked(&batch), [(1, "wait".to_string(), true)]);
    assert_eq!(day_links(&day(&batch, &fixture), "home_trip"), ["wait"]);
    let trip = &staged_map(&batch, &fixture)["home_trip.md"];
    assert_eq!(status(trip, "wait"), '*');
}

/// A `dependents: move` label hands the closed task's dependents over to
/// the row, rows of the same project included.
#[test]
fn a_replaced_tasks_dependents_wait_on_the_row_instead() {
    let fixture = relation_fixture();
    let batch = planned(
        &fixture,
        "Wait @bob:wait &home:milk\n\nPlan trip @home^trip@\n- Pack :pack &home:milk\n- New ^new ~~home:milk|\"replaced by\"",
    );
    let staged = staged_map(&batch, &fixture);
    let new = || BTreeSet::from(["new".to_string()]);
    assert_eq!(waits_on(&staged["bob.md"])["wait"], new());
    assert_eq!(waits_on(&staged["home_trip.md"])["pack"], new());
    let [cancel] = &batch.items[1].result.relation_cancels[..] else {
        panic!("one cancel");
    };
    let moved = &cancel.dependents.as_ref().expect("dependents").moved;
    assert_eq!(moved.len(), 2, "{moved:?}");
    let [(held, guard)] = guards(summary(&batch, 1))[..] else {
        panic!("one held row");
    };
    assert_eq!(held, "pack");
    assert_eq!(
        guard.detail.as_deref(),
        Some(
            "not linked (waits on [[home_trip.md#^new]]) · promoted home_trip.md#^new"
        )
    );
}

/// The writer of a forward reference runs after every item, and must still
/// do what the same label does for a task that is already there.
#[test]
fn a_forward_reference_has_the_same_effects_as_a_backward_one() {
    let title = |text: &str| text.replace("Zed", "New").replace("^z", "^new");
    for (label, closed) in [
        ("\"superseded by\"", '-'),
        ("\"replaced by\"", '-'),
        ("\"implemented by\"", 'x'),
        ("\"merged into\"", '-'),
        ("then", ' '),
    ] {
        for (forward, backward) in [
            (
                format!("New @bob^new ~~^old|{label}\n\nOld @home^old\n- a note\n\nWait @more^wait &^old"),
                format!("Old @home^old\n- a note\n\nWait @more^wait &^old\n\nZed @bob^z ~~^old|{label}"),
            ),
            (
                format!("Plan trip @home^trip@\n- New ^new ~~^old|{label}\n\nOld @new^old\n- a note\n\nWait @more^wait &^old"),
                format!("Old @new^old\n- a note\n\nWait @more^wait &^old\n\nPlan trip @home^trip@\n- Zed ^z ~~^old|{label}"),
            ),
        ] {
            let fixture = relation_fixture();
            let late = planned(&fixture, &forward);
            let early = planned(&fixture, &title(&backward));
            assert_eq!(
                staged_map(&late, &fixture),
                staged_map(&early, &fixture),
                "{forward}"
            );
            let notes = staged_map(&late, &fixture);
            let old = notes
                .values()
                .find(|note| note.contains(" ^old"))
                .expect("old task");
            assert_eq!(status(old, "old"), closed, "{forward}");
            let (late, early) =
                (&late.items[0].result, &early.items[2].result);
            assert_eq!(late.relation_updates.len(), 1);
            for (late, early) in
                late.relation_updates.iter().zip(&early.relation_updates)
            {
                assert_eq!(late.cancel_effect, early.cancel_effect);
                assert_eq!(late.complete_effect, early.complete_effect);
                assert_eq!(late.merge_effect, early.merge_effect);
                assert_eq!(late.offer_effect, early.offer_effect);
                assert_eq!(late.target.block_id, "new");
                assert_eq!(late.draft_item, Some(1));
            }
            assert_eq!(
                late.relation_cancels.len(),
                early.relation_cancels.len()
            );
            assert_eq!(
                late.relation_completes.len(),
                early.relation_completes.len()
            );
            assert_eq!(
                late.relation_merge_output.merges.len(),
                early.relation_merge_output.merges.len()
            );
        }
    }
}

/// A new task cannot be the source of a closing label, and one draft
/// cannot ask for two fates of one task. Nothing is written either way.
#[test]
fn rejected_labels_refuse_the_whole_draft() {
    let trip = |rows: &str| format!("Plan trip @home^trip@\n{rows}");
    for (draft, code) in [
        (
            trip("- A ~home:milk|\"superseded by\""),
            "relation_cancels_new_task",
        ),
        (trip("- A ~^b|\"implemented by\"\n- B ^b"), "relation_completes_new_task"),
        (
            trip("- A ~^b|\"merged into\"\n\nB @bob^b"),
            "relation_merges_new_task",
        ),
        (
            "A @bob ~^b|\"superseded by\"\n\nB @bob^b".to_string(),
            "relation_cancels_new_task",
        ),
        (
            trip("- A *home:milk ~~home:milk|\"superseded by\""),
            "relation_cancel_conflicts_with_item_action",
        ),
        (
            trip("- A *^b ~~^b|\"implemented by\"\n\nB @bob^b"),
            "relation_complete_conflicts_with_item_action",
        ),
        (
            trip("- A ~~home:milk|\"superseded by\"\n- B ~~home:milk|\"implemented by\""),
            "relation_close_effects_conflict",
        ),
        (
            // One row now, the other once every item is staged.
            trip("- A ~~^late|\"merged into\"\n\nLate @bob^late\n\nZed @bob^zed ~~^late|\"superseded by\""),
            "relation_close_effects_conflict",
        ),
        (trip("- A &home:milk ~home:milk"), "dependency_and_plain_link"),
        (trip("- A &^b ~~^b\n- B ^b"), "dependency_and_plain_link"),
        (
            "A @bob &^b ~^b\n\nB @bob^b".to_string(),
            "dependency_and_plain_link",
        ),
    ] {
        let error = refusal(&draft);
        assert_eq!(error.code.as_deref(), Some(code), "{draft}\n{error:?}");
        assert!(
            error.message.starts_with("capture item "),
            "names its item: {}",
            error.message
        );
    }
    for draft in [
        trip("- A ~home:nope"),
        trip("- A ~home:milk|x ~home:milk|y"),
        trip("- A ~^b|x ~^b|y\n\nB @bob^b"),
    ] {
        assert!(refusal(&draft).message.contains("cannot relate"), "{draft}");
    }
}

/// Two tasks have one tie. Whichever end or item typed the dependency, a
/// plain link beside it adds nothing, and one that came first gives way.
#[test]
fn a_dependency_and_a_plain_link_leave_one_tie() {
    for (draft, note, plain_first) in [
        (
            "Plan trip @home^trip@\n- A ^a &^b\n- B ^b ~^a",
            "home_trip.md",
            false,
        ),
        (
            "Plan trip @home^trip@\n- A ^a &^b\n- B ^b ~~^a",
            "home_trip.md",
            false,
        ),
        (
            "Plan trip @home^trip@\n- A ^a ~^b\n- B ^b *^a",
            "home_trip.md",
            true,
        ),
        (
            "Plan trip @home^trip@\n- A ^a ~~^b\n- B ^b &^a",
            "home_trip.md",
            true,
        ),
        ("A @bob^a &^b\n\nB @bob^b ~^a", "bob.md", true),
        ("A @bob^a ~^b\n\nB @bob^b *^a", "bob.md", false),
    ] {
        let fixture = relation_fixture();
        let batch = planned(&fixture, draft);
        assert_eq!(batch.graph_builds, 0, "{draft}");
        let staged = staged_map(&batch, &fixture);
        assert!(!staged[note].contains("LINK"), "{draft}\n{}", staged[note]);
        assert_eq!(
            waits_on(&staged[note]).values().flatten().count(),
            1,
            "{draft}"
        );
        let results = || batch.items.iter().map(|item| &item.result);
        let absorbed: usize = results()
            .map(|result| {
                result
                    .transfer_move_output
                    .absorbed_plain_link_output
                    .absorbed_plain_links
                    .len()
            })
            .sum();
        let subsumed = results()
            .flat_map(|result| &result.relation_updates)
            .filter(|update| update.subsumed_by == Some("dependency"))
            .count();
        let warned = warning_codes(&batch)
            .into_iter()
            .filter(|code| *code == "plain_link_subsumed_by_dependency")
            .count();
        let expected = if plain_first { (1, 0, 0) } else { (0, 1, 1) };
        assert_eq!((absorbed, subsumed, warned), expected, "{draft}");
        // A label says something the dependency does not, so it stays.
        if let Some(at) = draft.find(" ~^") {
            let mut labelled = draft.to_string();
            labelled.insert_str(at + " ~^a".len(), "|\"part of\"");
            let staged = self::staged(&fixture, &labelled);
            assert!(staged[note].contains("part of"), "{labelled}");
        }
    }
}

/// `||` hides its label once per item, wherever the related task is, and
/// only after the notes are written.
#[test]
fn one_off_labels_hide_after_the_commit() {
    let hidden = |fixture: &Fixture| {
        files(&fixture.vault)
            .into_iter()
            .filter(|(path, _)| {
                path.starts_with(fixture.vault.join(".bob/relations"))
            })
            .map(|(_, bytes)| String::from_utf8(bytes).expect("journal"))
            .flat_map(|text| {
                text.lines()
                    .filter(|line| line.contains("relation_label.hide"))
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect::<String>()
    };
    for (draft, labels) in [
        (
            "Plan trip @home^trip@\n- A ~home:milk||\"odd one\"\n- B ~^call||\"odd two\" ~-||\"odd one\"\n\nCall @bob^call",
            vec![vec!["odd one", "odd two"], vec![]],
        ),
        (
            "A @bob ~^call||\"odd one\"\n\nCall @bob^call",
            vec![vec!["odd one"], vec![]],
        ),
        ("@home+bank ~home:milk||\"odd one\"", vec![vec!["odd one"]]),
    ] {
        for failing in [true, false] {
            let fixture = relation_fixture();
            let _env = test_env(&fixture);
            let _scope =
                super::super::request_context::RequestScope::enter();
            let mut request = request(&fixture.vault, draft);
            request.dry_run = false;
            let (batch, pull_in) =
                plan_with_pull_in(&mut request, None).expect("plan");
            assert_eq!(
                batch
                    .items
                    .iter()
                    .map(|item| {
                        item.result
                            .relation_label_hides
                            .iter()
                            .map(|hide| hide.label.as_str())
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>(),
                labels,
                "{draft}"
            );
            assert_eq!(hidden(&fixture), "", "a plan hides nothing");
            let before = files(&fixture.vault);
            RENAME_FAIL_TARGET.with(|target| {
                *target.borrow_mut() =
                    failing.then(|| fixture.vault.join("home.md"));
            });
            let result = capture_finish(request, batch, pull_in);
            RENAME_FAIL_TARGET.with(|target| *target.borrow_mut() = None);
            // The second draft never writes `home.md`.
            if failing && !draft.contains("@bob ~") {
                assert!(result.is_err());
                assert_eq!(before, files(&fixture.vault), "{draft}");
                continue;
            }
            result.expect("commit");
            let journal = hidden(&fixture);
            for label in labels.iter().flatten() {
                assert_eq!(
                    journal.matches(&format!("\"key\":\"{label}\"")).count(),
                    1,
                    "{draft}\n{journal}"
                );
            }
        }
    }
}

/// Rows that close linked tasks one after another keep the day's Pomodoro
/// report and the task blocks in step with every later write.
#[test]
fn several_effects_in_one_project_report_their_final_lines() {
    let fixture = relation_fixture();
    std::fs::write(
        fixture.vault.join("bob.md"),
        "# Bob\n\n- [ ] #task Old plan [created::2026-12-01] ^old\n",
    )
    .expect("bob");
    std::fs::write(
        &fixture.day,
        "## Pomodoros\n- [ ] (1000-1030) Work\n  - [[home#^milk]]\n  - [[home#^hotel]]\n- [ ] Errands\n  - [[home#^bank]]\n- [ ] Later\n  - [[bob#^old]]\n",
    )
    .expect("day");
    let rows = "- A ^a ~~home:milk|\"implemented by\"\n- B ^b ~~home:bank|\"implemented by\"\n- C ^c ~~bob:old|\"implemented by\"\n- D ^d ~~home:hotel|\"superseded by\"";
    let batch = planned(
        &fixture,
        &format!("Plan trip @home^trip@\n{rows} ~^z\n\nZed @bob^z ~~^d"),
    );
    let staged = staged_map(&batch, &fixture);
    let day = &staged["day.md"];
    assert!(day.contains("~~[[home#^milk]]~~"), "{day}");
    assert!(!day.contains("Errands") && !day.contains("Later"), "{day}");
    let result = &batch.items[0].result;
    assert_eq!(result.relation_completes.len(), 3);
    assert_eq!(result.relation_cancels.len(), 1);
    assert_eq!(result.day_file.as_deref(), fixture.day.to_str());
    // Ordinary tasks with the same effects report the same day.
    let items = planned(&fixture, &format!("@bob\n{rows}"));
    assert_eq!(&staged_map(&items, &fixture)["day.md"], day);
    let but_line = |batch: &PlannedCaptureBatch| {
        let mut blocks = batch.pomodoro_blocks.clone();
        for block in blocks.iter_mut().filter(|block| block.removed) {
            block.line = 0;
        }
        blocks
    };
    assert_eq!(but_line(&batch), but_line(&items));
    // A removed entry has its line before its whole item.
    let removed: Vec<_> = batch
        .pomodoro_blocks
        .iter()
        .filter(|block| block.removed)
        .map(|block| block.line)
        .collect();
    assert_eq!(removed, [5, 7]);
    for id in ["milk", "bank", "hotel", "old", "d"] {
        let block = batch
            .task_blocks
            .iter()
            .find(|block| block.block_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("no block for ^{id}"));
        let line = staged[&block.relative_target]
            .lines()
            .nth(block.line - 1)
            .expect("task line");
        assert!(line.ends_with(&format!(" ^{id}")), "{line}");
    }
}

/// A Pomodoro emptied by a label is reported where it was before the
/// capture, also when the same task changed the day first.
#[test]
fn an_emptied_pomodoro_is_reported_where_it_was() {
    let fixture = relation_fixture();
    std::fs::write(
        &fixture.day,
        "## Pomodoros\n- [ ] (1000-1030) Work\n  - [[home#^milk]]\n- [ ] Errands\n  - [[home#^bank]]\n",
    )
    .expect("day");
    for draft in [
        "New @bob:new ~~home:bank|\"implemented by\"",
        "Plan trip @home^trip@\n- New ^new ~~home:milk|\"implemented by\" ~~home:bank|\"implemented by\"",
        "Plan trip @home:trip@\n- Old ~~home:milk|\"implemented by\"\n- New :new ~~home:bank|\"implemented by\"",
    ] {
        let batch = planned(&fixture, draft);
        let removed: Vec<_> = batch
            .pomodoro_blocks
            .iter()
            .filter(|block| block.removed)
            .map(|block| block.line)
            .collect();
        assert_eq!(removed, [4], "{draft}");
    }
}

/// Each line a merge copies keeps naming the task it came from, however
/// many rows or later items write above it afterwards.
#[test]
fn merged_lines_keep_their_origin_through_later_writes() {
    for draft in [
        "Plan trip @home^trip@\n- A ^a ~^c\n- B ^b ~~home:hotel|\"merged into\"\n- C ^c ~~home:milk|\"merged into\"\n- D ^d ~^a|then ~^b",
        "Plan trip @home^trip@\n- A ^a ~^z\n- B ^b ~~^hot|\"merged into\"\n- C ^c ~~^cold|\"merged into\"\n- D ^d ~~^z ~^z ~~^a ~^a\n\n@bob\n- Hot ^hot\n  - one\n- Cold ^cold\n  - two\n- Zed ^z ~^b ~~^c",
    ] {
        let fixture = relation_fixture();
        let batch = planned(&fixture, draft);
        let staged = staged_map(&batch, &fixture);
        let merges = &batch.items[0].result.relation_merge_output.merges;
        assert_eq!(merges.len(), 2, "{draft}");
        for (id, merge) in ["b", "c"].iter().zip(merges) {
            let source = &merge.source;
            let block = batch
                .task_blocks
                .iter()
                .find(|block| block.block_id.as_deref() == Some(*id))
                .unwrap_or_else(|| panic!("no block for ^{id}"));
            let copied: Vec<(&str, &str)> = block
                .lines
                .iter()
                .filter_map(|line| {
                    Some((line.text.trim(), line.origin.as_deref()?))
                })
                .collect();
            let copy = task_block(&staged["home_trip.md"], id)
                .into_iter()
                .filter(|line| !line.contains("🪢") && !line.contains(" ^"))
                .map(|line| line.trim().to_string())
                .collect::<Vec<_>>();
            assert_eq!(
                copied.iter().map(|(text, _)| *text).collect::<Vec<_>>(),
                copy,
                "{draft}"
            );
            let origin = &source.block_id;
            assert!(
                copied.iter().all(|(_, from)| from
                    .ends_with(&format!("#^{origin}"))),
                "{copied:?}"
            );
        }
    }
}

/// Dependencies, relations, every effect, moves, a link, and references in
/// both directions across three notes and the day.
const MIXED_DRAFT: &str = "Plan trip @home:trip@
- Book :book ~~home:hotel|\"merged into\" &^call
- Pack :pack ~- ~~^call|\"part of\"
- Pay ~~home:milk|\"superseded by\" *^zed
- ^bank
- Last ^last &^pack ~^old||\"odd label\" ~~^old|\"implemented by\"

Call @bob^call ~^pack|needs

@bob
- Old :old
- Zed ^zed ~~^last";

#[test]
fn a_mixed_draft_commits_what_it_previewed_or_nothing() {
    let fixture = relation_fixture();
    let preview = staged(&fixture, MIXED_DRAFT);
    assert_eq!(
        preview.keys().collect::<Vec<_>>(),
        ["bob.md", "day.md", "home.md", "home_trip.md"]
    );
    let trip = &preview["home_trip.md"];
    assert_eq!(status(trip, "book"), '?', "{trip}");
    assert_eq!(status(trip, "pack"), '*');
    assert_eq!(status(&preview["bob.md"], "old"), 'x');
    assert_eq!(status(&preview["bob.md"], "zed"), '?');
    assert_eq!(
        ["milk", "hotel"].map(|id| status(&preview["home.md"], id)),
        ['-', '-']
    );
    let before = files(&fixture.vault);
    for failing in preview.keys().map(Some).chain([None]) {
        let _env = test_env(&fixture);
        let _scope = super::super::request_context::RequestScope::enter();
        let mut request = request(&fixture.vault, MIXED_DRAFT);
        request.dry_run = false;
        let (batch, pull_in) =
            plan_with_pull_in(&mut request, None).expect("plan");
        RENAME_FAIL_TARGET.with(|target| {
            *target.borrow_mut() = failing.map(|note| fixture.vault.join(note));
        });
        let result = capture_finish(request, batch, pull_in);
        RENAME_FAIL_TARGET.with(|target| *target.borrow_mut() = None);
        if let Some(note) = failing {
            assert!(result.is_err(), "{note} must fail to write");
            assert_eq!(before, files(&fixture.vault), "{note}");
        } else {
            result.expect("commit");
            for (note, text) in &preview {
                let path = fixture.vault.join(note);
                assert_eq!(
                    &std::fs::read_to_string(path).expect("written note"),
                    text,
                    "{note}"
                );
            }
        }
        no_litter(&fixture.vault);
    }
}

/// Two tasks that share a title and have no block ID, blocked by `^milk`,
/// below a task that later writes give a child line.
const TWINS: &str = concat!(
    "# Bob\n\n## Tasks\n\n",
    "- [ ] #task Existing [created::2026-12-01] [id:: bob__x] ^x\n",
    "- [?] #task Chase [dependsOn:: home__milk]\n",
    "\t- ⛓️ **DEPENDS ON:** [[home#^milk]]\n",
    "- [?] #task Chase [dependsOn:: home__milk]\n",
    "\t- ⛓️ **DEPENDS ON:** [[home#^milk]]\n",
);

/// A task without a block ID is known only by its line. A later row or
/// forward reference that writes above it must not lose it.
#[test]
fn an_offer_without_an_id_follows_its_task_past_later_writes() {
    let fixture = relation_fixture();
    std::fs::write(fixture.vault.join("bob.md"), TWINS).expect("bob");
    let home = fixture.vault.join("home.md");
    let text = std::fs::read_to_string(&home).expect("home");
    std::fs::write(&home, text.replace("^milk", "[id:: home__milk] ^milk"))
        .expect("home");
    for draft in [
        "Plan trip @home^trip@\n- A ^a ~~home:milk|\"implemented by\"\n- B ^b ~bob:x",
        "Plan trip @home^trip@\n- A ^a ~~home:milk|\"implemented by\"\n- B ^b *bob:x",
        "A @other^a ~~home:milk|\"implemented by\" ~^z\n\nZ @other^z ~bob:x",
        "Plan trip @home^trip@\n- A ^a ~~home:milk|\"implemented by\" ~^z\n\nZ @other^z ~~^a|needs ~bob:x",
    ] {
        for chosen in [1, 2] {
            let picks = super::project_links::numbers(&[chosen]);
            let (batch, _) = pick(&fixture, draft, picks)
                .unwrap_or_else(|error| panic!("{draft}\n{error:?}"));
            let bob = &staged_map(&batch, &fixture)["bob.md"];
            let chases: Vec<_> = bob
                .lines()
                .filter(|line| line.contains("#task Chase"))
                .collect();
            assert_eq!(chases.len(), 2, "{bob}");
            for (index, line) in chases.iter().enumerate() {
                let picked = index + 1 == chosen;
                assert_eq!(line.contains(" ^"), picked, "{draft}\n{bob}");
                assert_eq!(line.starts_with("- [*]"), picked, "{bob}");
            }
            let blocks: Vec<_> = batch
                .task_blocks
                .iter()
                .filter(|block| block.relative_target == "bob.md")
                .map(|block| {
                    bob.lines().nth(block.line - 1).expect("block line")
                })
                .collect();
            for line in chases {
                assert!(blocks.contains(&line), "{draft}\n{blocks:#?}");
            }
        }
    }
}
