use super::*;
use crate::native::{
    agents::links::strip_agent_links, capture_link_tasks, note_tasks,
};
use tempfile::TempDir;

#[derive(Deserialize)]
struct Vectors {
    ids: Vec<IdCase>,
    ranks: Vec<RankCase>,
    orders: Vec<OrderCase>,
}

#[derive(Deserialize)]
struct IdCase {
    name: String,
    folder: String,
    files: BTreeMap<String, String>,
    tasks: Vec<TaskCase>,
}

#[derive(Deserialize)]
struct TaskCase {
    path: String,
    line: usize,
    block_id: Option<String>,
    agent_ids: Vec<String>,
}

#[derive(Deserialize)]
struct RankCase {
    id: String,
    term: String,
    score: Option<u8>,
}

#[derive(Deserialize)]
struct OrderCase {
    name: String,
    query: String,
    rows: Vec<OrderRow>,
    expected: Vec<String>,
}

#[derive(Deserialize)]
struct OrderRow {
    key: String,
    title: String,
    locator: String,
    agent_ids: Vec<String>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_agent_ids/vectors.json"
    ))
    .expect("task agent ID vectors")
}

fn vault(files: &BTreeMap<String, String>) -> TempDir {
    let vault = TempDir::new().expect("vault");
    for (path, contents) in files {
        write(&vault, path, contents);
    }
    vault
}

fn write(vault: &TempDir, path: &str, contents: &str) {
    let path = vault.path().join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("directory");
    fs::write(path, contents).expect("note");
}

#[test]
fn every_id_vector_holds_with_and_without_a_vault_index() {
    for case in vectors().ids {
        let vault = vault(&case.files);
        let settings = note_tasks::read_settings(vault.path());
        let notes = NoteIndex::from_paths(
            capture_dependency_tasks::vault_note_paths(vault.path()).0,
        );
        let index = TaskAgentIndex::load_in(vault.path(), &case.folder);
        for task in &case.tasks {
            let context = format!("{}: {}:{}", case.name, task.path, task.line);
            let contents = &case.files[&task.path];
            let scan = note_tasks::scan(contents, &settings);
            assert_eq!(
                index
                    .ids_by_line(&task.path, contents, &scan)
                    .remove(&(task.line - 1))
                    .unwrap_or_default(),
                task.agent_ids,
                "{context}"
            );
            let line = contents.lines().nth(task.line - 1).expect("line");
            assert_eq!(
                index.ids_for(
                    &task.path,
                    task.block_id.as_deref(),
                    &line_links_in(line, &case.folder),
                    Some(&notes),
                ),
                task.agent_ids,
                "{context}, with the caller's index"
            );
        }
    }
}

#[test]
fn every_rank_vector_holds() {
    for case in vectors().ranks {
        assert_eq!(
            id_score(&case.id, &case.term),
            case.score,
            "{:?} against {}",
            case.term,
            case.id
        );
    }
}

#[test]
fn every_order_vector_holds() {
    for case in vectors().orders {
        let mut matches: Vec<_> = case
            .rows
            .iter()
            .filter_map(|row| {
                capture_link_tasks::match_task(
                    &[strip_agent_links(&row.title), row.locator.clone()],
                    &row.agent_ids,
                    &case.query,
                )
                .map(|score| (Reverse(score), row.key.clone()))
            })
            .collect();
        matches.sort_by_key(|(score, _)| *score);
        let keys: Vec<_> = matches.into_iter().map(|(_, key)| key).collect();
        assert_eq!(keys, case.expected, "{}", case.name);
    }
}

fn whole_query(query: &str, ids: &[&str], fields: &[&str]) -> Option<(u8, u8)> {
    let owned = |texts: &[&str]| -> Vec<String> {
        texts.iter().map(ToString::to_string).collect()
    };
    match_prefix_or_substring(query, &owned(ids), &owned(fields))
        .map(|found| (found.strong_id.0, found.rank))
}

#[test]
fn whole_query_pickers_read_terms_only_when_one_names_an_id() {
    // Without an ID the query stays one phrase.
    assert_eq!(
        whole_query("cap the", &[], &["Cap the queue"]),
        Some((0, 0))
    );
    assert_eq!(whole_query("queue cap", &[], &["Cap the queue"]), None);
    assert_eq!(
        whole_query("queue cap", &["sase-281"], &["Cap the queue"]),
        None
    );
    // An ID and a word from the title find the task together.
    assert_eq!(
        whole_query("sase-281 queue", &["sase-281"], &["Cap the queue"]),
        Some((6, 1))
    );
    assert_eq!(whole_query("sase-281 zebra", &["sase-281"], &["Cap"]), None);
    // A weak ID match joins the prefix matches.
    assert_eq!(
        whole_query("281", &["sase-281"], &["Cap 281"]),
        Some((0, 0))
    );
    assert_eq!(whole_query("🤖 sase-281", &["sase-281"], &[]), Some((6, 0)));
    // A robot alone lists every task, as an empty query does.
    assert_eq!(whole_query("🤖", &["sase-281"], &["Cap"]), Some((0, 0)));
}

#[test]
fn a_moved_task_keeps_the_ids_of_the_note_it_leaves() {
    let files = vectors()
        .ids
        .into_iter()
        .find(|case| case.name == "a normal run")
        .expect("vector")
        .files;
    let vault = vault(&files);
    let ids = |path: &str, moved_from: Option<&str>| {
        row_ids(vault.path(), path, "cap", "Cap the queue", moved_from)
    };
    assert_eq!(ids("sase.md", None), ["sase-281"]);
    assert_eq!(ids("sase_cap.md", None), Vec::<String>::new());
    assert_eq!(ids("sase_cap.md", Some("sase.md")), ["sase-281"]);
}

#[test]
fn only_changed_agent_notes_are_opened_again() {
    let mut files = BTreeMap::new();
    files.insert(
        "sase.md".to_string(),
        "- [ ] #task Cap [[agents/2026/k3|🤖 k3]] ^cap\n".to_string(),
    );
    for name in ["k3", "k4", "k5"] {
        files.insert(
            format!("agents/2026/{name}.md"),
            format!("---\nagent: {name}\nbead: sase-28{name}\n---\n"),
        );
    }
    let vault = vault(&files);
    let ids = || row_ids(vault.path(), "sase.md", "cap", CAP, None);
    const CAP: &str = "Cap [[agents/2026/k3|🤖 k3]]";

    take_agent_note_parses();
    assert_eq!(ids(), ["sase-28k3", "k3"]);
    assert_eq!(take_agent_note_parses().len(), 3, "cold");
    assert_eq!(ids(), ["sase-28k3", "k3"]);
    assert_eq!(take_agent_note_parses(), Vec::<String>::new(), "warm");

    write(
        &vault,
        "agents/2026/k3.md",
        "---\nagent: k3\nbead: sase-999\nfor_bead: sase-7\n---\n",
    );
    assert_eq!(ids(), ["sase-999", "k3", "sase-7"]);
    assert_eq!(take_agent_note_parses(), ["agents/2026/k3.md"]);

    fs::remove_file(vault.path().join("agents/2026/k3.md")).expect("remove");
    assert_eq!(ids(), ["k3"], "the line still names its agent");
    assert_eq!(take_agent_note_parses(), Vec::<String>::new(), "removed");
}
