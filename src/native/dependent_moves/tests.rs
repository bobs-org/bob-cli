use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use super::{
    absorb_plain_links_between, find_open_dependents, plan_dependent_moves,
    MoveContext, MovePolicy, MoveRequest,
};
use crate::native::{note_tasks, vault_links::NoteIndex};

fn notes_from(pairs: &[(&str, &str)]) -> BTreeMap<PathBuf, String> {
    pairs
        .iter()
        .map(|(path, text)| (PathBuf::from(path), (*text).to_string()))
        .collect()
}

fn context<'a>(
    settings: &'a note_tasks::NoteTaskSettings,
    index: &'a NoteIndex,
) -> MoveContext<'a> {
    MoveContext {
        task_settings: settings,
        note_index: index,
    }
}

#[test]
fn merge_policy_repoints_shared_dependents_without_moved_records() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("first.md", "- [ ] #task First ^first\n"),
        ("second.md", "- [ ] #task Second ^second\n"),
        ("dest.md", "- [ ] #task Target ^dst\n"),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[first#^first]] • [[second#^second]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    let sources = BTreeSet::from([
        (PathBuf::from("first.md"), "first".to_string()),
        (PathBuf::from("second.md"), "second".to_string()),
    ]);
    let found = find_open_dependents(&staged, &sources, &ctx);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].block_id.as_deref(), Some("dep"));

    let plan = plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![
                (PathBuf::from("first.md"), "first".to_string()),
                (PathBuf::from("second.md"), "second".to_string()),
            ],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("merge policy plan");
    assert_eq!(plan.repointed, vec!["dep.md#^dep".to_string()]);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("[[dest#^dst]]"), "{dependent}");
    assert!(!dependent.contains("first#^first"), "{dependent}");
    assert!(!dependent.contains("second#^second"), "{dependent}");
    let destination = staged.get(&PathBuf::from("dest.md")).expect("dest");
    assert!(
        destination.contains("🧱 **BLOCKS:** [[dep#^dep]]"),
        "{destination}"
    );
    assert!(destination.contains("[id:: dest__dst]"), "{destination}");
    for text in staged.values() {
        assert!(!text.contains("**MOVED:**"), "{text}");
    }
}

#[test]
fn absorb_is_a_separate_operation_after_repoint() {
    let settings =
        note_tasks::read_settings(std::path::Path::new("/no-bob-vault"));
    let mut staged = notes_from(&[
        ("src.md", "- [ ] #task Source ^src\n"),
        (
            "dest.md",
            "- [ ] #task Target ^dst\n\t- 🪢 **LINKS:** [[dep#^dep]]\n",
        ),
        (
            "dep.md",
            concat!(
                "- [ ] #task Dependent ^dep\n",
                "\t- ⛓️ **DEPENDS ON:** [[src#^src]]\n",
                "\t- 🪢 **LINKS:** [[dest#^dst]] • related to [[src#^src]]\n",
            ),
        ),
    ]);
    let index = NoteIndex::from_paths(staged.keys().cloned());
    let ctx = context(&settings, &index);
    plan_dependent_moves(
        &mut staged,
        &MoveRequest {
            sources: vec![(PathBuf::from("src.md"), "src".to_string())],
            targets: vec![(PathBuf::from("dest.md"), "dst".to_string())],
        },
        &ctx,
        MovePolicy::MERGE,
    )
    .expect("repoint");
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("related to [[src#^src]]"), "{dependent}");
    assert!(dependent.contains("[[dest#^dst]]"), "{dependent}");

    let reports = absorb_plain_links_between(
        &mut staged,
        &(PathBuf::from("dep.md"), "dep".to_string()),
        &(PathBuf::from("dest.md"), "dst".to_string()),
        "source_waits_on_target",
        &ctx,
    );
    assert_eq!(reports.len(), 1);
    let dependent = staged.get(&PathBuf::from("dep.md")).expect("dep");
    assert!(dependent.contains("related to [[src#^src]]"), "{dependent}");
    assert!(!dependent.contains("LINKS:** [[dest#^dst]]"), "{dependent}");
}
