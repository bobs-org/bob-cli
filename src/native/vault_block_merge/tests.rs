use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use proptest::prelude::*;

use super::*;
use crate::native::note_tasks;

static SETTINGS: LazyLock<NoteTaskSettings> = LazyLock::new(|| {
    note_tasks::read_settings(Path::new("/nonexistent-bob-vault"))
});

const POLICIES: [MergePolicy; 4] = [
    MergePolicy {
        prefer: Side::Remote,
        insert_first: Side::Local,
    },
    MergePolicy {
        prefer: Side::Remote,
        insert_first: Side::Remote,
    },
    MergePolicy {
        prefer: Side::Local,
        insert_first: Side::Local,
    },
    MergePolicy {
        prefer: Side::Local,
        insert_first: Side::Remote,
    },
];

fn merge(
    base: &str,
    local: &str,
    remote: &str,
    policy: MergePolicy,
) -> Result<BlockMerge, String> {
    merge_blocks(&MergeInput {
        base,
        local,
        remote,
        policy,
        settings: &SETTINGS,
    })
}

fn flipped(policy: MergePolicy) -> MergePolicy {
    MergePolicy {
        prefer: policy.prefer.across(),
        insert_first: policy.insert_first.across(),
    }
}

struct Fixture {
    name: String,
    path: PathBuf,
    sections: BTreeMap<String, String>,
    /// Everything before the expected sections.
    given: String,
}

impl Fixture {
    fn text(&self, section: &str) -> &str {
        self.sections.get(section).unwrap_or_else(|| {
            panic!("{}: no `@@ {section}` section", self.name)
        })
    }
}

fn fixtures() -> Vec<Fixture> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vault_block_merge");
    let mut found: Vec<Fixture> = fs::read_dir(root)
        .expect("read fixtures")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "txt"))
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read fixture");
            let mut sections = BTreeMap::new();
            let mut section = None;
            let mut given = String::new();
            for line in text.split_inclusive('\n') {
                if let Some(name) = line.strip_prefix("@@ ") {
                    section = Some(name.trim().to_string());
                    sections.insert(name.trim().to_string(), String::new());
                } else if let Some(name) = &section {
                    sections.get_mut(name).unwrap().push_str(line);
                }
                if section.as_deref().is_none_or(|name| {
                    matches!(name, "base" | "local" | "remote")
                }) {
                    given.push_str(line);
                }
            }
            Fixture {
                name: path.file_stem().unwrap().to_string_lossy().into(),
                path,
                sections,
                given,
            }
        })
        .collect();
    found.sort_by(|left, right| left.name.cmp(&right.name));
    assert!(found.len() > 20, "the fixture directory looks incomplete");
    found
}

fn summary(merged: &BlockMerge) -> String {
    merged
        .set_asides
        .iter()
        .map(|held| {
            let side = match held.from {
                Side::Local => "local",
                Side::Remote => "remote",
            };
            let id = held
                .block_id
                .as_ref()
                .map(|id| format!(" ^{id}"))
                .unwrap_or_default();
            format!(
                "{side} {:?} {:?} {:?}{id}\n",
                held.kind, held.unit, held.title
            )
        })
        .collect()
}

#[test]
fn fixtures_merge_as_written() {
    let update = std::env::var_os("BOB_UPDATE_GOLDENS").is_some();
    let mut wrong = Vec::new();
    for fixture in fixtures() {
        let [base, local, remote] =
            ["base", "local", "remote"].map(|name| fixture.text(name));
        let result = merge(base, local, remote, MergePolicy::default());
        if update {
            let expected = match &result {
                Ok(merged) => format!(
                    "@@ merged\n{}@@ set aside\n{}",
                    merged.text,
                    summary(merged)
                ),
                Err(reason) => format!("@@ refused\n{reason}\n"),
            };
            fs::write(&fixture.path, format!("{}{expected}", fixture.given))
                .expect("update fixture");
            continue;
        }
        let right = match &result {
            Ok(merged) => {
                fixture.sections.get("merged") == Some(&merged.text)
                    && fixture.sections.get("set aside")
                        == Some(&summary(merged))
            }
            Err(reason) => fixture
                .sections
                .get("refused")
                .is_some_and(|expected| reason.contains(expected.trim())),
        };
        if !right {
            wrong.push(format!("{}: {result:#?}", fixture.name));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A merge leaves a note alone that one side had not grouped, so the damage an
/// older Bob did to separate lanes survives it. The next grouping undoes it.
#[test]
fn grouping_repairs_a_merge_with_an_older_engine() {
    let fixture = fixtures()
        .into_iter()
        .find(|fixture| fixture.name == "older_engine_groups_meet_edits")
        .expect("the fixture exists");
    let [base, local, remote] =
        ["base", "local", "remote"].map(|name| fixture.text(name));
    let merged = merge(base, local, remote, MergePolicy::default())
        .expect("the note merges");
    let repaired = task_status_groups::transform(
        &merged.text,
        &Grouping::keep(&task_status_hooks::task_group_classification(
            &SETTINGS,
        )),
    );
    assert_eq!(repaired.warnings, []);
    assert_eq!(repaired.contents, remote);
}

/// Naming the machines the other way round changes labels and nothing else.
#[test]
fn fixtures_do_not_depend_on_which_side_is_local() {
    for fixture in fixtures() {
        let [base, local, remote] =
            ["base", "local", "remote"].map(|name| fixture.text(name));
        for policy in POLICIES {
            let result = merge(base, local, remote, policy);
            let mut swapped = merge(base, remote, local, flipped(policy));
            if let Ok(merged) = &mut swapped {
                for held in &mut merged.set_asides {
                    held.from = held.from.across();
                }
            }
            assert_eq!(result, swapped, "{}", fixture.name);
        }
    }
}

/// With one side unchanged the full merge must reproduce the other side.
#[test]
fn fixtures_reproduce_a_one_sided_change_exactly() {
    for fixture in fixtures() {
        let texts = ["base", "local", "remote"].map(|name| fixture.text(name));
        for from in texts {
            for to in texts {
                for (local, remote) in [(from, to), (to, from), (to, to)] {
                    let merged = match merge(from, local, remote, POLICIES[0]) {
                        Ok(merged) => merged,
                        Err(reason) if is_twin_refusal(&reason) => {
                            assert_eq!(local, remote, "{}", fixture.name);
                            continue;
                        }
                        Err(reason) => panic!("{}: {reason}", fixture.name),
                    };
                    assert_eq!(merged.text, to, "{}", fixture.name);
                    assert_eq!(merged.set_asides, [], "{}", fixture.name);
                }
            }
        }
    }
}

/// Two sides that both changed one of several identical blocks. [`plan`]
/// settles equal versions before it gets here.
fn is_twin_refusal(reason: &str) -> bool {
    reason.starts_with("more than one block could be")
}

fn merged(base: &str, local: &str, remote: &str) -> BlockMerge {
    merge(base, local, remote, MergePolicy::default())
        .unwrap_or_else(|reason| panic!("refused: {reason}"))
}

fn refusal(base: &str, local: &str, remote: &str) -> String {
    match merge(base, local, remote, MergePolicy::default()) {
        Err(reason) => reason,
        Ok(merged) => panic!("expected a refusal, got:\n{}", merged.text),
    }
}

#[test]
fn a_set_aside_names_both_versions_and_the_place() {
    let base = "## Shed\n\n- [ ] #task Oil the hinges ^hinges\n- [ ] #task Sweep ^sweep\n\t- Twice\n";
    let local = base.replace("Oil the hinges", "Oil the door hinges");
    let remote = base.replace("Oil the hinges", "Oil the gate hinges");
    let found = merged(base, &local, &remote);
    assert_eq!(found.text, remote);
    let [held] = found.set_asides.as_slice() else {
        panic!("{found:#?}");
    };
    assert_eq!(held.kind, SetAsideKind::Edit);
    assert_eq!(held.from, Side::Local);
    assert_eq!(held.unit, BlockUnit::Task);
    let line = |text: &str| {
        Some(Excerpt {
            line: 3,
            text: text.to_string(),
        })
    };
    assert_eq!(held.base, line("- [ ] #task Oil the hinges ^hinges"));
    assert_eq!(held.kept, line("- [ ] #task Oil the gate hinges ^hinges"));
    assert_eq!(
        held.proposed,
        line("- [ ] #task Oil the door hinges ^hinges")
    );
    assert_eq!(
        held.anchor,
        Anchor {
            headings: vec!["Shed".to_string()],
            parent: None,
            after: None,
            before: Some("- [ ] #task Sweep ^sweep".to_string()),
        }
    );
}

#[test]
fn a_proposed_deletion_has_no_proposed_text() {
    let base = "- [ ] #task Sweep ^sweep\n\t- Twice\n- [ ] #task Rake ^rake\n";
    let local = "- [ ] #task Rake ^rake\n";
    let remote = base.replace("Twice", "Three times");
    for policy in POLICIES {
        let found = merge(base, local, &remote, policy).expect("merges");
        assert_eq!(found.text, remote, "the changed block stays either way");
        let [held] = found.set_asides.as_slice() else {
            panic!("{found:#?}");
        };
        assert_eq!(
            (held.kind, held.from),
            (SetAsideKind::Deletion, Side::Local)
        );
        assert_eq!(held.proposed, None);
        assert_eq!(
            held.kept.as_ref().map(|kept| kept.text.as_str()),
            Some("- [ ] #task Sweep ^sweep\n\t- Three times")
        );
    }
}

#[test]
fn a_new_heading_does_not_follow_a_task_that_moved_away() {
    let base = "## Beds\n\n- North ^n\n- East ^e\n- South ^s\n";
    let local = format!("{base}\n### Paths\n\n- Gravel ^g\n");
    let remote = "## Beds\n\n- South ^s\n- North ^n\n- East ^e\n";
    for policy in POLICIES {
        let found = merge(base, &local, remote, policy).expect("merges");
        assert_eq!(found.text, format!("{remote}\n### Paths\n\n- Gravel ^g\n"));
        assert_eq!(found.set_asides, []);
    }
}

#[test]
fn a_new_indent_is_a_change_of_its_own() {
    let base = "- Beds\n  - North\n  - South\n";
    let local = "- Beds\n\t- North\n\t- South\n";
    let remote = "- Beds\n  - North side\n  - South\n";
    let expected = "- Beds\n\t- North side\n\t- South\n";
    for policy in POLICIES {
        let found = merge(base, local, remote, policy).expect("merges");
        assert_eq!(found.text, expected);
    }
}

#[test]
fn a_new_link_keeps_its_target_alive() {
    let base = "- [ ] #task Sweep ^sweep\n- [ ] #task Rake ^rake\n";
    let local = "- [ ] #task Rake ^rake\n";
    let remote = "- [ ] #task Sweep ^sweep\n- [ ] #task Rake ^rake\n\t- After [[#^sweep]]\n";
    let found = merged(base, local, remote);
    assert_eq!(found.text, remote);
    assert_eq!(summary(&found), "local Deletion Task \"Sweep\" ^sweep\n");
}

#[test]
fn both_orders_work_so_the_policy_decides() {
    let base = "- [ ] #task Rake ^rake\n";
    let local = "- [ ] #task Rake ^rake\n- [ ] #task L ^l\n";
    let remote = "- [ ] #task Rake ^rake\n- [ ] #task R ^r\n";
    for policy in POLICIES {
        let found = merge(base, local, remote, policy).expect("merges");
        let (first, second) = match policy.insert_first {
            Side::Local => ("L ^l", "R ^r"),
            Side::Remote => ("R ^r", "L ^l"),
        };
        assert_eq!(
            found.text,
            format!(
                "- [ ] #task Rake ^rake\n- [ ] #task {first}\n- [ ] #task {second}\n"
            )
        );
        assert_eq!(found.set_asides, []);
    }
}

#[test]
fn line_endings_are_one_choice_for_the_whole_note() {
    let base = "- [ ] #task A ^a\n\n- [ ] #task B ^b\n";
    let windows = base.replace('\n', "\r\n");
    let remote = base.replace("#task B", "#task Better B");
    assert_eq!(
        merged(base, &windows, &remote).text,
        remote.replace('\n', "\r\n")
    );
    assert_eq!(
        merged(
            &windows,
            &windows.replace("#task A", "#task Another A"),
            &windows.replace("#task B", "#task Better B")
        )
        .text,
        "- [ ] #task Another A ^a\r\n\r\n- [ ] #task Better B ^b\r\n"
    );
}

#[test]
fn a_missing_final_newline_does_not_join_lines() {
    let base = "- [ ] #task A ^a";
    let found = merged(
        base,
        "- [ ] #task A ^a\n- [ ] #task L ^l",
        "- [ ] #task A ^a\n- [ ] #task R ^r\n",
    );
    assert_eq!(
        found.text,
        "- [ ] #task A ^a\n- [ ] #task L ^l\n- [ ] #task R ^r\n"
    );
}

#[test]
fn refuses_text_it_cannot_represent() {
    assert!(refusal("a\n", "a\0\n", "b\n").contains("NUL"));
    let marker = "<<<<<<< local\nfirst\n";
    assert!(
        refusal("a\n\nb\n", &format!("a\n\nb\n\n{marker}"), "z\n\nb\n")
            .contains("merge marker")
    );
}

#[test]
fn refuses_frontmatter_that_would_stop_parsing() {
    let note = |yaml: &str| format!("---\n{yaml}---\n\nText.\n");
    let base = note("status: wip\ntheme: GROW\n");
    let local = note("status: wip\ntheme: \"GROW\n");
    let remote = note("status: done\ntheme: GROW\n");
    assert!(refusal(&base, &local, &remote).contains("valid YAML"));
}

#[test]
fn only_authored_changes_outlive_a_deletion() {
    let base = "- [ ] #task Sweep ^sweep\n- [ ] #task Rake ^rake\n";
    let mirror = "- [ ] #task Sweep ^sweep\n\t- 🧱 **BLOCKS:** [[#^rake]]\n- [ ] #task Rake ^rake\n";
    let found = merged(base, "- [ ] #task Rake ^rake\n", mirror);
    assert_eq!(found.text, "- [ ] #task Rake ^rake\n");
    assert_eq!(found.set_asides, []);
}

#[test]
fn minting_an_id_stands_beside_a_close() {
    let found = merged(
        "- [ ] #task Sweep\n",
        "- [ ] #task Sweep ^sweep\n",
        "- [x] #task Sweep  [completion:: 2026-12-20]\n",
    );
    assert_eq!(
        found.text,
        "- [x] #task Sweep  [completion:: 2026-12-20] ^sweep\n"
    );
    assert_eq!(found.set_asides, []);
}

#[test]
fn a_close_never_meets_a_fresh_agent_request() {
    let found = merged(
        "- [ ] #task Sweep ^sweep\n",
        "- [ ] #task Sweep #agent ^sweep\n",
        "- [x] #task Sweep  [completion:: 2026-12-20] ^sweep\n",
    );
    assert_eq!(
        found.text,
        "- [x] #task Sweep  [completion:: 2026-12-20] ^sweep\n"
    );
    assert_eq!(summary(&found), "local Edit Task \"Sweep\" ^sweep\n");
}

#[test]
fn blocks_moved_into_each_other_are_refused() {
    let base = "- A ^a\n- B ^b\n";
    assert!(refusal(base, "- B ^b\n\t- A ^a\n", "- A ^a\n\t- B ^b\n")
        .contains("into each other"));
}

/// A small garden note the property tests edit from two sides.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Garden {
    status: String,
    prose: Vec<String>,
    tasks: Vec<Chore>,
    /// Tasks under a plain heading, where Bob does no grouping.
    ideas: Vec<Chore>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Chore {
    /// Stable identity for the test, never written to the note.
    key: String,
    id: Option<String>,
    words: Vec<String>,
    symbol: char,
    priority: Option<String>,
    agent: Option<String>,
    notes: Vec<String>,
    kids: Vec<Chore>,
    log: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Seven different tasks in one section.
    Flat,
    /// The same with three identical ones.
    Twins,
    /// Nine different tasks in two sections, some inside others.
    Nested,
}

#[derive(Debug, Clone, Copy)]
struct Step {
    what: u8,
    which: u8,
    to: u8,
}

/// Edits that every shape allows, and those that also change parents.
const FLAT_STEPS: u8 = 16;
const NESTED_STEPS: u8 = 22;

impl Garden {
    fn new(shape: Shape) -> Self {
        let is_twin = |index: usize| shape == Shape::Twins && index > 3;
        let chore = |index: usize| Chore {
            key: format!("bed{index}"),
            id: (index.is_multiple_of(2) && !is_twin(index))
                .then(|| format!("task-{index}")),
            words: if is_twin(index) {
                vec!["Turn".into(), "the".into(), "compost".into()]
            } else {
                vec![
                    format!("Chore{index}"),
                    "in".into(),
                    "the".into(),
                    format!("bed{index}"),
                ]
            },
            symbol: if is_twin(index) {
                ' '
            } else {
                [' ', '*', '?'][index % 3]
            },
            priority: None,
            agent: None,
            notes: (0..if is_twin(index) { 1 } else { index % 3 })
                .map(|note| {
                    let index = if is_twin(index) { 9 } else { index };
                    format!("note {index}{note} of the plan")
                })
                .collect(),
            kids: Vec::new(),
            log: (index == 1)
                .then(|| "- *2026-12-01 08:00* — begun".to_string())
                .into_iter()
                .collect(),
        };
        let (tasks, ideas) = if shape == Shape::Nested {
            let with = |index: usize, kids: Vec<Chore>| Chore {
                kids,
                ..chore(index)
            };
            (
                vec![chore(0), with(1, vec![chore(2), chore(3)]), chore(4)],
                vec![chore(5), with(6, vec![with(7, vec![chore(8)])])],
            )
        } else {
            ((0..7).map(chore).collect(), Vec::new())
        };
        Self {
            status: "wip".into(),
            prose: vec!["Clay holds water.".into(), "Sand warms early.".into()],
            tasks,
            ideas,
        }
    }

    fn size(&self) -> usize {
        [&self.tasks, &self.ideas]
            .into_iter()
            .flatten()
            .map(Chore::size)
            .sum()
    }

    fn at(&mut self, index: usize) -> &mut Chore {
        let tasks: usize = self.tasks.iter().map(Chore::size).sum();
        if index < tasks {
            Chore::at(&mut self.tasks, index)
        } else {
            Chore::at(&mut self.ideas, index - tasks)
        }
    }

    fn take(&mut self, index: usize) -> Chore {
        let tasks: usize = self.tasks.iter().map(Chore::size).sum();
        if index < tasks {
            Chore::take(&mut self.tasks, index)
        } else {
            Chore::take(&mut self.ideas, index - tasks)
        }
    }

    /// Apply one edit. `mark` is a word no other edit writes.
    fn apply(&mut self, step: Step, mark: &str, minute: usize) {
        let to = usize::from(step.to);
        let entry = |text: String| {
            format!("- *2026-12-{:02} 09:{minute:02}* — {text}", 10 + minute)
        };
        match step.what {
            12 => return self.status = mark.to_string(),
            13 => {
                let at = to % self.prose.len();
                return self.prose[at].push_str(&format!(" {mark} too."));
            }
            14 => {
                let at = to % (self.prose.len() + 1);
                return self.prose.insert(at, format!("Loam {mark}."));
            }
            15 | 21 => {
                let chore = Chore {
                    key: mark.to_string(),
                    id: step
                        .which
                        .is_multiple_of(2)
                        .then(|| mark.to_lowercase()),
                    words: vec!["Fetch".into(), mark.to_string()],
                    symbol: ' ',
                    priority: None,
                    agent: None,
                    notes: vec![format!("why {mark}")],
                    kids: Vec::new(),
                    log: Vec::new(),
                };
                if step.what == 21 && self.size() > 0 {
                    let parent = usize::from(step.which) % self.size();
                    return self.at(parent).kids.push(chore);
                }
                return put(&mut self.tasks, to, chore);
            }
            _ if self.size() == 0 => return,
            _ => {}
        }
        let which = usize::from(step.which) % self.size();
        match step.what {
            3 => {
                self.take(which);
                return;
            }
            4 | 16 => {
                let chore = self.take(which);
                return put(&mut self.tasks, to, chore);
            }
            17 | 18 => {
                let chore = self.take(which);
                return put(&mut self.ideas, to, chore);
            }
            19 | 20 => {
                let chore = self.take(which);
                if self.size() == 0 {
                    return self.tasks.push(chore);
                }
                let parent = to % self.size();
                let kids = &mut self.at(parent).kids;
                return put(kids, usize::from(step.which), chore);
            }
            _ => {}
        }
        let chore = self.at(which);
        match step.what {
            0 => {
                // Reworded, but still recognizable.
                chore.words.truncate(4);
                chore.words.push(mark.to_string());
            }
            1 => chore.words[0] = mark.to_string(),
            2 => chore.priority = Some(mark.to_string()),
            5 => chore.notes.push(format!("add {mark}")),
            6 => {
                if let Some(note) = chore.notes.first_mut() {
                    note.push_str(&format!(" {mark}"));
                }
            }
            7 => {
                if !chore.notes.is_empty() {
                    chore.notes.remove(0);
                }
            }
            8 => chore.log.insert(0, entry(format!("did {mark}"))),
            9 => {
                chore.symbol = '/';
                chore.agent = Some(mark.to_string());
                chore.id.get_or_insert_with(|| mark.to_lowercase());
                chore.log.insert(0, entry(format!("🤖 {mark} picked up")));
            }
            10 => chore.symbol = 'x',
            _ => chore.symbol = '*',
        }
    }

    fn write(&self) -> String {
        let mut text = format!(
            "---\nparent: \"[[area]]\"\nstatus: {}\n---\n\n",
            self.status
        );
        for paragraph in &self.prose {
            text.push_str(&format!("{paragraph}\n\n"));
        }
        text.push_str("## Tasks\n\n");
        for chore in &self.tasks {
            chore.write("", &mut text);
        }
        text.push_str("\n## Ideas\n\n");
        for chore in &self.ideas {
            chore.write("", &mut text);
        }
        task_status_groups::transform(
            &text,
            &Grouping::keep(&task_status_hooks::task_group_classification(
                &SETTINGS,
            )),
        )
        .contents
    }

    /// The parent of every task: another task's key, or a section's name.
    fn parents(&self) -> BTreeMap<String, String> {
        fn visit(
            parent: &str,
            chores: &[Chore],
            found: &mut BTreeMap<String, String>,
        ) {
            for chore in chores {
                found.insert(chore.key.clone(), parent.to_string());
                visit(&chore.key, &chore.kids, found);
            }
        }
        let mut found = BTreeMap::new();
        visit("Tasks", &self.tasks, &mut found);
        visit("Ideas", &self.ideas, &mut found);
        found
    }
}

fn put(list: &mut Vec<Chore>, to: usize, chore: Chore) {
    list.insert(to % (list.len() + 1), chore);
}

impl Chore {
    fn size(&self) -> usize {
        1 + self.kids.iter().map(Self::size).sum::<usize>()
    }

    /// The task at a position in reading order.
    fn at(chores: &mut [Self], mut index: usize) -> &mut Self {
        for chore in chores {
            let size = chore.size();
            if index == 0 {
                return chore;
            }
            if index < size {
                return Self::at(&mut chore.kids, index - 1);
            }
            index -= size;
        }
        unreachable!("the index is below the size");
    }

    fn take(chores: &mut Vec<Self>, mut index: usize) -> Self {
        for at in 0..chores.len() {
            let size = chores[at].size();
            if index == 0 {
                return chores.remove(at);
            }
            if index < size {
                return Self::take(&mut chores[at].kids, index - 1);
            }
            index -= size;
        }
        unreachable!("the index is below the size");
    }

    fn write(&self, indent: &str, text: &mut String) {
        text.push_str(&format!(
            "{indent}- [{}] #task {}",
            self.symbol,
            self.words.join(" ")
        ));
        if let Some(agent) = &self.agent {
            text.push_str(&format!(" [[agents/2026/{agent}|🤖 {agent}]]"));
        }
        if let Some(priority) = &self.priority {
            text.push_str(&format!(" [priority:: {priority}]"));
        }
        text.push_str(" [created::2026-12-01]");
        if self.symbol == 'x' {
            text.push_str("  [completion:: 2026-12-20]");
        }
        if let Some(id) = &self.id {
            text.push_str(&format!(" ^{id}"));
        }
        text.push('\n');
        for note in &self.notes {
            text.push_str(&format!("{indent}\t- {note}\n"));
        }
        for kid in &self.kids {
            kid.write(&format!("{indent}\t"), text);
        }
        if !self.log.is_empty() {
            text.push_str(&format!("{indent}\t- 🛠️ **WORK LOG**\n"));
        }
        for entry in &self.log {
            text.push_str(&format!("{indent}\t\t{entry}\n"));
        }
    }
}

fn steps(kinds: u8) -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(
        (0..kinds, any::<u8>(), any::<u8>())
            .prop_map(|(what, which, to)| Step { what, which, to }),
        0..6,
    )
}

fn edited(base: &Garden, steps: &[Step], side: &str) -> Garden {
    let mut garden = base.clone();
    for (index, step) in steps.iter().enumerate() {
        let minute = index * 2 + usize::from(side == "R");
        garden.apply(*step, &format!("{side}mark{index}"), minute);
    }
    garden
}

/// The unique words a side wrote, with how often each appears.
fn marks(text: &str) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.to_lowercase().contains("mark") {
            *found.entry(word.to_string()).or_insert(0) += 1;
        }
    }
    found
}

fn task_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| line.contains("#task"))
        .filter_map(|line| line.rsplit_once(" ^"))
        .map(|(_, id)| id.trim().to_string())
        .collect()
}

/// Check a merge using nothing but the texts and the edits behind them.
fn check_nothing_vanished(
    base: &Garden,
    local: &Garden,
    remote: &Garden,
    policy: MergePolicy,
    may_refuse: bool,
) -> Result<Option<BlockMerge>, TestCaseError> {
    let texts = [base, local, remote].map(Garden::write);
    let result = merge(&texts[0], &texts[1], &texts[2], policy);
    let swapped = merge(&texts[0], &texts[2], &texts[1], flipped(policy));
    prop_assert_eq!(
        result.as_ref().map(|merged| &merged.text),
        swapped.as_ref().map(|merged| &merged.text)
    );
    let merged = match result {
        Ok(merged) => merged,
        Err(_) if may_refuse => return Ok(None),
        Err(reason) => {
            return Err(TestCaseError::fail(format!("refused: {reason}")));
        }
    };
    let held: String = merged
        .set_asides
        .iter()
        .flat_map(|held| [&held.proposed, &held.kept, &held.base])
        .flatten()
        .map(|excerpt| format!("{}\n", excerpt.text))
        .collect();

    let now = marks(&merged.text);
    let aside = marks(&held);
    let sides = [marks(&texts[1]), marks(&texts[2])];
    for side in &sides {
        for (mark, count) in side {
            let kept = now.get(mark).copied().unwrap_or(0);
            prop_assert!(
                kept == *count || aside.contains_key(mark),
                "{mark} was written {count} times and kept {kept} times:\n{}",
                merged.text
            );
            prop_assert!(kept <= *count, "{mark} was repeated");
        }
    }

    let ids = task_ids(&merged.text);
    let distinct: BTreeSet<&String> = ids.iter().collect();
    prop_assert_eq!(distinct.len(), ids.len(), "repeated ID");
    let known = [&texts[0], &texts[1], &texts[2]].map(|text| task_ids(text));
    for id in known[1].iter().chain(&known[2]) {
        let removed = known[0].contains(id)
            && !(known[1].contains(id) && known[2].contains(id));
        prop_assert!(
            removed || ids.contains(id) || held.contains(&format!("^{id}")),
            "^{id} vanished"
        );
    }

    Ok(Some(merged))
}

/// Every task that nobody deleted is there once. A deletion that was set
/// aside leaves its task in place.
fn check_task_count(
    [base, local, remote]: [&Garden; 3],
    merged: &BlockMerge,
) -> Result<(), TestCaseError> {
    let [before, ours, theirs] = [base, local, remote].map(Garden::parents);
    let expected = ours
        .keys()
        .chain(theirs.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&key| {
            !before.contains_key(key)
                || (ours.contains_key(key) && theirs.contains_key(key))
        })
        .count();
    let undone = merged
        .set_asides
        .iter()
        .filter(|held| {
            held.kind == SetAsideKind::Deletion && held.unit == BlockUnit::Task
        })
        .count();
    prop_assert_eq!(
        merged.text.matches("#task").count(),
        expected + undone,
        "wrong number of tasks:\n{}",
        merged.text
    );
    Ok(())
}

/// Read parents back from the text alone, naming each task by its unique word.
fn written_parents(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut section = String::new();
    let mut above: Vec<(usize, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("## ") {
            section = name.to_string();
            above.clear();
        }
        let Some((_, words)) = line.split_once("#task ") else {
            continue;
        };
        let depth = line.len() - line.trim_start().len();
        let key = words
            .split_whitespace()
            .find(|word| word.starts_with("bed"))
            .or_else(|| words.split_whitespace().nth(1))
            .unwrap_or_default();
        above.retain(|(other, _)| *other < depth);
        let parent = above.last().map_or(&section, |(_, key)| key).clone();
        found.push((key.to_string(), parent));
        above.push((depth, key.to_string()));
    }
    found
}

/// Where one side left a plain list alone, the other side's order stands.
fn check_order(
    [base, local, remote]: [&Garden; 3],
    merged: &BlockMerge,
    written: &[(String, String)],
) -> Result<(), TestCaseError> {
    let order = |garden: &Garden| -> Vec<String> {
        garden.ideas.iter().map(|chore| chore.key.clone()).collect()
    };
    let expected = if order(local) == order(base) {
        order(remote)
    } else if order(remote) == order(base) {
        order(local)
    } else {
        return Ok(());
    };
    if merged.set_asides.is_empty() {
        let found: Vec<String> = written
            .iter()
            .filter(|(_, parent)| parent == "Ideas")
            .map(|(key, _)| key.clone())
            .collect();
        prop_assert_eq!(found, expected, "wrong order:\n{}", merged.text);
    }
    Ok(())
}

/// Tasks different enough to follow by name: each is where the side that
/// moved it put it, and only a recorded disagreement may say otherwise.
fn check_places(
    [base, local, remote]: [&Garden; 3],
    policy: MergePolicy,
    merged: &BlockMerge,
) -> Result<(), TestCaseError> {
    let [before, ours, theirs] = [base, local, remote].map(Garden::parents);
    let written = written_parents(&merged.text);
    check_order([base, local, remote], merged, &written)?;
    let named = |kinds: &[SetAsideKind], key: &str| {
        merged.set_asides.iter().any(|held| {
            kinds.contains(&held.kind)
                && [&held.kept, &held.proposed].into_iter().flatten().any(
                    |excerpt| excerpt.text.split_whitespace().any(|w| w == key),
                )
        })
    };
    let every = before.keys().chain(ours.keys()).chain(theirs.keys());
    for key in every.collect::<BTreeSet<_>>() {
        let places: Vec<&String> = written
            .iter()
            .filter(|(found, _)| found == key)
            .map(|(_, parent)| parent)
            .collect();
        let was = before.get(key);
        let sides = match policy.prefer {
            Side::Local => [ours.get(key), theirs.get(key)],
            Side::Remote => [theirs.get(key), ours.get(key)],
        };
        let allowed: Vec<&String> = match (was, sides) {
            (Some(_), [None, None]) => vec![],
            (Some(_), [Some(kept), None] | [None, Some(kept)]) => {
                if places.is_empty() {
                    continue;
                }
                prop_assert!(
                    named(&[SetAsideKind::Deletion], key),
                    "{key} came back unannounced:\n{}",
                    merged.text
                );
                vec![kept]
            }
            (None, [Some(place), None] | [None, Some(place)]) => vec![place],
            (Some(was), [Some(first), Some(second)]) => {
                if first == second || second == was {
                    vec![first]
                } else if first == was {
                    vec![second]
                } else {
                    prop_assert!(
                        named(&[SetAsideKind::Move, SetAsideKind::Edit], key),
                        "{key} moved twice unannounced:\n{}",
                        merged.text
                    );
                    vec![first]
                }
            }
            (None, _) => unreachable!("each side names its own additions"),
        };
        prop_assert!(
            places.len() == usize::from(!allowed.is_empty())
                && places.iter().all(|place| allowed.contains(place)),
            "{key} is under {places:?}, expected {allowed:?}:\n{}",
            merged.text
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    #[test]
    fn every_edit_is_kept_or_set_aside(
        local in steps(FLAT_STEPS),
        remote in steps(FLAT_STEPS),
        policy in 0_usize..4,
    ) {
        let base = Garden::new(Shape::Flat);
        let local = edited(&base, &local, "L");
        let remote = edited(&base, &remote, "R");
        let policy = POLICIES[policy];
        let merged =
            check_nothing_vanished(&base, &local, &remote, policy, false)?;
        if let Some(merged) = merged {
            let gardens = [&base, &local, &remote];
            check_task_count(gardens, &merged)?;
            check_places(gardens, policy, &merged)?;
        }
    }

    #[test]
    fn identical_tasks_are_merged_safely_or_refused(
        local in steps(FLAT_STEPS),
        remote in steps(FLAT_STEPS),
        policy in 0_usize..4,
    ) {
        let base = Garden::new(Shape::Twins);
        let local = edited(&base, &local, "L");
        let remote = edited(&base, &remote, "R");
        let policy = POLICIES[policy];
        let merged =
            check_nothing_vanished(&base, &local, &remote, policy, true)?;
        if let Some(merged) = merged {
            let gardens = [&base, &local, &remote];
            check_task_count(gardens, &merged)?;
        }
    }

    #[test]
    fn nested_tasks_follow_the_side_that_moved_them(
        local in steps(NESTED_STEPS),
        remote in steps(NESTED_STEPS),
        policy in 0_usize..4,
    ) {
        let base = Garden::new(Shape::Nested);
        let local = edited(&base, &local, "L");
        let remote = edited(&base, &remote, "R");
        let policy = POLICIES[policy];
        let merged =
            check_nothing_vanished(&base, &local, &remote, policy, true)?;
        if let Some(merged) = merged {
            let gardens = [&base, &local, &remote];
            check_places(gardens, policy, &merged)?;
        }
    }

    #[test]
    fn one_side_alone_comes_back_byte_for_byte(
        steps in steps(NESTED_STEPS),
        shape in prop::sample::select(
            vec![Shape::Flat, Shape::Twins, Shape::Nested]
        ),
    ) {
        let twins = shape == Shape::Twins;
        let base = Garden::new(shape);
        let side = edited(&base, &steps, "L").write();
        let base = base.write();
        for (local, remote) in
            [(&side, &base), (&base, &side), (&side, &side)]
        {
            let found = match merge(&base, local, remote, POLICIES[0]) {
                Err(reason)
                    if twins && local == remote && is_twin_refusal(&reason) =>
                {
                    continue;
                }
                found => found.map_err(TestCaseError::fail)?,
            };
            prop_assert_eq!(&found.text, &side);
            prop_assert_eq!(found.set_asides, Vec::new());
        }
    }
}

#[test]
fn plan_skips_the_work_when_one_side_is_unchanged() {
    let plan = |base, local, remote| {
        plan(&MergeInput {
            base,
            local,
            remote,
            policy: MergePolicy::default(),
            settings: &SETTINGS,
        })
    };
    let whole = |text: &str| {
        MergeOutcome::Merged(BlockMerge {
            text: text.to_string(),
            set_asides: Vec::new(),
        })
    };
    // Even text the planner cannot read passes through untouched.
    assert_eq!(plan("a\0", "a\0", "b"), whole("b"));
    assert_eq!(plan("a\0", "b", "a\0"), whole("b"));
    assert_eq!(plan("a", "b\0", "b\0"), whole("b\0"));
    assert!(matches!(plan("a", "b\0", "c"), MergeOutcome::Refused(_)));
}
