//! Dependency edges to and from a new project's task rows: the planner
//! writes them through the ordinary writers, with the same guards and
//! effects. These tests drive the planner directly, because `bob capture`
//! still refuses such drafts at its public gate.

use super::draft_forward::{
    edges_for_mask, fixture, graph_is_cyclic, plan, plan_request, staged_map,
    test_env, Fixture,
};
use super::note_stamp_gate::request;
use super::*;

use std::collections::{BTreeMap, BTreeSet};

const HOME: &str = concat!(
    "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
    "- [ ] #task Buy milk [created::2026-12-01] ^milk\n",
    "- [ ] #task Call bank [created::2026-12-01] ^bank\n",
    "- [ ] #task Book hotel [created::2026-12-01] ^hotel\n",
    "  - Ask for a quiet room ^quiet-room\n",
);

/// The shared draft fixture plus an area with three tasks. A new note's
/// `created:` line carries the process's UTC offset, which other tests pin
/// while this one runs, so pin it before comparing two plans.
fn project_fixture() -> Fixture {
    crate::native::env::pin_tz_utc0_for_test();
    let fixture = fixture();
    std::fs::write(fixture.vault.join("home.md"), HOME).expect("home note");
    fixture
}

fn stage(fixture: &Fixture, draft: &str) -> BTreeMap<String, String> {
    let batch = plan(fixture, draft)
        .unwrap_or_else(|error| panic!("{draft}\nmust plan: {error:?}"));
    staged_map(&batch, fixture)
}

/// Every file under the vault.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path.clone(), std::fs::read(&path).expect("file"));
        }
    }
    found
}

/// The tasks each task of a note waits on, read back from its fields.
fn waits_on(note: &str) -> BTreeMap<String, BTreeSet<String>> {
    fn field(line: &str, key: &str) -> Option<String> {
        let start = line.find(&format!("[{key}:: "))? + key.len() + 5;
        let end = start + line[start..].find(']')?;
        Some(line[start..end].to_string())
    }
    note.lines()
        .filter(|line| line.contains("#task"))
        .filter_map(|line| {
            let own = line.rsplit_once(" ^")?.1.to_string();
            let deps = field(line, "dependsOn")
                .map(|deps| {
                    deps.split(',')
                        .map(|dep| {
                            let dep = dep.trim();
                            dep.rsplit_once("__")
                                .map_or(dep, |(_, block_id)| block_id)
                                .to_string()
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some((own, deps))
        })
        .collect()
}

/// The staged line of the task whose block ID is `id`.
fn task<'a>(note: &'a str, id: &str) -> &'a str {
    note.lines()
        .find(|line| line.ends_with(&format!(" ^{id}")))
        .unwrap_or_else(|| panic!("no ^{id} in\n{note}"))
}

/// A task's line and the child lines Bob keeps under it.
fn task_block(note: &str, id: &str) -> Vec<String> {
    let start = note
        .lines()
        .position(|line| line.ends_with(&format!(" ^{id}")))
        .unwrap_or_else(|| panic!("no ^{id} in\n{note}"));
    let mut lines = note.lines().skip(start);
    lines
        .next()
        .into_iter()
        .chain(lines.take_while(|line| line.starts_with(['\t', ' '])))
        .map(str::to_string)
        .collect()
}

/// `(dependent, new task, prerequisites with their draft item)` for every
/// dependency write one item reports.
type Reported = (String, bool, Vec<(String, Option<usize>)>);

fn reported(item: &PlannedCaptureItem) -> Vec<Reported> {
    item.result
        .dependency_updates
        .iter()
        .map(|update| {
            let prerequisites = update
                .prerequisites
                .iter()
                .map(|prerequisite| {
                    (prerequisite.block_id.clone(), prerequisite.draft_item)
                })
                .collect();
            (
                update.dependent_block_id.clone().unwrap_or_default(),
                update.new_task,
                prerequisites,
            )
        })
        .collect()
}

/// Where the three oracle tasks live, as `(title, id, locator)`.
struct Oracle {
    tasks: [(&'static str, &'static str, &'static str); 3],
    draft: fn(&[String; 3]) -> String,
    /// The staged notes that hold the tasks.
    notes: &'static [&'static str],
}

impl Oracle {
    /// Write each `(dependent, prerequisite)` edge on the dependent when
    /// `on_dependent` says so and on the prerequisite otherwise.
    fn spell(
        &self,
        edges: &[(usize, usize)],
        on_dependent: fn(usize, usize) -> bool,
        name: impl Fn(usize) -> String,
    ) -> String {
        let mut lines =
            self.tasks.map(|(title, id, _)| format!("{title} ^{id}"));
        for &(dependent, prerequisite) in edges {
            let (owner, sigil, target) =
                if on_dependent(dependent, prerequisite) {
                    (dependent, '&', prerequisite)
                } else {
                    (prerequisite, '*', dependent)
                };
            lines[owner].push_str(&format!(" {sigil}{}", name(target)));
        }
        (self.draft)(&lines)
    }

    /// Check all 64 directed graphs over the three tasks. Drafts must
    /// stage the bytes of the same graph spelled with typed locators,
    /// unless `splits_order` says that spelling writes in another order.
    fn check(&self, splits_order: fn(&str, &[(usize, usize)]) -> bool) {
        let anchor = |target: usize| format!("^{}", self.tasks[target].1);
        let locator = |target: usize| {
            format!("{}:{}", self.tasks[target].2, self.tasks[target].1)
        };
        let (mut acyclic, mut cyclic) = (0, 0);
        for mask in 0..64u8 {
            let edges = edges_for_mask(mask);
            let spellings = [
                ("all &", self.spell(&edges, |_, _| true, anchor)),
                ("all *", self.spell(&edges, |_, _| false, anchor)),
                ("later task", self.spell(&edges, |d, p| d > p, anchor)),
            ];
            if graph_is_cyclic(&edges) {
                cyclic += 1;
                // Only the vault graph can see a cycle of typed locators.
                let typed = self.spell(&edges, |d, p| d > p, locator);
                for (name, draft) in spellings.iter().chain([&("typed", typed)])
                {
                    let fixture = project_fixture();
                    let before = files(&fixture.vault);
                    let error =
                        plan(&fixture, draft).err().unwrap_or_else(|| {
                            panic!("cycle ({name}) must refuse\n{draft}")
                        });
                    assert!(
                        error.message.contains("task dependency cycle"),
                        "({name}) {error:?}\n{draft}"
                    );
                    if *name != "typed" {
                        assert_eq!(
                            error.code.as_deref(),
                            Some("local_dependency_cycle"),
                            "({name})\n{draft}"
                        );
                    }
                    assert_eq!(before, files(&fixture.vault), "{draft}");
                }
                continue;
            }
            acyclic += 1;
            let mut expected: BTreeMap<String, BTreeSet<String>> = self
                .tasks
                .iter()
                .map(|(_, id, _)| (id.to_string(), BTreeSet::new()))
                .collect();
            for &(dependent, prerequisite) in &edges {
                expected
                    .get_mut(self.tasks[dependent].1)
                    .expect("task")
                    .insert(self.tasks[prerequisite].1.to_string());
            }
            let edges_of = |staged: &BTreeMap<String, String>| {
                let mut found: BTreeMap<_, _> = self
                    .notes
                    .iter()
                    .flat_map(|note| waits_on(&staged[*note]))
                    .collect();
                assert!(
                    found.remove("prj").is_none_or(|deps| deps.is_empty()),
                    "a project never takes its row's edge"
                );
                found
            };
            let typed = self.spell(&edges, |d, p| d > p, locator);
            let control = stage(&project_fixture(), &typed);
            assert_eq!(edges_of(&control), expected, "{typed}");
            for (name, draft) in &spellings {
                let staged = stage(&project_fixture(), draft);
                if splits_order(name, &edges) {
                    assert_eq!(edges_of(&staged), expected, "{draft}");
                } else {
                    assert_eq!(staged, control, "({name})\n{draft}\n{typed}");
                }
            }
        }
        assert_eq!((acyclic, cyclic), (25, 39));
    }
}

#[test]
fn three_rows_of_one_project_match_typed_locators() {
    // The whole note is staged before any row edge is written, so no
    // spelling changes the write order.
    Oracle {
        tasks: [
            ("Alpha", "a", "home_trip"),
            ("Beta", "b", "home_trip"),
            ("Gamma", "c", "home_trip"),
        ],
        draft: |[alpha, beta, gamma]| {
            format!("Plan trip @home^trip@\n- {alpha}\n- {beta}\n- {gamma}")
        },
        notes: &["home_trip.md"],
    }
    .check(|_, _| false);
}

#[test]
fn rows_and_items_across_a_draft_match_typed_locators() {
    // Forward and backward edges between a row, an ordinary task, and
    // another project's row. As between ordinary items, all-`*` writes a
    // task's later prerequisite first when it also has an earlier one.
    Oracle {
        tasks: [
            ("Alpha", "a", "home_trip"),
            ("Beta", "b", "bob"),
            ("Gamma", "c", "home_move"),
        ],
        draft: |[alpha, beta, gamma]| {
            format!(
                "Plan trip @home^trip@\n- {alpha}\n\n@bob\n- {beta}\n\nMove out @home^move@\n- {gamma}"
            )
        },
        notes: &["home_trip.md", "bob.md", "home_move.md"],
    }
    .check(|name, edges| {
        name == "all *"
            && edges.contains(&(1, 0))
            && edges.contains(&(1, 2))
    });
}

#[test]
fn sibling_chain_names_only_the_rows_it_links() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Book flight\n- Pack bags &-\n- Leave &-\n- Buy snacks",
    )
    .expect("plan chain");
    assert_eq!(
        batch.graph_builds, 0,
        "a newborn chain reads no vault graph"
    );
    let staged = staged_map(&batch, &fixture);
    let trip = &staged["home_trip.md"];
    assert_eq!(
        task_block(trip, "pack-bags"),
        [
            "- [?] #task Pack bags [created_at:: 2026-12-21T10:00] [created::2026-12-21] [id:: home_trip__pack-bags] [dependsOn:: home_trip__book-flight] ^pack-bags",
            "\t- ⛓️ **DEPENDS ON:** [[#^book-flight]]",
            "\t- 🧱 **BLOCKS:** [[#^leave]]",
        ]
    );
    assert!(task(trip, "book-flight").starts_with("- [ ] "), "{trip}");
    assert!(task(trip, "leave").starts_with("- [?] "), "{trip}");
    let unrelated = trip
        .lines()
        .find(|line| line.contains("Buy snacks"))
        .expect("unrelated row");
    assert!(
        !unrelated.contains('^') && !unrelated.contains("[id::"),
        "{unrelated}"
    );
    // New tasks are already as fresh as their birth stamp says.
    assert!(!trip.contains("[fresh::"), "{trip}");

    // One result, still about the project's own task.
    let [item] = batch.items.as_slice() else {
        panic!("one item in, one result out");
    };
    assert_eq!(item.result.block_id.as_deref(), Some("prj"));
    assert!(item.result.task_line.ends_with("Plan trip #hide ^prj"));
    assert_eq!(
        reported(item),
        [
            (
                "pack-bags".to_string(),
                true,
                vec![("book-flight".to_string(), Some(0))]
            ),
            (
                "leave".to_string(),
                true,
                vec![("pack-bags".to_string(), Some(0))]
            ),
        ]
    );
}

#[test]
fn an_earlier_item_waits_on_several_later_rows() {
    let draft = "Call agent @bob &^flight &^visa\n\nPlan trip @home^trip@\n- Flight ^flight\n- Visa ^visa";
    let fixture = project_fixture();
    let batch = plan(&fixture, draft).expect("plan fan-in");
    assert_eq!(batch.graph_builds, 0);
    assert_eq!(
        reported(&batch.items[0]),
        [
            (
                "call-agent".to_string(),
                false,
                vec![("flight".to_string(), Some(1))]
            ),
            (
                "call-agent".to_string(),
                false,
                vec![("visa".to_string(), Some(1))]
            ),
        ],
        "each edge belongs to the item that typed it"
    );
    assert!(reported(&batch.items[1]).is_empty());
    assert_eq!(
        staged_map(&batch, &fixture),
        stage(
            &project_fixture(),
            "Call agent @bob^call-agent\n\nPlan trip @home^trip@\n- Flight ^flight *bob:call-agent\n- Visa ^visa *bob:call-agent",
        )
    );
}

#[test]
fn vault_tasks_react_to_a_row_as_to_any_new_task() {
    let modifiers = "&home:milk *home:bank";
    let row_fixture = project_fixture();
    let row = plan(
        &row_fixture,
        &format!("Plan trip @home^trip@\n- Book ^book {modifiers} &^pack\n- Pack ^pack"),
    )
    .expect("plan row");
    let item_fixture = project_fixture();
    let item = plan(&item_fixture, &format!("Book @bob^book {modifiers}"))
        .expect("plan item");
    assert_eq!(row.graph_builds, item.graph_builds, "no extra vault pass");
    let row_home = staged_map(&row, &row_fixture)["home.md"].clone();
    let item_home = staged_map(&item, &item_fixture)["home.md"]
        .replace("bob#^book", "home_trip#^book")
        .replace("bob__book", "home_trip__book");
    for id in ["milk", "bank", "hotel"] {
        assert_eq!(task_block(&row_home, id), task_block(&item_home, id));
    }
    assert!(task(&row_home, "bank").contains("[fresh:: 2026-12-21]"));
    let trip = staged_map(&row, &row_fixture)["home_trip.md"].clone();
    assert!(!trip.contains("[fresh::"), "{trip}");
    assert_eq!(
        task_block(&trip, "book")[1..],
        [
            "\t- ⛓️ **DEPENDS ON:** [[home#^milk]] • [[#^pack]]",
            "\t- 🧱 **BLOCKS:** [[home#^bank]]",
        ]
    );
}

#[test]
fn minted_ids_avoid_every_id_the_note_will_hold() {
    // Moved and carried IDs, `^prj`, a later row's, and a later item's.
    let staged = stage(
        &project_fixture(),
        concat!(
            "Plan trip @home^trip@\n- Hotel\n- Quiet room &-\n- Prj &-\n",
            "- Pack &-\n- Go &-\n- ^hotel\n- Bags ^pack\n\n",
            "Leave @home_trip^go",
        ),
    );
    let trip = &staged["home_trip.md"];
    for id in ["hotel-2", "quiet-room-2", "prj-2", "pack-2", "go-2"] {
        task(trip, id);
    }
    let mut ids: Vec<&str> = trip
        .lines()
        .filter_map(|line| line.rsplit_once(" ^"))
        .map(|(_, id)| id)
        .collect();
    ids.sort_unstable();
    let count = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), count, "{trip}");
}

#[test]
fn rows_get_ids_and_edges_when_mirrors_are_off() {
    let fixture = project_fixture();
    std::fs::write(
        &fixture.config,
        "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\ndependencies:\n  blocks_lines: false\n",
    )
    .expect("config");
    let staged =
        stage(&fixture, "Plan trip @home^trip@\n- Book\n- Pack &-\n- Rest");
    let trip = &staged["home_trip.md"];
    assert_eq!(task_block(trip, "book").len(), 1, "{trip}");
    assert_eq!(
        task_block(trip, "pack")[1..],
        ["\t- ⛓️ **DEPENDS ON:** [[#^book]]"]
    );
    assert!(!trip.contains("BLOCKS:"), "{trip}");
}

#[test]
fn a_project_still_cannot_wait_on_a_row_inside_it() {
    let fixture = project_fixture();
    std::fs::write(
        fixture.vault.join("launch.md"),
        "---\ntype: \"[[project]]\"\nparent: \"[[home]]\"\n---\n\n- [ ] #task #prj Launch #hide ^prj\n",
    )
    .expect("parent project");
    let before = files(&fixture.vault);
    for (draft, message) in [
        (
            "Pack @launch^pack@\n- Bags *launch:prj",
            "^bags lives inside a sub-project of this project; a project cannot wait on its own tasks",
        ),
        (
            "Pack @launch^pack@\n- Bags *launch_pack:prj",
            "^bags lives in the same project note (inside this project); a project cannot wait on its own tasks",
        ),
    ] {
        let error = plan(&fixture, draft).err().expect("guard refuses");
        assert!(error.message.contains(message), "{draft}\n{error:?}");
        assert_eq!(before, files(&fixture.vault));
    }
}

#[test]
fn a_draft_edge_ignores_a_vault_note_with_the_same_name() {
    let fixture = project_fixture();
    std::fs::create_dir_all(fixture.vault.join("old")).expect("folder");
    let twin = "- [ ] #task #prj Old trip ^prj\n- [ ] #task Old book ^book\n";
    std::fs::write(fixture.vault.join("old/home_trip.md"), twin)
        .expect("twin note");
    // Backward to the project and to a row, forward to a row, and inside.
    let staged = stage(
        &fixture,
        concat!(
            "Early @bob &^book\n\n",
            "Plan trip @home^trip@\n- Book ^book\n- Pack &-\n\n",
            "Call @bob &-\n\nPay @bob &^book",
        ),
    );
    assert!(!staged.contains_key("old/home_trip.md"), "twin untouched");
    let trip = &staged["home_trip.md"];
    assert!(task(trip, "prj").contains("[id:: "), "{trip}");
    assert_eq!(
        waits_on(&staged["bob.md"]),
        BTreeMap::from([
            ("early".to_string(), BTreeSet::from(["book".to_string()])),
            ("call".to_string(), BTreeSet::from(["prj".to_string()])),
            ("pay".to_string(), BTreeSet::from(["book".to_string()])),
        ])
    );
    let blocks = &task_block(trip, "book")[1];
    for dependent in ["early", "pay", "pack"] {
        assert!(blocks.contains(&format!("#^{dependent}]]")), "{blocks}");
    }
}

#[test]
fn an_edge_follows_a_draft_task_the_project_moves_in() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Buy lamp @home^lamp\n\nPlan trip @home^trip@\n- ^lamp\n- Pack &^lamp\n\nLater @bob &^lamp",
    )
    .expect("plan move");
    let staged = staged_map(&batch, &fixture);
    let trip = &staged["home_trip.md"];
    assert!(!staged["home.md"].contains("^lamp"));
    assert_eq!(
        task_block(trip, "lamp")[1..],
        ["\t- 🧱 **BLOCKS:** [[#^pack]] • [[bob#^later]]"]
    );
    let on_lamp = vec![("lamp".to_string(), Some(0))];
    assert_eq!(
        reported(&batch.items[1]),
        [("pack".to_string(), true, on_lamp.clone())]
    );
    assert_eq!(
        reported(&batch.items[2]),
        [("later".to_string(), true, on_lamp)]
    );
}

#[test]
fn answered_move_picks_do_not_shift_a_rows_edges() {
    let fixture = project_fixture();
    let mut request = request(
        &fixture.vault,
        "Plan trip @home^trip@\n- ^^\n- Book\n- Pack &-\n\nCall @bob &^pay\n\nMove @home^move@\n- Pay ^pay",
    );
    request.move_in = Some(super::super::move_choice::MoveInPicks::Tokens(
        ["1", "2"]
            .map(|row| super::super::move_choice::MoveInPick {
                sigil: '^',
                selector: row.to_string(),
                is_number: true,
            })
            .to_vec(),
    ));
    let batch = plan_request(&fixture, &request).expect("plan picks");
    let staged = staged_map(&batch, &fixture);
    let trip = waits_on(&staged["home_trip.md"]);
    assert_eq!(trip["pack"], BTreeSet::from(["book".to_string()]));
    assert_eq!(trip.len(), 5, "two moved, two new, and ^prj: {trip:?}");
    assert_eq!(
        waits_on(&staged["bob.md"])["call"],
        BTreeSet::from(["pay".to_string()])
    );
}

#[test]
fn a_typed_cycle_between_new_tasks_is_refused() {
    for draft in [
        "@bob\n- A ^a\n- B ^b &bob:a *bob:a",
        "@bob\n- A ^a\n- B ^b &^a *bob:a",
        "Plan trip @home^trip@\n- A ^a\n- B ^b &^a *home_trip:a",
        "Plan trip @home^trip@\n- A ^a &home:milk *home:milk",
    ] {
        let fixture = project_fixture();
        let before = files(&fixture.vault);
        let error = plan(&fixture, draft).err().expect("cycle refuses");
        assert!(
            error.message.contains("task dependency cycle"),
            "{draft}\n{error:?}"
        );
        assert_eq!(before, files(&fixture.vault));
    }
}

#[test]
fn a_forward_edge_unlinks_the_row_it_blocks() {
    let fixture = project_fixture();
    let batch = plan(
        &fixture,
        "Plan trip @home^trip@\n- Flight :flight &^call\n- Visa :visa\n\nCall bank @bob^call",
    )
    .expect("plan linked row");
    let staged = staged_map(&batch, &fixture);
    let day = &staged["day.md"];
    assert!(day.contains("[[home_trip#^visa]]"), "{day}");
    assert!(!day.contains("[[home_trip#^flight]]"), "{day}");
    let consumed: Vec<&str> = batch.items[0]
        .result
        .consumed_links
        .iter()
        .map(|link| link.block_id.as_str())
        .collect();
    assert_eq!(consumed, ["flight"], "reported on the item that typed it");
    assert!(batch.items[1].result.consumed_links.is_empty());
}

/// `task_blocks` names both ends of an edge, whichever end is typed first
/// and whether the tasks are items or a project's rows.
#[test]
fn an_edge_reports_both_tasks_it_touches() {
    for draft in [
        "@bob\n- Implement ^impl\n- Ship ^ship &^impl",
        "@bob\n- Ship ^ship &^impl\n- Implement ^impl",
        "Plan trip @home^trip@\n- Ship ^ship &^impl\n- Implement ^impl",
        "Plan trip @home^trip@\n- Ship ^ship &^impl\n\nImplement @bob^impl",
        "Ship @bob^ship &^impl\n\nPlan trip @home^trip@\n- Implement ^impl",
    ] {
        let batch = plan(&project_fixture(), draft).expect("plan edge");
        let roles = |id: &str| {
            let mut blocks = batch
                .task_blocks
                .iter()
                .filter(|block| block.block_id.as_deref() == Some(id));
            let block = blocks.next().unwrap_or_else(|| {
                panic!("^{id} missing for\n{draft}\n{:?}", batch.task_blocks)
            });
            assert!(blocks.next().is_none(), "^{id} twice for\n{draft}");
            assert!(
                block.lines[0].text.ends_with(&format!(" ^{id}")),
                "{block:?}"
            );
            block.roles.clone()
        };
        assert!(
            roles("ship").contains(&TaskBlockRole::Dependency),
            "{draft}"
        );
        assert!(
            roles("impl").contains(&TaskBlockRole::DependencyTarget),
            "{draft}"
        );
    }
}

/// Touches a new project, its parent's catalog, a sibling task in the
/// parent, another note, and the day.
const WIDE_DRAFT: &str = "Plan trip @home^trip@\n- Book :book *home:bank\n- Pack &- &^call\n\nCall @bob^call";

fn no_litter(vault: &Path) {
    let litter: Vec<PathBuf> = files(vault)
        .into_keys()
        .filter(|path| path.to_string_lossy().contains("bob-capture"))
        .collect();
    assert!(litter.is_empty(), "{litter:?}");
}

#[test]
fn a_commit_writes_every_staged_note() {
    let fixture = project_fixture();
    let mut batch = plan(&fixture, WIDE_DRAFT).expect("plan");
    let staged = staged_map(&batch, &fixture);
    assert_eq!(
        staged.keys().collect::<Vec<_>>(),
        ["bob.md", "day.md", "home.md", "home_trip.md"]
    );
    let _env = test_env(&fixture);
    commit_capture_batch(&mut batch, &fixture.vault).expect("commit");
    for (note, text) in &staged {
        let written = std::fs::read_to_string(fixture.vault.join(note))
            .expect("written note");
        assert_eq!(&written, text, "{note}");
    }
    no_litter(&fixture.vault);
}

#[test]
fn a_failed_write_restores_the_catalog_the_day_and_every_task() {
    for failing in ["bob.md", "day.md", "home.md", "home_trip.md"] {
        let fixture = project_fixture();
        let before = files(&fixture.vault);
        let mut batch = plan(&fixture, WIDE_DRAFT).expect("plan");
        let _env = test_env(&fixture);
        RENAME_FAIL_TARGET.with(|target| {
            *target.borrow_mut() = Some(fixture.vault.join(failing));
        });
        let result = commit_capture_batch(&mut batch, &fixture.vault);
        RENAME_FAIL_TARGET.with(|target| *target.borrow_mut() = None);
        assert!(result.is_err(), "{failing} must fail to write");
        assert_eq!(before, files(&fixture.vault), "{failing}");
        no_litter(&fixture.vault);
    }
}
