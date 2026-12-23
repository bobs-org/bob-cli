use super::*;

fn settings() -> NoteTaskSettings {
    let mut settings = crate::native::task_status_hooks::parse_tasks_settings(
        Path::new("/no-bob-vault"),
        None,
    );
    settings.global_filter = "#task".to_owned();
    settings
}

fn before(path: &str, line: usize) -> Before {
    Before {
        path: path.into(),
        line,
    }
}

fn step(
    source: (&str, &str),
    destination: (&str, &str),
    roots: &[(usize, usize)],
    moved: bool,
) -> LineageStep {
    LineageStep {
        source: source.0.into(),
        source_text: source.1.to_owned(),
        destination: destination.0.into(),
        destination_text: destination.1.to_owned(),
        roots: roots.to_vec(),
        moved,
    }
}

fn lineage(originals: &[(&str, &str)], steps: Vec<LineageStep>) -> TaskLineage {
    TaskLineage {
        steps,
        originals: originals
            .iter()
            .map(|(path, text)| (path.into(), (*text).to_owned()))
            .collect(),
        ..TaskLineage::default()
    }
}

#[test]
fn a_moved_block_keeps_its_tasks_under_a_new_id() {
    let settings = settings();
    let source = "- [ ] #task Ship ^a\n\t- [ ] #task Part\n- [ ] #task Rest\n";
    let landed =
        "- [ ] #task Other ^a\n- [ ] #task Ship ^a-2\n\t- [ ] #task Part\n";
    let lineage = lineage(
        &[("work.md", source), ("job.md", "- [ ] #task Other ^a\n")],
        vec![step(
            ("work.md", source),
            ("job.md", landed),
            &[(0, 1)],
            true,
        )],
    );
    let scans = &mut Scans::new(&settings);
    let mut notes = lineage.follow(scans);
    let job = &notes[Path::new("job.md")];
    assert_eq!(
        job.tasks,
        BTreeMap::from([
            (0, before("job.md", 0)),
            (1, before("work.md", 0)),
            (2, before("work.md", 1)),
        ])
    );
    // A new task may take the freed ID, or the freed line.
    let mut work = notes.remove(Path::new("work.md")).expect("work.md");
    work.advance("- [ ] #task New ^a\n- [ ] #task Rest\n", scans);
    assert_eq!(work.tasks, BTreeMap::from([(1, before("work.md", 2))]));
}

#[test]
fn a_block_that_lands_with_other_subtasks_only_vouches_for_its_root() {
    let source = "- [ ] #task Ship ^a\n\t- [ ] #task Part\n";
    let landed = "- [ ] #task Ship ^a\n";
    let lineage = lineage(
        &[("work.md", source)],
        vec![step(
            ("work.md", source),
            ("job.md", landed),
            &[(0, 0)],
            true,
        )],
    );
    let settings = settings();
    let notes = lineage.follow(&mut Scans::new(&settings));
    let job = &notes[Path::new("job.md")];
    assert_eq!(job.tasks, BTreeMap::from([(0, before("work.md", 0))]));
}

#[test]
fn a_recurring_spawn_continues_the_closed_task() {
    let open = "- [ ] #task Water #agent [repeat:: every day] ^w\n";
    let after = format!("{open}{}", open.replace("[ ]", "[x]"));
    let lineage = lineage(
        &[("home.md", open)],
        vec![step(
            ("home.md", open),
            ("home.md", &after),
            &[(0, 0)],
            false,
        )],
    );
    let settings = settings();
    let notes = lineage.follow(&mut Scans::new(&settings));
    let home = &notes[Path::new("home.md")];
    assert_eq!(home.tasks[&0], before("home.md", 0));
}

#[test]
fn a_task_created_and_then_moved_is_still_new() {
    let created = "- [ ] #task Fresh ^f\n";
    let lineage = lineage(
        &[("work.md", ""), ("job.md", "")],
        vec![step(
            ("work.md", created),
            ("job.md", created),
            &[(0, 0)],
            true,
        )],
    );
    let settings = settings();
    let notes = lineage.follow(&mut Scans::new(&settings));
    assert!(notes[Path::new("job.md")].tasks.is_empty());
}

#[test]
fn only_an_id_the_draft_spells_out_names_a_new_task() {
    for draft in [
        "@work^ship Ship it",
        "@work:ship",
        "- Part ^ship\n",
        "+ship",
    ] {
        assert!(draft_names(draft, "ship"), "{draft}");
    }
    for draft in ["ship", "@work^ship-it", "@work^ship_2", "@work^ships"] {
        assert!(!draft_names(draft, "ship"), "{draft}");
    }
}
