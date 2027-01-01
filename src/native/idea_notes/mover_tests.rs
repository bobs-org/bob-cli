//! Where tasks belong, how an idea note is grouped, and what one run plans.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use proptest::prelude::*;

use super::{
    groups::regroup,
    place::{top_tasks, Doubt, Half, Place, Rules, TopTask},
    plan::{PairState, Plan, Planner, IN_BOTH_NOTES},
};
use crate::native::config::{test_property, PlanConfig};

const TODAY: &str = "2026-10-05";

fn today() -> NaiveDate {
    TODAY.parse().unwrap()
}

fn place(half: Half, line: &str) -> Place {
    let priority = test_property();
    Rules {
        today: today(),
        priority: &priority,
    }
    .place(half, line)
}

#[test]
fn each_rule_places_a_task() {
    use Place::{DueToday, IdeaNote, MainNote, Unsure};
    let both = Unsure(Doubt::TwoPriorities);
    // The line, its place from the main note, and its place from the idea
    // note.
    let table = [
        ("- [?] #task A [priority:: high]", IdeaNote(0), IdeaNote(0)),
        (
            "- [?] #task A [priority:: medium] ^a",
            IdeaNote(1),
            IdeaNote(1),
        ),
        ("- [?] #task A (priority:: low)", IdeaNote(2), IdeaNote(2)),
        (
            "- [?] #task A [priority:: lowest]",
            IdeaNote(3),
            IdeaNote(3),
        ),
        // A date that has passed, and one that has not.
        (
            "- [?] #task A [priority:: low] [scheduled:: 2026-10-01]",
            IdeaNote(2),
            IdeaNote(2),
        ),
        (
            "- [?] #task A [priority:: low] [scheduled:: 2026-11-01]",
            IdeaNote(2),
            IdeaNote(2),
        ),
        // No priority, or one nobody configured.
        ("- [?] #task A", MainNote, MainNote),
        ("- [?] #task A [priority:: urgent]", MainNote, MainNote),
        ("- [?] #task A `[priority:: low]`", MainNote, MainNote),
        // Two priorities, in any lane. One of them in code is one priority.
        (
            "- [?] #task A [priority:: low] [priority:: high]",
            both,
            both,
        ),
        (
            "- [ ] #task A [priority:: low] [priority:: low]",
            both,
            both,
        ),
        (
            "- [?] #task A [priority:: low] `[priority:: high]`",
            IdeaNote(2),
            IdeaNote(2),
        ),
        // Every other lane is live or over.
        ("- [ ] #task A [priority:: low]", MainNote, MainNote),
        ("- [*] #task A [priority:: low]", MainNote, MainNote),
        ("- [/] #task A [priority:: low]", MainNote, MainNote),
        ("- [x] #task A [priority:: low]", MainNote, MainNote),
        ("- [-] #task A [priority:: low]", MainNote, MainNote),
        // Rule 1 comes before the others.
        (
            "- [?] #task #prj A [priority:: low] ^prj",
            MainNote,
            MainNote,
        ),
        (
            "- [?] #task A [priority:: low] [repeat:: every week]",
            MainNote,
            MainNote,
        ),
        ("- [?] #task A #agent [priority:: low]", MainNote, MainNote),
        ("- [?] #task #ref A [priority:: low]", MainNote, MainNote),
        (
            "- [?] #task A `#agent` [priority:: low]",
            IdeaNote(2),
            IdeaNote(2),
        ),
        // Due today, unless it was answered today.
        (
            "- [ ] #task A [priority:: low] [scheduled:: 2026-10-05]",
            MainNote,
            DueToday,
        ),
        (
            "- [ ] #task A [fresh:: 2026-10-05] [scheduled:: 2026-10-05]",
            MainNote,
            MainNote,
        ),
        (
            "- [ ] #task A [fresh:: 2026-10-04] [scheduled:: 2026-10-05]",
            MainNote,
            DueToday,
        ),
        ("- [*] #task A [scheduled:: 2026-10-05]", MainNote, MainNote),
        // The day after its date, it goes home.
        (
            "- [ ] #task A [priority:: low] [scheduled:: 2026-10-04]",
            MainNote,
            MainNote,
        ),
    ];
    for (line, from_main, from_idea) in table {
        assert_eq!(place(Half::Main, line), from_main, "main: {line}");
        assert_eq!(place(Half::Idea, line), from_idea, "idea: {line}");
    }
}

#[test]
fn only_live_tasks_at_the_start_of_a_line_count() {
    let note = "---\na: b\n---\n- [ ] #task One ^one\n\t- [ ] #task Child\n\
                \x20 - a note\n\n- [ ] not one\n- [ ] `#task` not one\n\
                ```\n- [ ] #task code\n```\n%%\n- [ ] #task hidden\n%%\n\
                - [?] #task Two\n";
    let found: Vec<(usize, String)> = top_tasks(note)
        .iter()
        .map(|task| (task.line, task.title()))
        .collect();
    assert_eq!(found, [(3, "One".to_string()), (15, "Two".to_string())]);
}

fn labels() -> Vec<String> {
    test_property()
        .levels()
        .iter()
        .map(|level| level.label().to_string())
        .collect()
}

fn group_of(task: &TopTask) -> Option<usize> {
    match place(Half::Idea, &task.text) {
        Place::DueToday => Some(0),
        Place::IdeaNote(level) => Some(level + 1),
        _ => None,
    }
}

fn grouped(note: &str) -> Option<String> {
    let text = regroup(note, &labels(), &group_of).expect("groups");
    if let Some(text) = &text {
        assert_eq!(
            regroup(text, &labels(), &group_of).expect("groups again"),
            None,
            "grouping twice changes nothing:\n{text}"
        );
    }
    text
}

#[test]
fn groups_follow_the_levels_and_sort_by_date() {
    let note = "# Ideas\n\n## Tasks\n\n\
        - [?] #task Undated [priority:: medium]\n\
        - [?] #task Later [priority:: medium] [scheduled:: 2026-12-01]\n\
        - [?] #task Tie one [priority:: medium] [scheduled:: 2026-11-01]\n\
        \t- kept with it\n\
        - [?] #task Tie two [priority:: medium] [scheduled:: 2026-11-01]\n\
        - [?] #task Low [priority:: lowest]\n\
        - [?] #task Torn [priority:: low] [priority:: high]\n\
        - [ ] #task Due [priority:: low] [scheduled:: 2026-10-05]\n";
    assert_eq!(
        grouped(note).as_deref(),
        Some(
            "# Ideas\n\n## Tasks\n\n\
             - [?] #task Torn [priority:: low] [priority:: high]\n\n\
             ### Due today\n\n\
             - [ ] #task Due [priority:: low] [scheduled:: 2026-10-05]\n\n\
             ### P2\n\n\
             - [?] #task Tie one [priority:: medium] [scheduled:: 2026-11-01]\n\
             \t- kept with it\n\
             - [?] #task Tie two [priority:: medium] [scheduled:: 2026-11-01]\n\
             - [?] #task Later [priority:: medium] [scheduled:: 2026-12-01]\n\
             - [?] #task Undated [priority:: medium]\n\n\
             ### P4\n\n\
             - [?] #task Low [priority:: lowest]\n"
        )
    );
}

#[test]
fn an_empty_group_goes_and_prose_keeps_its_group() {
    let note = "## Tasks\n\n### P1\n\n### P2\n\nWhy these wait.\n\n\
                ### P3\n\n- [?] #task A [priority:: high]\n";
    assert_eq!(
        grouped(note).as_deref(),
        Some(
            "## Tasks\n\n### P1\n\n- [?] #task A [priority:: high]\n\n\
             ### P2\n\nWhy these wait.\n"
        )
    );
}

#[test]
fn a_missing_tasks_section_is_added_at_the_end() {
    let note = "---\ntype: x\n---\n\n# Ideas\n\nProse.\n";
    assert_eq!(grouped(note), None, "nothing to group");
    let note = "---\ntype: x\n---\n\n- [?] #task A [priority:: high]";
    assert_eq!(
        grouped(note).as_deref(),
        Some(
            "---\ntype: x\n---\n\n## Tasks\n\n### P1\n\n\
             - [?] #task A [priority:: high]\n"
        )
    );
}

#[test]
fn authored_headings_and_other_sections_stay() {
    let note = "## Tasks\n\n- [?] #task A [priority:: high]\n\n\
                ### Garden\n\n- [?] #task B [priority:: low]\n\n\
                ## Notes\n\n- [?] #task C [priority:: low]\n";
    let text = grouped(note).expect("grouped");
    assert!(
        text.ends_with("## Notes\n\n- [?] #task C [priority:: low]\n"),
        "{text}"
    );
    assert!(text.contains("### Garden\n"), "{text}");
    for task in ["A", "B", "C"] {
        assert_eq!(text.matches(&format!("#task {task} ")).count(), 1);
    }
}

#[test]
fn line_endings_and_a_tidy_note_stay_as_they_are() {
    let note = "## Tasks\r\n\r\n- [?] #task A [priority:: low]\r\n\
                - [?] #task B [priority:: high]\r\n";
    assert_eq!(
        grouped(note).as_deref(),
        Some(
            "## Tasks\r\n\r\n### P1\r\n\r\n- [?] #task B [priority:: high]\r\n\
             \r\n### P3\r\n\r\n- [?] #task A [priority:: low]\r\n"
        )
    );
    // Blank lines alone are no reason to write.
    let note = "## Tasks\n### P1\n- [?] #task A [priority:: high]";
    assert_eq!(grouped(note), None);
}

const PRJ: &str = "- [ ] #task #prj Sase #hide ^prj\n";

fn main_note(body: &str) -> String {
    format!(
        "---\ntype: \"[[project]]\"\nstatus: wip\n\
         idea_note: \"[[sase_ideas]]\"\n---\n\n## Tasks\n\n{body}"
    )
}

fn idea_note(body: &str) -> String {
    format!(
        "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\n\
         ## Tasks\n\n{body}"
    )
}

type Vault = BTreeMap<PathBuf, String>;

fn vault(main: &str, idea: &str, others: &[(&str, &str)]) -> Vault {
    let pair = [
        ("sase.md", main_note(&format!("{PRJ}{main}"))),
        ("sase_ideas.md", idea_note(idea)),
    ];
    pair.into_iter()
        .chain(others.iter().map(|(path, text)| (*path, text.to_string())))
        .map(|(path, text)| (PathBuf::from(path), text))
        .collect()
}

fn plan_with(
    notes: &Vault,
    only: Option<&Path>,
    too_fresh: &dyn Fn(&Path) -> bool,
) -> Plan {
    Planner {
        place: &place,
        labels: &labels(),
        schedules: &|text: &str| text.to_string(),
        cfg: &PlanConfig::default(),
        only,
        too_fresh,
    }
    .plan(notes)
}

fn plan(notes: &Vault) -> Plan {
    plan_with(notes, None, &|_| false)
}

fn after(notes: &Vault, plan: &Plan) -> Vault {
    let mut notes = notes.clone();
    notes.extend(plan.files.clone());
    notes
}

fn text<'a>(notes: &'a Vault, path: &str) -> &'a str {
    &notes[Path::new(path)]
}

/// Run the plan, and check that a second run has nothing to do.
fn run(notes: &Vault) -> (Plan, Vault) {
    let first = plan(notes);
    let notes = after(notes, &first);
    let second = plan(&notes);
    assert_eq!(second.files, BTreeMap::new());
    assert_eq!(second.moves(), 0);
    (first, notes)
}

fn codes(plan: &Plan) -> Vec<&'static str> {
    plan.pairs[0].left.iter().map(|left| left.code).collect()
}

#[test]
fn tasks_cross_both_ways_in_one_plan() {
    let notes = vault(
        "- [?] #task Park [priority:: medium] ^park\n\t- a note ^sub\n\
         - [*] #task Live ^live\n",
        "- [*] #task Home [priority:: low] ^home\n- [x] #task Over ^over\n",
        &[
            (
                "done/sase.md",
                "See [[sase#^park]] and [[sase_ideas#^home]]\n",
            ),
            ("2026/20261005.md", "- [[sase#^sub|x]]\n"),
        ],
    );
    let (first, notes) = run(&notes);
    let moved: Vec<_> = first.pairs[0]
        .moves
        .iter()
        .map(|moved| (moved.task.title.as_str(), moved.level, moved.task.line))
        .collect();
    assert_eq!(
        moved,
        [("Home", None, 8), ("Over", None, 9), ("Park", Some(1), 10)]
    );
    assert!(text(&notes, "sase_ideas.md").ends_with(
        "## Tasks\n\n### P2\n\n- [?] #task Park [priority:: medium] ^park\n\t- a note ^sub\n"
    ));
    let main = text(&notes, "sase.md");
    for id in ["^home", "^over", "^live", "^prj"] {
        assert_eq!(main.matches(id).count(), 1, "{main}");
    }
    assert!(!main.contains("^park"), "{main}");
    assert_eq!(
        text(&notes, "done/sase.md"),
        "See [[sase_ideas#^park]] and [[sase#^home]]\n"
    );
    assert_eq!(
        text(&notes, "2026/20261005.md"),
        "- [[sase_ideas#^sub|x]]\n"
    );
    assert_eq!(first.repaired.len(), 2);
}

#[test]
fn a_pair_that_is_unsound_fresh_or_not_asked_for_is_left_alone() {
    let parked = "- [?] #task Park [priority:: medium] ^park\n";
    let notes = vault(parked, "", &[]);
    let fresh =
        plan_with(&notes, None, &|note| note == Path::new("sase_ideas.md"));
    assert_eq!(fresh.pairs[0].state, PairState::TooFresh);
    assert!(fresh.files.is_empty());

    let other = plan_with(&notes, Some(Path::new("other.md")), &|_| false);
    assert!(other.pairs.is_empty() && other.files.is_empty());
    let own = plan_with(&notes, Some(Path::new("sase.md")), &|_| false);
    assert_eq!(own.moves(), 1);

    let mut broken = notes;
    let main = broken.get_mut(Path::new("sase.md")).unwrap();
    *main = main.replace("idea_note: \"[[sase_ideas]]\"\n", "");
    let broken = plan(&broken);
    assert!(matches!(broken.pairs[0].state, PairState::Unsound(_)));
    assert!(broken.files.is_empty());
}

#[test]
fn a_finished_copy_goes_and_a_different_one_stays() {
    let parked = "- [?] #task Park [priority:: medium] ^park\n\t- a note\n";
    let (first, notes) = run(&vault(parked, parked, &[]));
    assert!(first.pairs[0].moves[0].finished);
    assert!(!text(&notes, "sase.md").contains("^park"));
    assert_eq!(text(&notes, "sase_ideas.md").matches("^park").count(), 1);

    // Without an ID the whole block has to match.
    let plain = parked.replace(" ^park", "");
    let (first, notes) = run(&vault(&plain, &plain, &[]));
    assert!(first.pairs[0].moves[0].finished);
    assert_eq!(text(&notes, "sase_ideas.md").matches("Park").count(), 1);

    for other in [
        parked.replace("a note", "a nota"),
        "- [?] #task Else [priority:: low] ^park\n".to_string(),
        "- [?] #task Else [priority:: low]\n\t- a req ^PARK\n".to_string(),
    ] {
        let notes = vault(parked, &other, &[]);
        let (first, after) = run(&notes);
        assert_eq!(codes(&first), [IN_BOTH_NOTES], "{other}");
        assert_eq!(first.moves(), 0, "{other}");
        assert!(text(&after, "sase.md").contains(parked), "{other}");
        assert!(text(&after, "sase_ideas.md").contains(&other), "{other}");
    }
}

#[test]
fn a_task_that_cannot_move_does_not_stop_the_others() {
    let notes = vault(
        "- [?] #task Park [priority:: medium] ^park\n\
         - [?] #task Torn [priority:: low] [priority:: high] ^torn\n\
         - [?] #task Twin [priority:: low] ^twin\n\
         - [?] #task Twin too [priority:: low] ^twin\n",
        "",
        &[],
    );
    let (first, notes) = run(&notes);
    assert!(codes(&first).contains(&"two_priorities"), "{first:?}");
    assert!(text(&notes, "sase_ideas.md").contains("^park"));
    let main = text(&notes, "sase.md");
    assert!(main.contains("^torn"));
    let everywhere = format!("{main}{}", text(&notes, "sase_ideas.md"));
    assert_eq!(everywhere.matches("^twin").count(), 2, "{everywhere}");
}

/// A task for the property test. Most get an ID, and few IDs exist, so the
/// notes often share one.
fn any_task() -> impl Strategy<Value = String> {
    (
        prop::sample::select(vec![' ', '?', '?', '?', '*', '/', 'x', '-']),
        prop::sample::select(vec![
            "",
            " [priority:: high]",
            " [priority:: medium]",
            " [priority:: low]",
            " [priority:: low] [priority:: high]",
            " [priority:: odd]",
        ]),
        prop::sample::select(vec![
            "",
            " [scheduled:: 2026-10-05]",
            " [scheduled:: 2026-10-01]",
            " [scheduled:: 2026-12-01]",
        ]),
        0..30_u32,
        prop::sample::select(vec![
            "",
            "\n\t- child",
            "\n\t- [ ] #task Nested",
            "\n\t```sase\n\t- [ ] #task code\n\t```",
            "\n\n\tafter a blank line",
        ]),
    )
        .prop_map(|(status, priority, date, number, child)| {
            let id = if number < 24 {
                format!(" ^id-{number}")
            } else {
                String::new()
            };
            format!(
                "- [{status}] #task Task {number}{priority}{date}{id}{child}\n"
            )
        })
}

fn any_body() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => any_task(),
        1 => prop::sample::select(vec![
            "\n### P1\n\n".to_string(),
            "\n### P3\n\nWhy these wait.\n\n".to_string(),
            "\n### Garden\n\n".to_string(),
            "\nSome prose.\n\n".to_string(),
        ]),
    ];
    prop::collection::vec(piece, 0..9).prop_map(|pieces| pieces.concat())
}

/// How often each line is there, without blank lines and group headings.
fn lines(notes: &Vault) -> BTreeMap<String, usize> {
    let own: BTreeSet<String> = labels()
        .into_iter()
        .chain(["Due today".to_string()])
        .map(|label| format!("### {label}"))
        .collect();
    let mut counts = BTreeMap::new();
    for line in notes.values().flat_map(|text| text.lines()) {
        if !line.trim().is_empty() && !own.contains(line) {
            *counts.entry(line.to_string()).or_default() += 1;
        }
    }
    counts
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn no_line_is_lost_or_doubled_and_a_second_run_rests(
        main in any_body(),
        idea in any_body(),
    ) {
        let notes = vault(&main, &idea, &[]);
        let first = plan(&notes);
        let moved = after(&notes, &first);
        let has_copy = first.pairs[0].moves.iter().any(|moved| moved.finished);
        let (old, new) = (lines(&notes), lines(&moved));
        if has_copy {
            // An exact copy is the one thing that may go.
            prop_assert!(old.keys().eq(new.keys()));
        } else {
            prop_assert_eq!(old, new);
        }
        let second = plan(&moved);
        prop_assert_eq!(second.moves(), 0);
        prop_assert_eq!(second.files, BTreeMap::new());
    }
}
