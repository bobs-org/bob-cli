//! Align planner: items, defaults, ops, and a round trip through the real
//! `bob albums update` planner.

use std::{fs, path::Path};

use chrono::NaiveDate;
use serde_json::Value as JsonValue;
use tempfile::TempDir;

use super::{align_album, Action, AlignPlan, ItemKind};
use crate::native::{
    albums::{
        grouping::GroupingRecord,
        parse_album_declaration,
        prose_binding::SectionHeading,
        registry::AlbumRegistry,
        report::schema_fingerprint,
        update::{
            plan::plan_update,
            protocol::{Envelope, Op},
        },
    },
    notebooks::snapshot::VaultSnapshot,
    prose::{post_outline, PostOutline},
    records::{schema::FieldKind, IndexedFieldValue},
};

/// The prose contract, so a `prose.set` scaffolds nothing.
const CONTRACT: &str = "    status:\n      values: {seed: Seed, to_write: To write, placed: Placed, later: Later, cut: Cut}\n    role:\n      values: {anchor: Anchor, fold: Fold}\n    host: {values: link}\n    placement: {}\n    order: {values: number}\n";

/// An album bound to `post`, its section choices given as YAML lines under
/// `values:`, and its `prose.sections` entries as YAML lines.
fn album(values: &str, sections: &str) -> String {
    let sections = if sections.is_empty() {
        String::new()
    } else {
        format!("  sections:\n{sections}")
    };
    format!(
        "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nprose:\n  note: \"[[post]]\"\n{sections}record:\n  noun: zettel\n  fields:\n{CONTRACT}    section:\n      values:\n{values}---\n"
    )
}

/// A prose note. Its first body line is line 5.
fn note(body: &str) -> String {
    format!("---\ntype: \"[[prose]]\"\n---\n\n{body}")
}

fn align(album: &str, post: &PostOutline) -> AlignPlan {
    align_with(album, &[], post)
}

fn align_with(
    album: &str,
    records: &[GroupingRecord],
    post: &PostOutline,
) -> AlignPlan {
    let declaration =
        parse_album_declaration(Path::new("z.md"), album).expect("album");
    assert!(
        declaration.prose.as_ref().is_some_and(|block| block.valid),
        "{:?}",
        declaration.findings
    );
    align_album(&declaration, records, post).expect("bound")
}

fn record(stem: &str, section: &str) -> GroupingRecord {
    GroupingRecord {
        path: format!("z/{stem}.md"),
        stem: stem.to_owned(),
        title: stem.to_owned(),
        created: None,
        fields: vec![(
            "section".to_owned(),
            IndexedFieldValue::Scalar(section.to_owned()),
        )],
    }
}

/// `(id, kind, default action)` for every item.
fn items(plan: &AlignPlan) -> Vec<(String, &'static str, String)> {
    plan.items
        .iter()
        .map(|item| (item.id.clone(), item.kind.as_str(), item.action().name()))
        .collect()
}

fn item<'a>(plan: &'a AlignPlan, id: &str) -> &'a super::AlignItem {
    plan.items
        .iter()
        .find(|item| item.id == id)
        .unwrap_or_else(|| panic!("no item {id} in {:?}", items(plan)))
}

fn line(post: &PostOutline, words: &str) -> usize {
    post.headings
        .iter()
        .find(|heading| heading.text.ends_with(words))
        .unwrap_or_else(|| panic!("no heading {words:?}"))
        .line
}

fn default_ops(plan: &AlignPlan) -> Vec<Op> {
    plan.resolve(&plan.defaults()).ops
}

fn add(label: &str, parent: Option<&str>, position: usize) -> Op {
    add_described(label, parent, position, None)
}

fn add_described(
    label: &str,
    parent: Option<&str>,
    position: usize,
    description: Option<&str>,
) -> Op {
    Op::ChoiceAdd {
        field: "section".to_owned(),
        label: label.to_owned(),
        emoji: None,
        description: Some(description.map(str::to_owned)),
        parent: parent.map(str::to_owned),
        position: Some(position),
        rules: None,
        restore_value: None,
    }
}

fn prose_set(sections: &[(&str, &str)]) -> Op {
    Op::ProseSet {
        note: Some("[[post]]".to_owned()),
        section_field: None,
        sections: Some(
            sections
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        ),
        restore_absent: None,
    }
}

const SECTIONS: &str = "        intro: 🪝 Intro\n        what: 🧱 What is it?\n        parts: 🧩 The Parts\n        memory: {label: 🧠 Memory, parent: parts}\n        close: 🏁 Conclusion\n";

#[test]
fn unclaimed_headings_at_album_depth_are_added_and_deeper_ones_skipped() {
    let album = album(SECTIONS, "    intro: preamble\n");
    let post = post_outline(&note(
        "Opening.\n\n## 1. What is it?\n\n## 2. Why *now*?\n\n> [!summary] The timing.\n\n## 3. The Parts\n\n### 3.1 Memory\n\n### 3.2 Gates\n\n#### 3.2.1 Gate kinds\n\n## 4. Conclusion\n",
    ));
    let plan = align(&album, &post);
    let (why, gates, kinds) = (
        line(&post, "Why *now*?"),
        line(&post, "Gates"),
        line(&post, "Gate kinds"),
    );
    assert_eq!(
        items(&plan),
        [
            (format!("h{why}"), "heading", "add".to_owned()),
            (format!("h{gates}"), "heading", "add".to_owned()),
            (format!("h{kinds}"), "deep_heading", "skip".to_owned()),
        ]
    );
    assert_eq!((plan.pending, plan.order_drift), (2, false));
    assert!(plan.disclosures.is_empty(), "{:?}", plan.disclosures);

    let why_item = item(&plan, &format!("h{why}"));
    assert_eq!(why_item.key.as_deref(), Some("why_now"));
    assert_eq!(why_item.parent, None);
    assert_eq!((why_item.depth, why_item.position), (Some(0), Some(2)));
    assert_eq!(why_item.description.as_deref(), Some("The timing."));
    let kinds_item = item(&plan, &format!("h{kinds}"));
    // A skipped deep heading still says where it would sit: under the
    // section its parent heading becomes.
    assert_eq!(kinds_item.parent.as_deref(), Some("gates"));
    assert_eq!((kinds_item.depth, kinds_item.position), (Some(2), None));
    assert_eq!(
        kinds_item
            .actions
            .iter()
            .map(Action::name)
            .collect::<Vec<_>>(),
        ["skip", "add"]
    );

    // Positions count in declared order and land among the siblings the
    // headings say: Why now? before The Parts, Gates after Memory.
    assert_eq!(
        default_ops(&plan),
        [
            add_described("Why now?", None, 2, Some("The timing.")),
            add("Gates", Some("parts"), 5),
        ]
    );

    let rows = plan
        .unmatched
        .iter()
        .map(|row| {
            (
                row.line,
                row.level,
                row.parent.as_deref(),
                row.depth,
                row.action.name(),
                row.item.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            (why, 2, None, 0, "add".to_owned(), Some(format!("h{why}"))),
            (
                gates,
                3,
                Some("parts"),
                1,
                "add".to_owned(),
                Some(format!("h{gates}"))
            ),
            (
                kinds,
                4,
                Some("gates"),
                2,
                "skip".to_owned(),
                Some(format!("h{kinds}"))
            ),
        ]
    );
}

#[test]
fn a_post_only_heading_nests_under_a_post_only_parent() {
    let album = album(
        "        what: What is it?\n        detail: {label: Detail, parent: what}\n        close: Conclusion\n",
        "",
    );
    let post = post_outline(&note(
        "## What is it?\n\n### Detail\n\n## New part\n\n### Its piece\n\n### Another piece\n\n## Conclusion\n",
    ));
    let plan = align(&album, &post);
    assert_eq!(plan.pending, 3);
    let piece = item(&plan, &format!("h{}", line(&post, "Its piece")));
    assert_eq!(piece.parent.as_deref(), Some("new_part"));
    assert_eq!((piece.depth, piece.position), (Some(1), Some(0)));
    assert_eq!(
        default_ops(&plan),
        [
            add("New part", None, 2),
            add("Its piece", Some("new_part"), 3),
            add("Another piece", Some("new_part"), 4),
        ]
    );

    // Skipping the parent lifts its children to the nearest kept section's
    // level: here, the top.
    let mut chosen = plan.defaults();
    chosen.actions[0] = Action::Skip;
    assert_eq!(
        plan.resolve(&chosen).ops,
        [add("Its piece", None, 2), add("Another piece", None, 3)]
    );
}

#[test]
fn duplicates_and_ambiguity_are_disclosed_never_placed_twice() {
    let album = album(
        "        memory: Memory\n        recall: Recall\n        what: What is it?\n",
        "    recall: Memory\n",
    );
    let post = post_outline(&note(
        "## Memory\n\n## Extra\n\n## What is it?\n\n## Extra\n\n## Memory\n",
    ));
    let plan = align(&album, &post);
    let codes = plan
        .disclosures
        .iter()
        .map(|disclosure| (disclosure.code, disclosure.line))
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [
            ("ambiguous_mapping", Some(5)),
            ("duplicate_heading", Some(11)),
            ("duplicate_heading", Some(13)),
        ]
    );
    // Only the first Extra is offered; the second is the duplicate.
    assert_eq!(
        items(&plan),
        [("h7".to_owned(), "heading", "add".to_owned())]
    );
    assert_eq!(
        plan.unmatched
            .iter()
            .map(|row| (row.line, row.action.name(), row.item.clone()))
            .collect::<Vec<_>>(),
        [
            (7, "add".to_owned(), Some("h7".to_owned())),
            (11, "skip".to_owned(), None),
        ]
    );
}

#[test]
fn a_lone_heading_and_choice_in_one_slot_pair_as_a_rename() {
    let values = "        intro: 🪝 Intro\n        what: 🧱 What is it?\n        future: 🔮 Future Work\n        close: 🏁 Conclusion\n";
    let album = album(values, "    intro: preamble\n");
    let post = post_outline(&note(
        "Opening.\n\n## What is it?\n\n## Plans ahead\n\n## Conclusion\n",
    ));
    let plan = align(&album, &post);
    assert_eq!(
        items(&plan),
        [("p:future".to_owned(), "rename_pair", "relabel".to_owned())]
    );
    let pair = item(&plan, "p:future");
    assert_eq!(
        pair.actions.iter().map(Action::name).collect::<Vec<_>>(),
        ["relabel", "map", "split"]
    );
    assert_eq!(plan.pending, 1);
    let mut set = std::collections::HashMap::new();
    set.insert("label".to_owned(), JsonValue::from("Plans ahead"));
    set.insert("emoji".to_owned(), JsonValue::from("🔮"));
    assert_eq!(
        default_ops(&plan),
        [Op::ChoiceSet {
            field: "section".to_owned(),
            value: "future".to_owned(),
            set,
        }]
    );
    let row = &plan.unmatched[0];
    assert_eq!(
        (
            row.action.name(),
            row.item.as_deref(),
            row.parent.as_deref()
        ),
        ("relabel".to_owned(), Some("p:future"), None)
    );

    // Map keeps the label and points the choice at the heading; split adds
    // the heading beside the choice.
    let chosen = plan
        .choose(&[("p:future".to_owned(), "map".to_owned())], &[])
        .expect("map");
    assert_eq!(
        plan.resolve(&chosen).ops,
        [prose_set(&[
            ("intro", "preamble"),
            ("future", "Plans ahead")
        ])]
    );
    let chosen = plan
        .choose(&[("p:future".to_owned(), "split".to_owned())], &[])
        .expect("split");
    assert_eq!(plan.resolve(&chosen).ops, [add("Plans ahead", None, 3)]);

    // Two headings in that slot are not a rename.
    let post = post_outline(&note(
        "Opening.\n\n## What is it?\n\n## Plans ahead\n\n## Another idea\n\n## Conclusion\n",
    ));
    let plan = align(&album, &post);
    assert_eq!(
        items(&plan),
        [
            ("h9".to_owned(), "heading", "add".to_owned()),
            ("h11".to_owned(), "heading", "add".to_owned()),
            ("c:future".to_owned(), "album_only", "leave".to_owned()),
        ]
    );
    let future = item(&plan, "c:future");
    assert_eq!(future.insert_line, Some(13));
    assert_eq!(
        future.actions.iter().map(Action::name).collect::<Vec<_>>(),
        ["leave", "remove"]
    );
    assert_eq!(
        item(&plan, "h9")
            .actions
            .iter()
            .map(Action::name)
            .collect::<Vec<_>>(),
        ["add", "skip", "map:c:future", "relabel:c:future"]
    );
}

#[test]
fn album_only_choices_offer_preamble_and_remove_only_when_safe() {
    let album = album(
        "        hook: 🪝 Hook\n        parts: 🧩 Parts\n        memory: {label: 🧠 Memory, parent: parts}\n        close: 🏁 Conclusion\n",
        "",
    );
    let post = post_outline(&note("Opening.\n\n## Memory\n\n## Conclusion\n"));
    let plan = align_with(&album, &[record("one", "hook")], &post);
    let actions = |id: &str| {
        item(&plan, id)
            .actions
            .iter()
            .map(Action::name)
            .collect::<Vec<_>>()
    };
    // Hook has a record, Parts a child: neither can be removed.
    assert_eq!(actions("c:hook"), ["leave", "preamble"]);
    assert_eq!(actions("c:parts"), ["leave", "preamble"]);
    assert_eq!(item(&plan, "c:hook").insert_line, Some(7));
    assert_eq!(plan.pending, 0);
    assert!(default_ops(&plan).is_empty());
    // The heading-less umbrella keeps Memory under it: no drift.
    assert!(!plan.order_drift);

    let chosen = plan
        .choose(&[("c:hook".to_owned(), "preamble".to_owned())], &[])
        .expect("preamble");
    assert_eq!(
        plan.resolve(&chosen).ops,
        [prose_set(&[("hook", "preamble")])]
    );
}

#[test]
fn stale_and_redundant_exceptions_are_cleaned() {
    let values = "        intro: 🪝 Intro\n        what: 🧱 What is it?\n        future: 🔮 Future\n        close: 🏁 Conclusion\n";
    let album = album(
        values,
        "    intro: preamble\n    what: Old words\n    future: Gone\n    close: Conclusion\n",
    );
    let post =
        post_outline(&note("Opening.\n\n## What is it?\n\n## Conclusion\n"));
    let plan = align(&album, &post);
    assert_eq!(
        items(&plan),
        [
            ("c:future".to_owned(), "album_only", "leave".to_owned()),
            ("x:what".to_owned(), "exception", "clean".to_owned()),
            ("x:future".to_owned(), "exception", "clean".to_owned()),
            ("x:close".to_owned(), "exception", "clean".to_owned()),
        ]
    );
    assert_eq!(plan.pending, 3);
    // Cleaning What's stale entry is what matches its heading, so the
    // heading is no new section.
    let what = item(&plan, "x:what");
    assert_eq!(what.heading, Some(0));
    assert!(what.summary.contains("matches line 7"), "{}", what.summary);
    let row = &plan.unmatched[0];
    assert_eq!(
        (row.line, row.action.name(), row.item.as_deref()),
        (7, "clean".to_owned(), Some("x:what"))
    );
    assert_eq!(default_ops(&plan), [prose_set(&[("intro", "preamble")])]);

    // An entry another item replaces is not also cleaned.
    let chosen = plan
        .choose(
            &[
                ("c:future".to_owned(), "remove".to_owned()),
                ("x:close".to_owned(), "leave".to_owned()),
            ],
            &[],
        )
        .expect("remove");
    assert_eq!(
        plan.resolve(&chosen).ops,
        [
            Op::ChoiceRemove {
                field: "section".to_owned(),
                value: "future".to_owned(),
            },
            prose_set(&[("intro", "preamble"), ("close", "Conclusion")]),
        ]
    );
}

#[test]
fn a_taken_key_can_only_be_skipped_or_pointed_elsewhere() {
    let album = album("        memory: 🧠 Recall\n        spare: Spare\n", "");
    let post = post_outline(&note("## Recall\n\n### Memory\n\n## Other\n"));
    let plan = align(&album, &post);
    let memory = item(&plan, "h7");
    assert_eq!(memory.kind, ItemKind::KeyCollision);
    assert_eq!(memory.key, None);
    assert_eq!(
        memory.actions.iter().map(Action::name).collect::<Vec<_>>(),
        ["skip", "map:c:spare", "relabel:c:spare"]
    );
    assert!(memory.summary.contains("\"memory\""), "{}", memory.summary);
    assert_eq!(plan.pending, 1);
}

#[test]
fn a_fresh_album_adds_its_top_level_headings_in_order() {
    let album = album("        draft: 📝 Draft\n", "");
    let post = post_outline(&note(
        "Opening.\n\n## Alpha\n\n### Alpha one\n\n## Beta\n",
    ));
    let plan = align(&album, &post);
    assert_eq!(
        items(&plan),
        [
            ("h7".to_owned(), "heading", "add".to_owned()),
            ("h9".to_owned(), "deep_heading", "skip".to_owned()),
            ("h11".to_owned(), "heading", "add".to_owned()),
            ("c:draft".to_owned(), "album_only", "leave".to_owned()),
        ]
    );
    assert_eq!(
        item(&plan, "c:draft")
            .actions
            .iter()
            .map(Action::name)
            .collect::<Vec<_>>(),
        ["leave", "preamble", "remove"]
    );
    assert_eq!(
        default_ops(&plan),
        [add("Alpha", None, 1), add("Beta", None, 2)]
    );
}

/// The `sase_blog_contents` shape: every section has its heading.
const BLOG: &str = "        intro: \"🪝 Intro\"\n        what: \"🧱 What is SASE?\"\n        how_i_use_sase: \"🔍 How I use SASE\"\n        abstractions: \"🧩 SASE's Abstractions\"\n        macros: {label: \"📜 Prompt language (macros)\", parent: abstractions}\n        memory: {label: \"🧠 Memory\", parent: abstractions}\n        turn: {label: \"🔁 Turn, Session, Clan, Tribe\", parent: abstractions}\n        not_ready: \"🛑 Why SASE is still NOT ready?\"\n        future: \"🔮 Future Work\"\n        close: \"🏁 Conclusion\"\n";

const BLOG_POST: &str = "Opening.\n\n## 1. What is SASE?\n## 2. How I use SASE\n## 3. SASE's Abstractions\n### 3.1 Prompt language (macros)\n### 3.2 Memory\n### 3.3 Turn < Session < Clan < Tribe\n## 4. Why SASE is still NOT ready?\n## 5. Future work\n## 6. Conclusion\n";

#[test]
fn a_fully_matched_album_has_nothing_to_align() {
    let album = album(BLOG, "    intro: preamble\n");
    let post = post_outline(&note(BLOG_POST));
    let plan = align(&album, &post);
    assert!(items(&plan).is_empty(), "{:?}", items(&plan));
    assert_eq!((plan.pending, plan.order_drift), (0, false));
    assert!(plan.unmatched.is_empty());
    assert!(default_ops(&plan).is_empty());

    // A section written but not planned is added between its neighbors.
    let post = post_outline(&note(&BLOG_POST.replace(
        "## 6. Conclusion",
        "## 6. What's left for Software Engineers?\n## 7. Conclusion",
    )));
    let plan = align(&album, &post);
    assert_eq!(plan.pending, 1);
    assert_eq!(
        default_ops(&plan),
        [add("What's left for Software Engineers?", None, 9)]
    );
    assert_eq!(item(&plan, "h15").position, Some(6));
}

#[test]
fn drift_is_one_opt_in_item_that_reorders_and_renests() {
    let album = album(
        "        intro: 🪝 Intro\n        close: 🏁 Conclusion\n        what: 🧱 What is it?\n        memory: 🧠 Memory\n",
        "    intro: preamble\n",
    );
    let post = post_outline(&note(
        "Opening.\n\n## What is it?\n### Memory\n## Conclusion\n",
    ));
    let plan = align(&album, &post);
    assert_eq!(
        items(&plan),
        [("s:structure".to_owned(), "structure", "skip".to_owned())]
    );
    assert_eq!((plan.pending, plan.order_drift), (0, true));
    let summary = &item(&plan, "s:structure").summary;
    assert!(
        summary.contains("“🧠 Memory” under “🧱 What is it?”")
            && summary.contains("“🧱 What is it?” in heading order"),
        "{summary}"
    );
    assert!(default_ops(&plan).is_empty());

    let chosen = plan
        .choose(&[("s:structure".to_owned(), "reorder".to_owned())], &[])
        .expect("reorder");
    let mut set = std::collections::HashMap::new();
    set.insert("parent".to_owned(), JsonValue::from("what"));
    assert_eq!(
        plan.resolve(&chosen).ops,
        [
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "memory".to_owned(),
                set,
            },
            Op::ChoiceMove {
                field: "section".to_owned(),
                value: "what".to_owned(),
                position: 1,
            },
        ]
    );
}

#[test]
fn chosen_actions_are_checked() {
    let values = "        what: What is it?\n        spare: Spare\n        close: Conclusion\n";
    let album = album(values, "");
    let post = post_outline(&note(
        "## What is it?\n\n## One\n\n## Two\n\n## Conclusion\n",
    ));
    let plan = align(&album, &post);
    let refuse = |actions: &[(&str, &str)], describe: &[(&str, &str)]| {
        let pairs = |list: &[(&str, &str)]| {
            list.iter()
                .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
                .collect::<Vec<_>>()
        };
        plan.choose(&pairs(actions), &pairs(describe))
            .expect_err("refused")
            .code
    };
    assert_eq!(refuse(&[("h99", "add")], &[]), "align_action_unknown");
    assert_eq!(refuse(&[("h7", "reorder")], &[]), "align_action_unknown");
    assert_eq!(
        refuse(&[], &[("c:spare", "Words.")]),
        "align_action_unknown"
    );
    assert_eq!(
        refuse(&[("h7", "map:c:spare"), ("h9", "relabel:c:spare")], &[]),
        "align_action_conflict"
    );
    assert_eq!(
        refuse(&[("h7", "map:c:spare"), ("c:spare", "remove")], &[]),
        "align_action_conflict"
    );

    let chosen = plan
        .choose(
            &[
                ("h7".to_owned(), "relabel:c:spare".to_owned()),
                ("h9".to_owned(), "add".to_owned()),
            ],
            &[("h9".to_owned(), "Second of two.".to_owned())],
        )
        .expect("chosen");
    let mut set = std::collections::HashMap::new();
    set.insert("label".to_owned(), JsonValue::from("One"));
    set.insert("emoji".to_owned(), JsonValue::from(""));
    assert_eq!(
        plan.resolve(&chosen).ops,
        [
            Op::ChoiceSet {
                field: "section".to_owned(),
                value: "spare".to_owned(),
                set,
            },
            add_described("Two", None, 2, Some("Second of two.")),
        ]
    );
}

/// A vault holding the album at `z.md` and its note at `post.md`.
struct Vault(TempDir);

impl Vault {
    fn new(album: &str, post: &str) -> Self {
        let vault = Self(tempfile::tempdir().expect("temporary vault"));
        vault.write("blog.md", "---\ntype: \"[[area]]\"\n---\n");
        vault.write("post.md", post);
        vault.write("z.md", album);
        fs::create_dir_all(vault.0.path().join("z")).expect("records");
        vault
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.0.path().join(path), text).expect("write");
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.path().join(path)).expect("read")
    }

    fn align(&self) -> AlignPlan {
        align(&self.read("z.md"), &post_outline(&self.read("post.md")))
    }

    /// Plan one envelope the way `bob albums update` does, and keep it.
    fn apply(&self, ops: Vec<Op>) {
        let vault = self.0.path();
        let snapshot = VaultSnapshot::load(vault);
        let registry = AlbumRegistry::from_snapshot(vault, &snapshot);
        let album = &registry
            .albums
            .iter()
            .find(|entry| entry.declaration.path == "z.md")
            .expect("album entry")
            .declaration;
        let envelope = Envelope {
            expect: schema_fingerprint(
                album.record_type.as_ref().expect("schema"),
                album.plural.as_deref(),
                &album.walk_by_selection(),
                &album.tracks,
                album.prose.as_ref(),
            ),
            restorations: vec![None; ops.len()],
            ops,
        };
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).expect("today");
        let plan =
            plan_update(vault, &snapshot, &registry, "z", &envelope, today)
                .unwrap_or_else(|error| panic!("{error} {:?}", error.hint));
        self.write("z.md", &plan.after);
    }
}

#[test]
fn applied_defaults_align_once_and_never_touch_the_note() {
    let post = note(
        "Opening.\n\n## 1. What is it?\n\n## 2. Why now?\n\n> [!summary] The timing.\n\n## 3. The Parts\n\n### 3.1 Memory\n\n### 3.2 Gates\n\n#### 3.2.1 Gate kinds\n\n## 4. Plans ahead\n\n## 5. Conclusion\n",
    );
    let values = "        intro: 🪝 Intro\n        what: 🧱 What is it?\n        parts: 🧩 The Parts\n        memory: {label: 🧠 Memory, parent: parts}\n        future: 🔮 Future Work\n        close: 🏁 Conclusion\n";
    let vault = Vault::new(
        &album(values, "    intro: preamble\n    close: Conclusion\n"),
        &post,
    );
    let before = vault.align();
    assert_eq!(before.pending, 4, "{:?}", items(&before));
    vault.apply(default_ops(&before));

    let after = vault.align();
    assert_eq!(
        items(&after),
        [("h19".to_owned(), "deep_heading", "skip".to_owned())]
    );
    assert_eq!((after.pending, after.order_drift), (0, false));
    assert!(default_ops(&after).is_empty());
    assert_eq!(vault.read("post.md"), post);
    let declaration =
        parse_album_declaration(Path::new("z.md"), &vault.read("z.md"))
            .expect("album");
    let block = declaration.prose.as_ref().expect("bound");
    assert_eq!(
        block.sections,
        [("intro".to_owned(), SectionHeading::Preamble)]
    );
    let field = declaration
        .record_type
        .as_ref()
        .and_then(|record_type| record_type.field("section"))
        .expect("section field");
    let FieldKind::Choices(choices) = &field.kind else {
        panic!("section choices");
    };
    let choices = choices
        .iter()
        .map(|choice| {
            (
                choice.value.as_str(),
                choice.label.as_str(),
                choice.parent.as_deref(),
                choice.description.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        choices,
        [
            ("intro", "🪝 Intro", None, None),
            ("what", "🧱 What is it?", None, None),
            ("why_now", "Why now?", None, Some("The timing.")),
            ("parts", "🧩 The Parts", None, None),
            ("memory", "🧠 Memory", Some("parts"), None),
            ("gates", "Gates", Some("parts"), None),
            ("future", "🔮 Plans ahead", None, None),
            ("close", "🏁 Conclusion", None, None),
        ]
    );
}

#[test]
fn applied_reorder_leaves_no_drift() {
    let post = note(
        "Opening.\n\n## What is it?\n### Memory\n## Parts\n### Gates\n## Conclusion\n",
    );
    let vault = Vault::new(
        &album(
            "        intro: 🪝 Intro\n        close: 🏁 Conclusion\n        gates: {label: 🚦 Gates, parent: what}\n        parts: 🧩 Parts\n        what: 🧱 What is it?\n        memory: {label: 🧠 Memory, parent: parts}\n",
            "    intro: preamble\n",
        ),
        &post,
    );
    let before = vault.align();
    assert!(before.order_drift);
    let chosen = before
        .choose(&[("s:structure".to_owned(), "reorder".to_owned())], &[])
        .expect("reorder");
    vault.apply(before.resolve(&chosen).ops);

    let after = vault.align();
    assert_eq!(items(&after), []);
    assert!(!after.order_drift);
    assert_eq!(vault.read("post.md"), post);
}
