use super::{
    draft_forward::{fixture, plan, test_env},
    project_rows::files,
    *,
};

#[test]
fn a_failed_waiting_write_rolls_back_the_whole_chain() {
    let f = fixture();
    std::fs::write(&f.config, "plan:\n  link_unblocked: false\nrelations:\n  close_after_labels: [closed after]\n").unwrap();
    std::fs::write(f.vault.join("a.md"), "- [ ] #task Target ^a\n").unwrap();
    std::fs::write(
        f.vault.join("b.md"),
        "- [ ] #task Middle ^b\n  - 🪢 **LINKS:** closed after [[a#^a]]\n",
    )
    .unwrap();
    std::fs::write(
        f.vault.join("c.md"),
        "- [ ] #task Last\n  - 🪢 **LINKS:** closed after [[b#^b]]\n",
    )
    .unwrap();
    let before = files(&f.vault);
    let mut batch = plan(&f, "!a:a").unwrap();
    assert_eq!(batch.close_after.as_ref().unwrap().closed.len(), 2);
    assert_eq!(batch.catalog_walks, 1);
    for name in ["a.md", "b.md", "c.md"] {
        assert_eq!(batch.snapshot_read_counts.get(Path::new(name)), Some(&1));
    }
    let _env = test_env(&f);
    RENAME_FAIL_TARGET
        .with(|target| *target.borrow_mut() = Some(f.vault.join("c.md")));
    let result = commit_capture_batch(&mut batch, &f.vault);
    RENAME_FAIL_TARGET.with(|target| *target.borrow_mut() = None);
    assert!(result
        .unwrap_err()
        .message
        .contains("injected test failure"));
    assert_eq!(files(&f.vault), before);
}

#[test]
fn no_finish_never_builds_the_close_after_snapshot() {
    let f = fixture();
    std::fs::write(
        &f.config,
        "relations:\n  close_after_labels: [closed after]\n",
    )
    .unwrap();
    let batch = plan(&f, "Buy milk").unwrap();
    assert!(batch.snapshot_read_counts.is_empty());
    assert!(batch.close_after.is_none());
}

#[test]
fn changing_a_read_only_target_invalidates_the_close_before_any_write() {
    let f = fixture();
    std::fs::write(
        &f.config,
        "relations:\n  close_after_labels: [closed after]\n",
    )
    .unwrap();
    std::fs::write(f.vault.join("a.md"), "- [ ] #task Target ^a\n").unwrap();
    std::fs::write(f.vault.join("b.md"), "- [x] #task Earlier ^b\n").unwrap();
    std::fs::write(f.vault.join("report.md"), "- [ ] #task Read ^report\n  - 🪢 **LINKS:** closed after [[a#^a]] • closed after [[b#^b]]\n").unwrap();
    let mut batch = plan(&f, "!a:a").unwrap();
    assert_eq!(batch.close_after.as_ref().unwrap().closed.len(), 1);
    std::fs::write(f.vault.join("b.md"), "- [ ] #task Earlier ^b\n").unwrap();
    let edited = files(&f.vault);
    let _env = test_env(&f);
    assert!(commit_capture_batch(&mut batch, &f.vault).is_err());
    assert_eq!(files(&f.vault), edited);
}

#[test]
fn an_empty_setting_preserves_the_ordinary_close_and_its_read_set() {
    let f = fixture();
    std::fs::write(f.vault.join("a.md"), "- [ ] #task Target ^a\n").unwrap();
    std::fs::write(
        f.vault.join("report.md"),
        "- [ ] #task Read ^report\n  - 🪢 **LINKS:** closed after [[a#^a]]\n",
    )
    .unwrap();
    let ordinary = plan(&f, "!a:a").unwrap();
    std::fs::write(&f.config, "relations:\n  close_after_labels: []\n")
        .unwrap();
    let empty = plan(&f, "!a:a").unwrap();
    assert!(ordinary.close_after.is_none());
    assert!(empty.close_after.is_none());
    assert_eq!(empty.snapshot_read_counts, ordinary.snapshot_read_counts);
    assert_eq!(empty.note_opens, ordinary.note_opens);
    assert_eq!(empty.text_files.len(), 1);
    assert_eq!(empty.text_files[0].target, f.vault.join("a.md"));
}
