use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::Value;

use crate::native::{
    capture::{session_clock, SessionClock},
    capture_pomodoros::{self, PomodoroState},
    vault_links::NoteIndex,
};

use super::facts::{NoteFacts, NoteOffClock, NoteTheme};
use super::{
    attribute_session, closed_session_task_credit, effective_clock,
    fallback_hue, session_links, split_minutes, ClockSource, DiskHomeSource,
    HomeResolver, HomeSource, Hue, IndexedHomeSource, SessionLink, TypeRules,
};

#[derive(Debug, Deserialize)]
struct Vectors {
    notes: BTreeMap<PathBuf, String>,
    cases: Vec<VectorCase>,
}

#[derive(Debug, Deserialize)]
struct VectorCase {
    name: String,
    daily_path: PathBuf,
    pomodoros: String,
    expected: Vec<Value>,
    #[serde(default)]
    expected_lead_homes: Vec<Option<String>>,
    #[serde(default)]
    expected_health: ExpectedHealth,
    #[serde(default)]
    rust_only: bool,
}

#[derive(Debug, Default, Deserialize)]
struct ExpectedHealth {
    unfiled_links: u32,
    ambiguous_links: u32,
    unresolved_links: u32,
    area_color_invalid: usize,
    #[serde(default)]
    root_field_invalid: usize,
    #[serde(default)]
    root_field_not_root: usize,
}

#[test]
fn shared_vectors_match_indexed_and_disk_sources() {
    let vectors: Vectors = serde_json::from_str(include_str!(
        "../../../tests/fixtures/pomodoro_homes/vectors.json"
    ))
    .expect("homes vectors parse");
    let note_index = NoteIndex::from_paths(vectors.notes.keys().cloned());
    let temp = tempfile::tempdir().expect("temporary mini-vault");
    for (path, contents) in &vectors.notes {
        let full_path = temp.path().join(path);
        fs::create_dir_all(full_path.parent().expect("note parent"))
            .expect("create mini-vault directory");
        fs::write(full_path, contents).expect("write mini-vault note");
    }

    for case in &vectors.cases {
        assert_eq!(
            case.rust_only,
            case.name == "ambiguous-basename",
            "only ambiguous-basename should be rust_only: {}",
            case.name,
        );
        let daily = format!("## Pomodoros\n{}", case.pomodoros);
        let indexed = evaluate_case(
            IndexedHomeSource::from_notes(&note_index, &vectors.notes),
            case,
            &daily,
        );
        assert_eq!(indexed.0, case.expected, "indexed: {}", case.name);
        assert_eq!(
            indexed.2, case.expected_lead_homes,
            "indexed lead homes: {}",
            case.name
        );
        assert_health(&indexed.1, &case.expected_health, &case.name);

        let disk =
            evaluate_case(DiskHomeSource::new(temp.path()), case, &daily);
        assert_eq!(disk.0, case.expected, "disk: {}", case.name);
        assert_eq!(
            disk.2, case.expected_lead_homes,
            "disk lead homes: {}",
            case.name
        );
        assert_health(&disk.1, &case.expected_health, &case.name);
    }

    assert_eq!(fallback_hue("job"), Hue::Magenta);
}

#[test]
fn closed_session_task_credit_uses_stats_split_and_link_identity() {
    let notes = BTreeMap::from([
        (PathBuf::from("bob.md"), "- [ ] First ^first\n".to_string()),
        (
            PathBuf::from("area.md"),
            "- [ ] Second ^second\n".to_string(),
        ),
    ]);
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let source = IndexedHomeSource::from_notes(&index, &notes);
    let resolver = HomeResolver::new(source);
    let links = vec![link("bob", "first"), link("area", "second")];

    assert_eq!(
        closed_session_task_credit(
            &links,
            12,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        Some(BTreeMap::from([
            ("area.md#^second".to_string(), 6),
            ("bob.md#^first".to_string(), 6),
        ]))
    );
    assert_eq!(
        closed_session_task_credit(
            &links,
            5,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        Some(BTreeMap::from([
            ("area.md#^second".to_string(), 2),
            ("bob.md#^first".to_string(), 3),
        ]))
    );
}

#[test]
fn closed_session_task_credit_deduplicates_aliases_and_handles_unlinked_rows() {
    let notes = BTreeMap::from([(
        PathBuf::from("bob.md"),
        "- [ ] First ^first\n".to_string(),
    )]);
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let source = IndexedHomeSource::from_notes(&index, &notes);
    let resolver = HomeResolver::new(source);
    let duplicate = vec![link("bob", "first"), link("bob.md", "first")];

    assert_eq!(
        closed_session_task_credit(
            &duplicate,
            9,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        Some(BTreeMap::from([("bob.md#^first".to_string(), 9)]))
    );
    assert_eq!(
        closed_session_task_credit(
            &[],
            7,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        Some(BTreeMap::from([("unlinked".to_string(), 7)]))
    );
}

#[test]
fn closed_session_task_credit_refuses_missing_and_ambiguous_links() {
    let notes = BTreeMap::from([
        (PathBuf::from("one/foo.md"), "- [ ] One ^one\n".to_string()),
        (PathBuf::from("two/foo.md"), "- [ ] Two ^two\n".to_string()),
    ]);
    let index = NoteIndex::from_paths(notes.keys().cloned());
    let source = IndexedHomeSource::from_notes(&index, &notes);
    let resolver = HomeResolver::new(source);

    assert_eq!(
        closed_session_task_credit(
            &[link("missing", "task")],
            5,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        None
    );
    assert_eq!(
        closed_session_task_credit(
            &[link("foo", "one")],
            5,
            Path::new("2026/20261105.md"),
            &resolver
        ),
        None
    );
}

fn link(target: &str, block_id: &str) -> SessionLink {
    SessionLink {
        target: target.to_string(),
        block_id: block_id.to_string(),
        line: 1,
        embedded: false,
    }
}

#[test]
fn session_link_sibling_includes_struck_and_embedded_bare_links_only() {
    let daily = "## Pomodoros\n- [ ] ()\n  - [[plain#^a]]\n  - ~~[[struck#^b]]~~\n  - ![[embed#^c]]\n  - prose [[mixed#^d]]\n    - [[nested#^e]]\n  ```\n  [[fenced#^f]]\n  ```\n";
    let links = session_links(daily, 1);
    assert_eq!(links.len(), 3);
    assert_eq!(links[0].target, "plain");
    assert_eq!(links[1].target, "struck");
    assert_eq!(links[2].target, "embed");
    assert!(links[2].embedded);

    let queued =
        crate::native::capture_pomodoro_start::list_queued_links(daily, 1);
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[0].path_part, "plain");
    assert_eq!(queued[1].path_part, "embed");
}

#[test]
fn split_minutes_uses_ledger_order_for_remainder() {
    assert_eq!(split_minutes(8, 3), vec![4, 2, 2]);
    assert_eq!(split_minutes(5, 3), vec![3, 1, 1]);
    assert_eq!(split_minutes(3, 0), Vec::<u32>::new());
}

#[test]
fn fallback_palette_fnv_vector_is_pinned() {
    assert_eq!(fallback_hue("job"), Hue::Magenta);
    assert_eq!(super::palette::fnv1a32(b"job"), 3_721_670_620);
}

#[test]
fn note_facts_parse_theme_scalars_lists_and_off() {
    let named = NoteFacts::parse("---\ntype: [[project]]\ntheme: WRITE\n---\n");
    assert_eq!(named.theme, Some(NoteTheme::Name("WRITE".into())));
    assert!(!named.theme_conflict);
    let quoted =
        NoteFacts::parse("---\ntype: [[area]]\ntheme: \"BUILD\"\n---\n");
    assert_eq!(quoted.theme, Some(NoteTheme::Name("BUILD".into())));
    let off = NoteFacts::parse("---\ntype: [[project]]\ntheme: Off\n---\n");
    assert_eq!(off.theme, Some(NoteTheme::Off));
    let blank = NoteFacts::parse("---\ntype: [[project]]\ntheme:\n---\n");
    assert_eq!(blank.theme, None);
    let flow = NoteFacts::parse(
        "---\ntype: [[project]]\ntheme: [BUILD, WRITE]\n---\n",
    );
    assert!(matches!(flow.theme, Some(NoteTheme::Invalid(_))));
    let block =
        NoteFacts::parse("---\ntype: [[project]]\ntheme:\n  - BUILD\n---\n");
    assert!(matches!(block.theme, Some(NoteTheme::Invalid(_))));
    let composite =
        NoteFacts::parse("---\ntype: [[project]]\ntheme: BUILD + FIX\n---\n");
    assert!(matches!(composite.theme, Some(NoteTheme::Invalid(_))));
    let ignored = NoteFacts::parse(
        "---\ntype: [[note]]\ntheme: BUILD\nparent: [[dev]]\n---\n",
    );
    assert_eq!(ignored.theme, Some(NoteTheme::Name("BUILD".into())));
    let padded_off =
        NoteFacts::parse("---\ntype: [[project]]\ntheme: \" off \"\n---\n");
    assert_eq!(padded_off.theme, Some(NoteTheme::Off));
    let quoted_blank =
        NoteFacts::parse("---\ntype: [[project]]\ntheme: \"   \"\n---\n");
    assert_eq!(quoted_blank.theme, None);
    let unindented =
        NoteFacts::parse("---\ntype: [[project]]\ntheme:\n- WRITE\n---\n");
    assert!(matches!(unindented.theme, Some(NoteTheme::Invalid(_))));
    let blank_then_list =
        NoteFacts::parse("---\ntype: [[project]]\ntheme:\n\n  - WRITE\n---\n");
    assert!(matches!(blank_then_list.theme, Some(NoteTheme::Invalid(_))));
    let blank_then_key = NoteFacts::parse(
        "---\ntype: [[project]]\ntheme:\nparent: [[dev]]\n---\n",
    );
    assert_eq!(blank_then_key.theme, None);
}

#[test]
fn note_facts_parse_canonical_task_type_and_conflict() {
    let canonical =
        NoteFacts::parse("---\ntype: [[area]]\ntask_type: BUILD\n---\n");
    assert_eq!(canonical.theme, Some(NoteTheme::Name("BUILD".into())));
    assert!(!canonical.theme_conflict);
    let wins = NoteFacts::parse(
        "---\ntype: [[area]]\ntask_type: FIX\ntheme: BUILD\n---\n",
    );
    assert_eq!(wins.theme, Some(NoteTheme::Name("FIX".into())));
    assert!(wins.theme_conflict);
    let same = NoteFacts::parse(
        "---\ntype: [[area]]\ntask_type: BUILD\ntheme: BUILD\n---\n",
    );
    assert_eq!(same.theme, Some(NoteTheme::Name("BUILD".into())));
    assert!(!same.theme_conflict);
    let legacy_only =
        NoteFacts::parse("---\ntype: [[project]]\ntheme: WRITE\n---\n");
    assert_eq!(legacy_only.theme, Some(NoteTheme::Name("WRITE".into())));
    assert!(!legacy_only.theme_conflict);
    let off_conflict = NoteFacts::parse(
        "---\ntype: [[area]]\ntask_type: off\ntheme: BUILD\n---\n",
    );
    assert_eq!(off_conflict.theme, Some(NoteTheme::Off));
    assert!(off_conflict.theme_conflict);
}

#[test]
fn note_facts_parse_offclock_as_a_strict_tristate() {
    for (value, expected) in [
        ("true", Some(NoteOffClock::True)),
        ("TRUE", Some(NoteOffClock::True)),
        ("\"TrUe\"", Some(NoteOffClock::True)),
        ("false", Some(NoteOffClock::False)),
        ("'FALSE'", Some(NoteOffClock::False)),
        ("", None),
    ] {
        let contents = format!("---\ntype: [[area]]\noffclock: {value}\n---\n");
        assert_eq!(NoteFacts::parse(&contents).offclock, expected, "{value}");
    }
    for value in ["yes", "no", "on", "off", "1", "0", "[true]"] {
        let contents = format!("---\ntype: [[area]]\noffclock: {value}\n---\n");
        assert!(
            matches!(
                NoteFacts::parse(&contents).offclock,
                Some(NoteOffClock::Invalid(_))
            ),
            "{value}"
        );
    }
    assert_eq!(
        NoteFacts::parse("---\ntype: [[area]]\noffclock:\n---\n").offclock,
        None
    );
    assert!(matches!(
        NoteFacts::parse("---\ntype: [[area]]\noffclock:\n  - true\n---\n")
            .offclock,
        Some(NoteOffClock::Invalid(_))
    ));
}

#[test]
fn effective_clock_uses_tags_and_the_shared_root_note_walk() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock: true\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("abby.md"),
        "---\ntype: [[area]]\nparent: [[love]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("fun.md"),
        "---\ntype: [[area]]\nparent: [[love]]\noffclock: false\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("surf.md"),
        "---\ntype: [[area]]\nparent: [[fun]]\noffclock: true\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("dog.md"),
        "---\ntype: [[article]]\nparent: [[love]]\noffclock: false\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("lenard.md"),
        "---\ntype: [[article]]\nparent: [[dog]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("invalid.md"),
        "---\ntype: [[project]]\nparent: [[love]]\noffclock: maybe\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("cycle.md"),
        "---\ntype: [[area]]\nparent: [[cycle]]\noffclock: true\n---\n"
            .to_string(),
    );
    let daily = concat!(
        "## Events\n",
        "- [ ] #task **0800-0900** Event [root:: abby] ^event\n",
        "- [ ] #task **0830-0900** Override #on [root:: abby] ^override\n",
        "- [ ] #task **0900-1000** Bad root [root:: missing] ^bad\n",
        "## Pomodoros\n",
    );
    notes.insert(PathBuf::from("2026/20261102.md"), daily.to_string());
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));

    let inherited_event = effective_clock(
        &mut resolver,
        Path::new("2026/20261102.md"),
        "- [ ] #task **0800-0900** Event [root:: abby] ^event",
    );
    assert!(inherited_event.off_clock);
    assert_eq!(inherited_event.source, ClockSource::Note);
    assert_eq!(inherited_event.note.as_deref(), Some("love.md"));
    let mut event_rows = crate::native::event_task::events_in_note(
        daily,
        NaiveDate::from_ymd_opt(2026, 11, 2).expect("date"),
    );
    crate::native::event_task::enrich_event_clocks(
        Path::new("2026/20261102.md"),
        daily,
        &mut event_rows,
        &mut resolver,
    );
    assert!(event_rows[0].off_clock);
    assert_eq!(event_rows[0].clock_source, ClockSource::Note);
    assert_eq!(event_rows[0].clock_note.as_deref(), Some("love.md"));
    assert!(!event_rows[1].off_clock);
    assert_eq!(event_rows[1].clock_source, ClockSource::OnTag);
    let fun = effective_clock(&mut resolver, Path::new("fun.md"), "- [ ] Surf");
    assert!(!fun.off_clock);
    assert_eq!(fun.source, ClockSource::Note);
    let surf =
        effective_clock(&mut resolver, Path::new("surf.md"), "- [ ] Surf");
    assert!(surf.off_clock);
    assert_eq!(surf.note.as_deref(), Some("surf.md"));
    let passed_through =
        effective_clock(&mut resolver, Path::new("lenard.md"), "- [ ] Lenard");
    assert!(passed_through.off_clock);
    assert_eq!(passed_through.note.as_deref(), Some("love.md"));
    effective_clock(&mut resolver, Path::new("lenard.md"), "- [ ] Again");
    let invalid =
        effective_clock(&mut resolver, Path::new("invalid.md"), "- [ ] Task");
    assert!(!invalid.off_clock);
    assert_eq!(invalid.source, ClockSource::InvalidNote);
    assert_eq!(invalid.note.as_deref(), Some("invalid.md"));
    effective_clock(&mut resolver, Path::new("invalid.md"), "- [ ] Again");
    assert_eq!(
        effective_clock(&mut resolver, Path::new("love.md"), "- [ ] Task #on")
            .source,
        ClockSource::OnTag
    );
    let conflict = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Task #off #on",
    );
    assert!(!conflict.off_clock);
    assert_eq!(conflict.source, ClockSource::OnTag);
    assert!(
        effective_clock(&mut resolver, Path::new("fun.md"), "- [ ] Task #off")
            .off_clock
    );
    let daily_default = effective_clock(
        &mut resolver,
        Path::new("2026/20261102.md"),
        "- [ ] #task **0700-0730** Untagged ^unrooted",
    );
    assert_eq!(daily_default.source, ClockSource::Default);
    let invalid_root = effective_clock(
        &mut resolver,
        Path::new("2026/20261102.md"),
        "- [ ] #task **0900-1000** Bad root [root:: missing] ^bad",
    );
    assert_eq!(invalid_root.source, ClockSource::Default);
    assert_eq!(resolver.health().root_field_invalid.len(), 1);
    let cycle =
        effective_clock(&mut resolver, Path::new("cycle.md"), "- [ ] Cycle");
    assert!(cycle.off_clock);
    assert_eq!(resolver.health().note_offclock_invalid.len(), 1);
    assert_eq!(resolver.health().note_offclock_ignored.len(), 1);
}

#[test]
fn note_facts_collect_unique_task_roots_and_skip_duplicates() {
    use crate::native::task_root::{RootRepairKind, TaskRootState};
    let facts = NoteFacts::parse(
        "---\ntype: [[area]]\n---\n\n- [ ] #task A [root:: sase] ^a\n- [ ] #task B (root:: gtd) ^b\n- [ ] #task C [root:: sase] ^dup\n- [ ] #task D [root:: gtd] ^dup\n- [ ] #task S [root :: sase] ^spaced\n- [ ] #task P (root  ::gtd) ^paren\n```\n- [ ] #task Fence [root:: sase] ^fence\n```\n",
    );
    assert_eq!(facts.task_roots.len(), 4);
    assert_eq!(
        facts.task_roots["a"].state,
        TaskRootState::Set { raw: "sase".into() }
    );
    assert_eq!(facts.task_roots["a"].line_number, 5);
    assert_eq!(
        facts.task_roots["b"].state,
        TaskRootState::Set { raw: "gtd".into() }
    );
    assert_eq!(
        facts.task_roots["spaced"].state,
        TaskRootState::Set { raw: "sase".into() }
    );
    assert_eq!(
        facts.task_roots["paren"].state,
        TaskRootState::Set { raw: "gtd".into() }
    );
    assert!(!facts.task_roots.contains_key("dup"));
    assert!(!facts.task_roots.contains_key("fence"));
    let invalid = NoteFacts::parse("- [ ] #task Bad [root:: [[sase]]] ^bad\n");
    assert!(matches!(
        invalid.task_roots["bad"].state,
        TaskRootState::Repair {
            kind: RootRepairKind::Invalid,
            ..
        }
    ));
}

#[test]
fn home_for_task_uses_set_root_as_if_residence() {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("dev.md"),
        "---\ntype: [[area]]\ncolor: blue\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("sase.md"),
        "---\ntype: [[project]]\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("sase_goals.md"),
        "---\ntype: [[project]]\nparent: [[sase]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("inbox.md"),
        "---\ntype: [[area]]\ncolor: aqua\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("My Area.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));
    let rooted = resolver.home_for_task(
        Path::new("inbox.md"),
        7,
        "- [ ] #task Inbox sase [root:: sase] ^inbox-sase",
    );
    assert_eq!(rooted.key, "sase.md");
    assert_eq!(rooted.root_parent, "sase.md");
    assert_eq!(rooted.residence_chain[0], "sase.md");
    let goals = resolver.home_for_task(
        Path::new("inbox.md"),
        9,
        "- [ ] #task Inbox goals [root:: sase_goals] ^inbox-goals",
    );
    assert_eq!(goals.key, "sase_goals.md");
    assert_eq!(goals.root_parent, "sase.md");
    assert_eq!(resolver.health().root_field_not_root.len(), 1);
    let missing = resolver.home_for_task(
        Path::new("inbox.md"),
        10,
        "- [ ] #task Inbox missing [root:: nope] ^inbox-missing",
    );
    assert_eq!(missing.key, "inbox.md");
    assert_eq!(resolver.health().root_field_invalid.len(), 1);
    let spaced = resolver.home_for_task(
        Path::new("inbox.md"),
        11,
        "- [ ] #task X [root:: My Area] ^x",
    );
    assert_eq!(spaced.key, "My Area.md");
    assert_eq!(resolver.health().root_field_invalid.len(), 1);
}

#[test]
fn home_for_link_uses_spaced_root_key_on_the_block() {
    use crate::native::vault_links::LinkResolution;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("dev.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("sase.md"),
        "---\ntype: [[project]]\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("inbox.md"),
        "---\ntype: [[area]]\ncolor: aqua\n---\n\n- [ ] #task S [root :: sase] ^spaced\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));
    let home = resolver.home_for_link(
        Path::new("2026/20261029.md"),
        LinkResolution::Found(PathBuf::from("inbox.md")),
        "spaced",
    );
    assert_eq!(home.key, "sase.md");
}

#[test]
fn leftover_rollup_key_neither_regroups_nor_warns() {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("dev.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("sase.md"),
        "---\ntype: [[project]]\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("sase_blog.md"),
        "---\ntype: [[project]]\nparent: [[sase]]\nrollup: subprojects\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));
    let home = resolver.resolve_note(Path::new("sase_blog.md"));
    assert_eq!(home.key, "sase_blog.md");
    assert_eq!(resolver.health().area_color_invalid.len(), 0);
}

#[test]
fn root_parent_follows_the_examples_table() {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    let mut notes = BTreeMap::new();
    let area = |parent: &str| {
        format!("---\ntype: [[area]]\nparent: [[{parent}]]\n---\n")
    };
    let project = |parent: &str| {
        format!("---\ntype: [[project]]\nparent: [[{parent}]]\n---\n")
    };
    notes.insert(
        PathBuf::from("dev.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("gtd.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(PathBuf::from("gtd_daily.md"), area("gtd"));
    notes.insert(PathBuf::from("sase.md"), project("dev"));
    notes.insert(PathBuf::from("bob.md"), project("gtd"));
    notes.insert(PathBuf::from("sase_blog.md"), project("sase"));
    notes.insert(PathBuf::from("sase_blog_notes.md"), project("sase_blog"));
    notes.insert(PathBuf::from("deep.md"), project("sase_blog_notes"));
    notes.insert(PathBuf::from("p.md"), project("gtd_daily"));
    notes.insert(
        PathBuf::from("plain.md"),
        "---\ntype: [[note]]\nparent: [[q]]\n---\n".to_string(),
    );
    notes.insert(PathBuf::from("q.md"), project("dev"));
    notes.insert(PathBuf::from("leaf.md"), project("plain"));
    notes.insert(
        PathBuf::from("done/sase_blog_done.md"),
        "---\ntype: [[done]]\nparent: [[sase_blog]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("ref_x.md"),
        "---\ntype: [[ref]]\nparent: [[bob]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("ref_y.md"),
        "---\ntype: [[ref]]\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(PathBuf::from("orphan.md"), project("orphan_parent"));
    notes.insert(
        PathBuf::from("orphan_parent.md"),
        "---\ntype: [[project]]\n---\n".to_string(),
    );
    notes.insert(PathBuf::from("cycle_a.md"), project("cycle_b"));
    notes.insert(PathBuf::from("cycle_b.md"), project("cycle_a"));
    // 16-note cap chain: depth0..depth15 plus an area at depth16.
    for depth in 0..=15 {
        notes.insert(
            PathBuf::from(format!("cap{depth}.md")),
            format!(
                "---\ntype: [[note]]\nparent: [[cap{}.md]]\n---\n",
                depth + 1
            ),
        );
    }
    notes.insert(
        PathBuf::from("cap16.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    // Plain project chain: leaf lives in a project under a plain note.
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));
    // Top-level projects are their own root.
    assert_eq!(
        resolver.resolve_note(Path::new("sase.md")).root_parent,
        "sase.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("bob.md")).root_parent,
        "bob.md"
    );
    // Sub-projects fold into the top-level project.
    assert_eq!(
        resolver.resolve_note(Path::new("sase_blog.md")).root_parent,
        "sase.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("sase_blog_notes.md"))
            .root_parent,
        "sase.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("deep.md")).root_parent,
        "sase.md"
    );
    // Areas are their own root, including sub-areas.
    assert_eq!(
        resolver.resolve_note(Path::new("dev.md")).root_parent,
        "dev.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("gtd_daily.md")).root_parent,
        "gtd_daily.md"
    );
    // A project under a sub-area is its own root.
    assert_eq!(resolver.resolve_note(Path::new("p.md")).root_parent, "p.md");
    // Archive and reference wrappers are walked through.
    assert_eq!(
        resolver
            .resolve_note(Path::new("done/sase_blog_done.md"))
            .root_parent,
        "sase.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("ref_x.md")).root_parent,
        "bob.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("ref_y.md")).root_parent,
        "dev.md"
    );
    // A project under a plain note under a project folds to the top.
    assert_eq!(
        resolver.resolve_note(Path::new("leaf.md")).root_parent,
        "q.md"
    );
    // An area-less walk falls back to the outermost project.
    let orphan = resolver.resolve_note(Path::new("orphan.md"));
    assert_eq!(orphan.root_parent, "orphan_parent.md");
    assert_eq!(orphan.area, "@unfiled");
    // Cycles stop on repeat; the outermost reached project stands in.
    let cycle = resolver.resolve_note(Path::new("cycle_a.md"));
    assert_eq!(cycle.root_parent, "cycle_b.md");
    // The 16-note cap never reaches the area, so the link is unfiled.
    let capped = resolver.resolve_note(Path::new("cap0.md"));
    assert_eq!(capped.key, "@unfiled");
    assert_eq!(capped.root_parent, "@unfiled");
    // Buckets are their own root.
    assert_eq!(unlinked_home_root(), "@unlinked");
    assert_eq!(unfiled_home_root(), "@unfiled");
}

#[test]
fn daily_notes_walk_like_any_other_note() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("2026/20261017.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("2026/2026-10-17.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("2026/20261018.md"),
        "# plain daily\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));

    // A canonical daily path is not a bucket: an area frontmatter still
    // makes the note its own area home.
    let area_home = resolver.resolve_note(Path::new("2026/20261017.md"));
    assert_eq!(area_home.key, "2026/20261017.md");
    assert_eq!(area_home.root_parent, "2026/20261017.md");
    assert_eq!(
        resolver.resolve_note(Path::new("2026/2026-10-17.md")).key,
        "2026/2026-10-17.md"
    );
    // Without an area or project, a daily-note task is unfiled.
    assert_eq!(
        resolver.resolve_note(Path::new("2026/20261018.md")).key,
        "@unfiled"
    );
}

#[test]
fn root_flag_makes_a_project_its_own_root_parent() {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    let mut notes = BTreeMap::new();
    let project = |parent: &str| {
        format!("---\ntype: [[project]]\nparent: [[{parent}]]\n---\n")
    };
    let root_project = |parent: &str| {
        format!(
            "---\ntype: [[project]]\nroot: true\nparent: [[{parent}]]\n---\n"
        )
    };
    notes.insert(
        PathBuf::from("dev.md"),
        "---\ntype: [[area]]\n---\n".to_string(),
    );
    notes.insert(PathBuf::from("sase.md"), project("dev"));
    notes.insert(PathBuf::from("sase_goals.md"), project("sase"));
    notes.insert(PathBuf::from("sase_blog.md"), root_project("sase"));
    notes.insert(PathBuf::from("sase_pre_blog.md"), project("sase_blog"));
    notes.insert(
        PathBuf::from("done/sase_blog_done.md"),
        "---\ntype: [[done]]\nparent: [[sase_blog]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("ref_under_blog.md"),
        "---\ntype: [[ref]]\nparent: [[sase_pre_blog]]\n---\n".to_string(),
    );
    // Nested flags: the nearest flag wins.
    notes.insert(
        PathBuf::from("nested_flag.md"),
        root_project("sase_pre_blog"),
    );
    notes.insert(PathBuf::from("under_nested.md"), project("nested_flag"));
    // Flagged top-level project is unchanged.
    notes.insert(
        PathBuf::from("top.md"),
        "---\ntype: [[project]]\nroot: true\nparent: [[dev]]\n---\n"
            .to_string(),
    );
    // Flags on non-project notes are ignored.
    notes.insert(
        PathBuf::from("flagged_area.md"),
        "---\ntype: [[area]]\nroot: true\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("flagged_ref.md"),
        "---\ntype: [[ref]]\nroot: true\nparent: [[dev]]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("flagged_archive.md"),
        "---\ntype: [[done]]\nroot: true\nparent: [[sase]]\n---\n".to_string(),
    );
    // Quoted/cased values count; other values do not.
    notes.insert(
        PathBuf::from("quoted_root.md"),
        "---\ntype: [[project]]\nroot: \"true\"\nparent: [[sase]]\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("cased_root.md"),
        "---\ntype: [[project]]\nroot: True\nparent: [[sase]]\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("false_root.md"),
        "---\ntype: [[project]]\nroot: false\nparent: [[sase]]\n---\n"
            .to_string(),
    );
    notes.insert(
        PathBuf::from("yes_root.md"),
        "---\ntype: [[project]]\nroot: yes\nparent: [[sase]]\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(&note_index, &notes));
    // A flagged sub-project is its own root.
    assert_eq!(
        resolver.resolve_note(Path::new("sase_blog.md")).root_parent,
        "sase_blog.md"
    );
    // Its sub-project, a done archive, and a ref under it root there.
    assert_eq!(
        resolver
            .resolve_note(Path::new("sase_pre_blog.md"))
            .root_parent,
        "sase_blog.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("done/sase_blog_done.md"))
            .root_parent,
        "sase_blog.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("ref_under_blog.md"))
            .root_parent,
        "sase_blog.md"
    );
    // An unflagged sibling still folds to the top-level project.
    assert_eq!(
        resolver
            .resolve_note(Path::new("sase_goals.md"))
            .root_parent,
        "sase.md"
    );
    // Nested flags: the nearest flag wins.
    assert_eq!(
        resolver
            .resolve_note(Path::new("nested_flag.md"))
            .root_parent,
        "nested_flag.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("under_nested.md"))
            .root_parent,
        "nested_flag.md"
    );
    // A flagged top-level project is unchanged.
    assert_eq!(
        resolver.resolve_note(Path::new("top.md")).root_parent,
        "top.md"
    );
    // A flag on an area, ref, or archive note is ignored.
    assert_eq!(
        resolver
            .resolve_note(Path::new("flagged_area.md"))
            .root_parent,
        "flagged_area.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("flagged_ref.md"))
            .root_parent,
        "dev.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("flagged_archive.md"))
            .root_parent,
        "sase.md"
    );
    // Quoted and cased true counts; false and yes do not.
    assert_eq!(
        resolver
            .resolve_note(Path::new("quoted_root.md"))
            .root_parent,
        "quoted_root.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("cased_root.md"))
            .root_parent,
        "cased_root.md"
    );
    assert_eq!(
        resolver
            .resolve_note(Path::new("false_root.md"))
            .root_parent,
        "sase.md"
    );
    assert_eq!(
        resolver.resolve_note(Path::new("yes_root.md")).root_parent,
        "sase.md"
    );
    // The flagged home keeps key, area, hue, and residence chain.
    let mut plain_notes = notes.clone();
    plain_notes.insert(PathBuf::from("sase_blog.md"), project("sase"));
    let plain_index = NoteIndex::from_paths(plain_notes.keys().cloned());
    let mut plain = HomeResolver::new(IndexedHomeSource::from_notes(
        &plain_index,
        &plain_notes,
    ));
    let flagged = resolver.resolve_note(Path::new("sase_blog.md"));
    let plain_home = plain.resolve_note(Path::new("sase_blog.md"));
    assert_eq!(flagged.key, plain_home.key);
    assert_eq!(flagged.area, plain_home.area);
    assert_eq!(flagged.hue, plain_home.hue);
    assert_eq!(flagged.residence_chain, plain_home.residence_chain);
}

fn unlinked_home_root() -> String {
    super::unlinked_home().root_parent.clone()
}

fn unfiled_home_root() -> String {
    super::unfiled_home().root_parent.clone()
}

#[test]
fn resolved_home_keeps_the_residence_note_chain() {
    let vectors: Vectors = serde_json::from_str(include_str!(
        "../../../tests/fixtures/pomodoro_homes/vectors.json"
    ))
    .expect("homes vectors parse");
    let note_index = NoteIndex::from_paths(vectors.notes.keys().cloned());
    let mut resolver = HomeResolver::new(IndexedHomeSource::from_notes(
        &note_index,
        &vectors.notes,
    ));
    let home = resolver.resolve_note(Path::new("sase_blog_notes.md"));
    assert_eq!(home.key, "sase_blog_notes.md");
    assert_eq!(
        home.residence_chain,
        ["sase_blog_notes.md", "sase_blog.md", "sase.md", "dev.md"]
    );
}

fn evaluate_case<S: HomeSource>(
    source: S,
    case: &VectorCase,
    daily: &str,
) -> (Vec<Value>, super::ResolverHealth, Vec<Option<String>>) {
    let scan = capture_pomodoros::scan(daily);
    assert_eq!(
        scan.entries.len(),
        case.expected.len(),
        "entry count: {}",
        case.name,
    );
    let mut resolver = HomeResolver::new(source);
    let mut leads = Vec::new();
    let actual = scan
        .entries
        .iter()
        .map(|entry| {
            let links = session_links(daily, entry.line - 1);
            let raw_line = daily
                .lines()
                .nth(entry.line.saturating_sub(1))
                .unwrap_or("");
            let clock = session_clock(raw_line);
            let untracked = matches!(clock, SessionClock::OffClock { .. });
            let minutes = if entry.state == PomodoroState::Completed {
                match clock {
                    SessionClock::Worked { minutes }
                    | SessionClock::OffClock { minutes, .. } => {
                        u32::try_from(minutes).ok()
                    }
                    SessionClock::Placeholder => None,
                }
            } else {
                None
            };
            let homes = attribute_session(
                entry.name.as_deref(),
                &links,
                entry.state == PomodoroState::Completed,
                minutes,
                untracked,
                &case.daily_path,
                &mut resolver,
            );
            leads.push(homes.lead_home.as_ref().map(|home| home.key.clone()));
            let mut value =
                serde_json::to_value(homes.homes).expect("homes JSON value");
            if untracked {
                value["off_clock"] = serde_json::Value::Bool(true);
            }
            value
        })
        .collect();
    (actual, resolver.health().clone(), leads)
}

fn default_test_rules() -> TypeRules {
    TypeRules {
        reading: Some("READ".to_string()),
        default: None,
    }
}

fn resolver_with_rules<'a>(
    note_index: &'a NoteIndex,
    notes: &'a BTreeMap<PathBuf, String>,
    rules: TypeRules,
) -> HomeResolver<IndexedHomeSource<'a>> {
    let mut resolver =
        HomeResolver::new(IndexedHomeSource::from_notes(note_index, notes));
    resolver.set_type_rules(rules);
    resolver
}

#[test]
fn offclock_types_list_decides_by_effective_type() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let meet = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Sync [type:: MEET]",
    );
    assert!(meet.off_clock);
    assert_eq!(meet.source, ClockSource::Note);
    assert_eq!(meet.note.as_deref(), Some("love.md"));
    assert_eq!(meet.key.as_deref(), Some("offclock_types"));

    let chore = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Tidy [type:: CHORE]",
    );
    assert!(!chore.off_clock);
    assert_eq!(chore.source, ClockSource::Note);
    assert_eq!(chore.key.as_deref(), Some("offclock_types"));

    // No type at all is on-clock, and the walk stops at the list.
    let untyped =
        effective_clock(&mut resolver, Path::new("love.md"), "- [ ] Tidy");
    assert!(!untyped.off_clock);
    assert_eq!(untyped.source, ClockSource::Note);
}

#[test]
fn offclock_types_tags_beat_the_list() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let on_meet = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Sync [type:: MEET] #on",
    );
    assert!(!on_meet.off_clock);
    assert_eq!(on_meet.source, ClockSource::OnTag);

    // `#off` beats a list that does not include the task's type.
    let off_chore = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Tidy [type:: CHORE] #off",
    );
    assert!(off_chore.off_clock);
    assert_eq!(off_chore.source, ClockSource::OffTag);
}

#[test]
fn offclock_types_dual_key_note_prefers_the_list() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock: true\noffclock_types: [MEET]\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    // The list wins: a CHORE task is on-clock despite `offclock: true`.
    let chore = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Tidy [type:: CHORE]",
    );
    assert!(!chore.off_clock);
    assert_eq!(chore.key.as_deref(), Some("offclock_types"));
    // A shadowed dual-key note is stats-health-only, never a capture
    // warning.
    assert_eq!(resolver.health().note_offclock_shadowed.len(), 1);
    assert_eq!(
        resolver.health().note_offclock_shadowed[0].key.as_deref(),
        Some("offclock")
    );
    assert_eq!(chore.capture_warning_code(), None);
}

#[test]
fn offclock_types_child_list_narrows_parent_true() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock: true\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("kid.md"),
        "---\ntype: [[project]]\nparent: [[love]]\noffclock_types: [MEET]\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let meet = effective_clock(
        &mut resolver,
        Path::new("kid.md"),
        "- [ ] Sync [type:: MEET]",
    );
    assert!(meet.off_clock);
    assert_eq!(meet.note.as_deref(), Some("kid.md"));

    let chore = effective_clock(
        &mut resolver,
        Path::new("kid.md"),
        "- [ ] Tidy [type:: CHORE]",
    );
    assert!(!chore.off_clock);
    assert_eq!(chore.note.as_deref(), Some("kid.md"));
}

#[test]
fn offclock_types_child_false_decides_under_parent_list() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("kid.md"),
        "---\ntype: [[project]]\nparent: [[love]]\noffclock: false\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let meet = effective_clock(
        &mut resolver,
        Path::new("kid.md"),
        "- [ ] Sync [type:: MEET]",
    );
    assert!(!meet.off_clock);
    assert_eq!(meet.source, ClockSource::Note);
    assert_eq!(meet.note.as_deref(), Some("kid.md"));
    assert_eq!(meet.key.as_deref(), Some("offclock"));
}

#[test]
fn offclock_types_empty_shapes_inherit_parent_true() {
    for frontmatter in [
        "offclock_types:",
        "offclock_types: []",
        "offclock_types: null",
        "offclock_types: ~",
    ] {
        let mut notes = BTreeMap::new();
        notes.insert(
            PathBuf::from("love.md"),
            "---\ntype: [[area]]\noffclock: true\n---\n".to_string(),
        );
        notes.insert(
            PathBuf::from("kid.md"),
            format!(
                "---\ntype: [[project]]\nparent: [[love]]\n{frontmatter}\n---\n"
            ),
        );
        let note_index = NoteIndex::from_paths(notes.keys().cloned());
        let mut resolver =
            resolver_with_rules(&note_index, &notes, default_test_rules());
        let task =
            effective_clock(&mut resolver, Path::new("kid.md"), "- [ ] Tidy");
        assert!(task.off_clock, "{frontmatter}");
        assert_eq!(task.note.as_deref(), Some("love.md"), "{frontmatter}");
    }
    // A lone `-` block item is an empty shape too.
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock: true\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("kid.md"),
        "---\ntype: [[project]]\nparent: [[love]]\noffclock_types:\n  -\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());
    let task =
        effective_clock(&mut resolver, Path::new("kid.md"), "- [ ] Tidy");
    assert!(task.off_clock);
    assert_eq!(task.note.as_deref(), Some("love.md"));
}

#[test]
fn offclock_types_invalid_item_stops_walk_and_names_key() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET, 7]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let meet = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Sync [type:: MEET]",
    );
    assert!(!meet.off_clock);
    assert_eq!(meet.source, ClockSource::InvalidNote);
    assert_eq!(meet.key.as_deref(), Some("offclock_types"));
    assert_eq!(resolver.health().note_offclock_invalid.len(), 1);
    assert_eq!(
        resolver.health().note_offclock_invalid[0].key.as_deref(),
        Some("offclock_types")
    );
    assert_eq!(meet.capture_warning_code(), Some("note_offclock_invalid"));
}

#[test]
fn offclock_types_on_non_area_note_is_ignored() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock: true\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("note.md"),
        "---\nparent: [[love]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let task =
        effective_clock(&mut resolver, Path::new("note.md"), "- [ ] Tidy");
    assert!(task.off_clock);
    assert_eq!(task.note.as_deref(), Some("love.md"));
    assert_eq!(resolver.health().note_offclock_ignored.len(), 1);
    assert_eq!(
        resolver.health().note_offclock_ignored[0].key.as_deref(),
        Some("offclock_types")
    );
}

#[test]
fn offclock_types_reads_note_default_reading_and_global_default() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("typed.md"),
        "---\ntype: [[project]]\nparent: [[love]]\ntask_type: MEET\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    // MEET inherited from a `task_type: MEET` note with no field.
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());
    let inherited =
        effective_clock(&mut resolver, Path::new("typed.md"), "- [ ] Tidy");
    assert!(inherited.off_clock);

    // A reading task resolves through the reading rule.
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [READ]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());
    let reading = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [ ] Chapter ^ref",
    );
    assert!(reading.off_clock);

    // CHORE comes only from `plan.default_type`.
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [CHORE]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver = resolver_with_rules(
        &note_index,
        &notes,
        TypeRules {
            reading: Some("READ".to_string()),
            default: Some("CHORE".to_string()),
        },
    );
    let from_default =
        effective_clock(&mut resolver, Path::new("love.md"), "- [ ] Tidy");
    assert!(from_default.off_clock);

    // `task_type: off` stops note inheritance; the global default
    // still applies.
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [CHORE]\n---\n".to_string(),
    );
    notes.insert(
        PathBuf::from("off.md"),
        "---\ntype: [[project]]\nparent: [[love]]\ntask_type: off\n---\n"
            .to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver = resolver_with_rules(
        &note_index,
        &notes,
        TypeRules {
            reading: Some("READ".to_string()),
            default: Some("CHORE".to_string()),
        },
    );
    let after_off =
        effective_clock(&mut resolver, Path::new("off.md"), "- [ ] Tidy");
    assert!(after_off.off_clock);
}

#[test]
fn offclock_types_closed_rows_keep_their_type() {
    let mut notes = BTreeMap::new();
    notes.insert(
        PathBuf::from("love.md"),
        "---\ntype: [[area]]\noffclock_types: [MEET]\n---\n".to_string(),
    );
    let note_index = NoteIndex::from_paths(notes.keys().cloned());
    let mut resolver =
        resolver_with_rules(&note_index, &notes, default_test_rules());

    let closed = effective_clock(
        &mut resolver,
        Path::new("love.md"),
        "- [x] Synced [type:: MEET]",
    );
    assert!(closed.off_clock);
    assert_eq!(closed.key.as_deref(), Some("offclock_types"));
}

fn assert_health(
    actual: &super::ResolverHealth,
    expected: &ExpectedHealth,
    case: &str,
) {
    assert_eq!(
        actual.unfiled_links, expected.unfiled_links,
        "unfiled: {case}"
    );
    assert_eq!(
        actual.ambiguous_links, expected.ambiguous_links,
        "ambiguous: {case}"
    );
    assert_eq!(
        actual.unresolved_links, expected.unresolved_links,
        "unresolved: {case}"
    );
    assert_eq!(
        actual.area_color_invalid.len(),
        expected.area_color_invalid,
        "area color lints: {case}"
    );
    assert_eq!(
        actual.root_field_invalid.len(),
        expected.root_field_invalid,
        "root field invalid: {case}"
    );
    assert_eq!(
        actual.root_field_not_root.len(),
        expected.root_field_not_root,
        "root field not root: {case}"
    );
}
