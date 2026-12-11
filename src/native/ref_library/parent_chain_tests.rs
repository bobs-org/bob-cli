//! `parent_chain` over a synthetic vault: depth, walk-through notes,
//! empty chains, closed projects, archived tasks, path links, cycles, the
//! JSON field position, and `-P` staying direct-parent.
use std::ffi::OsStr;
use std::path::Path;

use super::super::row::{ParentChainEntry, ParentChainKind};
use super::super::{build_index, filter_list, select, LibraryConfig, RefIndex};
use crate::native::env::TestEnvGuard;
use ParentChainKind::{Area, Project};

const AREA: &str = "type: \"[[area]]\"";
const PROJECT: &str = "type: \"[[project]]\"";

fn note(vault: &Path, path: &str, frontmatter: &[&str]) {
    let full = vault.join(path);
    std::fs::create_dir_all(full.parent().expect("note parent"))
        .expect("create note directory");
    let body = if frontmatter.is_empty() {
        "# Note\n".to_string()
    } else {
        format!("---\n{}\n---\n# Note\n", frontmatter.join("\n"))
    };
    std::fs::write(full, body).expect("write note");
}

/// A ref note under `ref/papers/` with `parent_line` as its whole
/// frontmatter `parent:` line (or no parent when `None`).
fn ref_note(vault: &Path, stem: &str, parent_line: Option<&str>) {
    let mut frontmatter = vec!["type: \"[[ref]]\"", "ref_type: papers"];
    if let Some(line) = parent_line {
        frontmatter.push(line);
    }
    note(vault, &format!("ref/papers/{stem}.md"), &frontmatter);
}

/// `dev` (area) ← `sase` (project) ← `sase_blog` (project), plus the
/// `sase_ref` collection under `sase`.
fn base_vault() -> tempfile::TempDir {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "dev.md", &[AREA]);
    note(root, "sase.md", &[PROJECT, "parent: \"[[dev]]\""]);
    note(root, "sase_blog.md", &[PROJECT, "parent: \"[[sase]]\""]);
    note(
        root,
        "sase_ref.md",
        &["type: \"[[ref]]\"", "parent: \"[[sase]]\""],
    );
    vault
}

fn index(vault: &Path) -> RefIndex {
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(OsStr::new("2026-12-11 12:00:00")),
    )]);
    build_index(&LibraryConfig::for_ref_dir(
        vault.to_path_buf(),
        vault.join("ref"),
    ))
    .expect("build index")
}

fn chain(index: &RefIndex, stem: &str) -> Vec<(String, ParentChainKind, bool)> {
    let path = format!("ref/papers/{stem}.md");
    index
        .row_by_path(&path)
        .unwrap_or_else(|| panic!("missing row {path}"))
        .parent_chain
        .iter()
        .map(|entry| (entry.route.clone(), entry.kind, entry.closed))
        .collect()
}

fn open(route: &str, kind: ParentChainKind) -> (String, ParentChainKind, bool) {
    (route.to_string(), kind, false)
}

#[test]
fn sub_project_walks_nearest_first_to_the_area() {
    let vault = base_vault();
    ref_note(vault.path(), "blog", Some("parent: \"[[sase_blog]]\""));
    ref_note(vault.path(), "bare", Some("parent: sase_blog"));
    let index = index(vault.path());
    let expected = vec![
        open("sase_blog", Project),
        open("sase", Project),
        open("dev", Area),
    ];
    assert_eq!(chain(&index, "blog"), expected);
    assert_eq!(chain(&index, "bare"), expected);
}

#[test]
fn root_project_mid_chain_is_emitted_and_the_walk_continues() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "dev.md", &[AREA]);
    note(
        root,
        "sase.md",
        &[PROJECT, "root: true", "parent: \"[[dev]]\""],
    );
    note(root, "sase_blog.md", &[PROJECT, "parent: \"[[sase]]\""]);
    ref_note(root, "blog", Some("parent: \"[[sase_blog]]\""));
    let index = index(root);
    assert_eq!(
        chain(&index, "blog"),
        vec![
            open("sase_blog", Project),
            open("sase", Project),
            open("dev", Area),
        ]
    );
}

#[test]
fn ref_collection_is_walked_through_but_not_emitted() {
    let vault = base_vault();
    ref_note(vault.path(), "agent", Some("parent: \"[[sase_ref]]\""));
    let index = index(vault.path());
    assert_eq!(
        chain(&index, "agent"),
        vec![open("sase", Project), open("dev", Area)]
    );
}

#[test]
fn parent_reaching_no_home_is_empty() {
    let vault = base_vault();
    let root = vault.path();
    note(root, "ref.md", &[]);
    note(
        root,
        "zorg_ref.md",
        &["type: \"[[ref]]\"", "parent: \"[[ref]]\""],
    );
    note(
        root,
        "obsidian_ref.md",
        &["type: \"[[ref]]\"", "parent: \"[[zorg_ref]]\""],
    );
    ref_note(root, "legacy", Some("parent: \"[[obsidian_ref]]\""));
    let index = index(root);
    assert_eq!(chain(&index, "legacy"), Vec::new());
    assert_eq!(
        index
            .row_by_path("ref/papers/legacy.md")
            .and_then(|row| row.parent.as_deref()),
        Some("obsidian_ref")
    );
}

#[test]
fn missing_unresolvable_and_ambiguous_parents_are_empty() {
    let vault = base_vault();
    let root = vault.path();
    note(root, "work/notes.md", &[PROJECT]);
    note(root, "home/notes.md", &[PROJECT]);
    ref_note(root, "orphan", None);
    ref_note(root, "dangling", Some("parent: \"[[no_such_note]]\""));
    ref_note(root, "ambiguous", Some("parent: \"[[notes]]\""));
    let index = index(root);
    for stem in ["orphan", "dangling", "ambiguous"] {
        assert_eq!(chain(&index, stem), Vec::new(), "{stem}");
    }
}

#[test]
fn inbox_area_is_emitted_as_an_area() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "gtd.md", &[AREA]);
    note(root, "inbox.md", &[AREA, "parent: \"[[gtd]]\""]);
    ref_note(root, "triage", Some("parent: \"[[inbox]]\""));
    let index = index(root);
    assert_eq!(
        chain(&index, "triage"),
        vec![open("inbox", Area), open("gtd", Area)]
    );
}

#[test]
fn closed_projects_carry_closed_and_areas_never_do() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "dev.md", &[AREA, "status: done"]);
    note(
        root,
        "old.md",
        &[PROJECT, "status: done", "parent: \"[[dev]]\""],
    );
    note(
        root,
        "dropped.md",
        &[PROJECT, "status: \"canceled\"", "parent: \"[[old]]\""],
    );
    note(
        root,
        "paused.md",
        &[PROJECT, "status: waiting", "parent: \"[[dev]]\""],
    );
    ref_note(root, "finished", Some("parent: \"[[dropped]]\""));
    ref_note(root, "waiting", Some("parent: \"[[paused]]\""));
    let index = index(root);
    assert_eq!(
        chain(&index, "finished"),
        vec![
            ("dropped".to_string(), Project, true),
            ("old".to_string(), Project, true),
            open("dev", Area),
        ]
    );
    assert_eq!(
        chain(&index, "waiting"),
        vec![open("paused", Project), open("dev", Area)]
    );
}

#[test]
fn book_projects_are_emitted_like_any_project() {
    let vault = base_vault();
    let root = vault.path();
    note(root, "reading.md", &[AREA]);
    note(root, "book_dune.md", &[PROJECT, "parent: \"[[reading]]\""]);
    ref_note(root, "dune", Some("parent: \"[[book_dune]]\""));
    let index = index(root);
    assert_eq!(
        chain(&index, "dune"),
        vec![open("book_dune", Project), open("reading", Area)]
    );
}

#[test]
fn archived_reading_task_does_not_move_the_chain() {
    let vault = base_vault();
    let root = vault.path();
    ref_note(root, "archived", Some("parent: \"[[sase_blog]]\""));
    std::fs::create_dir_all(root.join("done")).expect("create done");
    std::fs::write(
        root.join("done/old_tasks.md"),
        "---\nparent: \"[[dev]]\"\n---\n# Old tasks\n\n\
         - [x] #task #ref [[ref/papers/archived]] ✅ 2026-11-01 ^ref-archived\n",
    )
    .expect("write archive note");
    let index = index(root);
    let row = index
        .row_by_path("ref/papers/archived.md")
        .expect("archived row");
    let task = row.task.as_ref().expect("archived reading task");
    assert!(task.archived, "{task:?}");
    assert!(task.path.starts_with("done/"), "{task:?}");
    assert_eq!(
        chain(&index, "archived"),
        vec![
            open("sase_blog", Project),
            open("sase", Project),
            open("dev", Area),
        ]
    );
}

#[test]
fn path_link_parent_resolves_to_its_route() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "bob.md", &[PROJECT]);
    note(root, "areas/home.md", &[AREA]);
    ref_note(root, "tool", Some("parent: \"[[bob.md|bob]]\""));
    ref_note(root, "nested", Some("parent: \"[[areas/home.md|home]]\""));
    let index = index(root);
    assert_eq!(chain(&index, "tool"), vec![open("bob", Project)]);
    assert_eq!(chain(&index, "nested"), vec![open("areas/home", Area)]);
    assert_eq!(
        index
            .row_by_path("ref/papers/tool.md")
            .and_then(|row| row.parent.as_deref()),
        Some("bob.md")
    );
}

#[test]
fn parent_cycle_terminates() {
    let vault = tempfile::tempdir().expect("temp vault");
    let root = vault.path();
    note(root, "ping.md", &[PROJECT, "parent: \"[[pong]]\""]);
    note(root, "pong.md", &[PROJECT, "parent: \"[[ping]]\""]);
    note(
        root,
        "self_ref.md",
        &["type: \"[[ref]]\"", "parent: \"[[self_ref]]\""],
    );
    ref_note(root, "loop", Some("parent: \"[[ping]]\""));
    ref_note(root, "self", Some("parent: \"[[self_ref]]\""));
    let index = index(root);
    assert_eq!(
        chain(&index, "loop"),
        vec![open("ping", Project), open("pong", Project)]
    );
    assert_eq!(chain(&index, "self"), Vec::new());
}

#[test]
fn json_field_follows_parent_and_minus_p_stays_direct() {
    let vault = base_vault();
    let root = vault.path();
    ref_note(root, "blog", Some("parent: \"[[sase_blog]]\""));
    ref_note(root, "core", Some("parent: \"[[sase]]\""));
    ref_note(root, "agent", Some("parent: \"[[sase_ref]]\""));
    let index = index(root);

    let row = index.row_by_path("ref/papers/blog.md").expect("blog row");
    let json = serde_json::to_string(row).expect("serialize row");
    assert!(
        json.contains(
            "\"parent\":\"sase_blog\",\"parent_chain\":[\
             {\"route\":\"sase_blog\",\"kind\":\"project\",\"closed\":false},\
             {\"route\":\"sase\",\"kind\":\"project\",\"closed\":false},\
             {\"route\":\"dev\",\"kind\":\"area\",\"closed\":false}],\
             \"task\":"
        ),
        "{json}"
    );
    let orphan = ParentChainEntry {
        route: "x".to_string(),
        kind: Area,
        closed: false,
    };
    assert_eq!(
        serde_json::to_string(&orphan).expect("serialize entry"),
        "{\"route\":\"x\",\"kind\":\"area\",\"closed\":false}"
    );

    let parent_paths = |parent: &str| {
        let selection = select(
            Some(vec!["all".to_string()]),
            None,
            None,
            None,
            Some(parent.to_string()),
            None,
            None,
            None,
        );
        filter_list(&index.rows, &selection)
            .ordered
            .into_iter()
            .map(|at| index.rows[at].path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(parent_paths("SASE"), vec!["ref/papers/core.md"]);
    assert_eq!(parent_paths("sase_blog"), vec!["ref/papers/blog.md"]);
    assert_eq!(parent_paths("dev"), Vec::<String>::new());
}
