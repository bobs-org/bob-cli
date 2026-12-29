//! Scoped ledger-retirement tests: strike, moves, placeholders,
//! mixed bullets, untouched elsewhere-done links, dedupe, CRLF, and the
//! Took scoped override (fresh row vs consume).
use super::super::super::task_status_hooks::{
    logical_lines, scan_pomodoros, RawReference, TookRetirementDestination,
    TookRetirementOverride,
};
use super::super::retirement::{
    retire_completed_links, retire_completed_links_with_override, LinkStatus,
};
use super::*;

fn done(path: &str) -> LinkStatus {
    LinkStatus::Done {
        path: PathBuf::from(path),
    }
}

fn live(path: &str, status: char) -> LinkStatus {
    LinkStatus::Live {
        path: PathBuf::from(path),
        status,
    }
}

fn reference(target: &str, block_id: &str) -> RawReference {
    RawReference {
        target: target.to_string(),
        block_id: block_id.to_string(),
    }
}

fn completed(pairs: &[(&str, &str)]) -> BTreeSet<(PathBuf, String)> {
    pairs
        .iter()
        .map(|(path, block_id)| (PathBuf::from(path), block_id.to_string()))
        .collect()
}

fn statuses(
    pairs: &[(&str, &str, LinkStatus)],
) -> BTreeMap<RawReference, LinkStatus> {
    pairs
        .iter()
        .map(|(target, block_id, status)| {
            (reference(target, block_id), status.clone())
        })
        .collect()
}

#[test]
fn strike_in_place_under_running_entry() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^done]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert!(retirement.changed);
    assert_eq!(retirement.struck, 1);
    assert!(retirement.moved.is_empty());
    assert!(retirement.deduplicated.is_empty());
    assert!(retirement.removed_placeholders.is_empty());
    assert!(retirement.text.contains("  - ~~[[sase#^done]]~~\n"));
}

#[test]
fn move_from_placeholder_to_running_removes_emptied_placeholder() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "other", live("sase.md", ' ')),
            ("sase", "done", done("sase.md")),
        ]),
        &test_settings(),
    );
    assert!(retirement.changed);
    assert_eq!(retirement.struck, 1);
    assert_eq!(retirement.moved.len(), 1);
    assert_eq!(retirement.moved[0].block_id, "done");
    assert!(retirement.moved[0].source_context.contains("SASE"));
    assert!(retirement.moved[0].destination_context.contains("CAPTURE"));
    assert_eq!(retirement.removed_placeholders.len(), 1);
    assert!(retirement.removed_placeholders[0].line.contains("SASE"));
    assert!(!retirement.text.contains("- [ ] SASE"));
    assert!(retirement.text.contains("  - ~~[[sase#^done]]~~\n"));
}

#[test]
fn move_to_last_completed_entry_when_nothing_runs() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [x] Morning (0800-0830)\n",
        "  - ~~[[sase#^old]]~~\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert!(retirement.changed);
    assert_eq!(retirement.moved.len(), 1);
    assert!(retirement.moved[0].destination_context.contains("Morning"));
    assert!(!retirement.moved[0].destination_open);
    assert!(retirement.text.contains("🍅 ~~[[sase#^done]]~~"));
}

#[test]
fn mixed_bullet_with_live_second_link_does_not_move() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [x] Morning (0800-0830)\n",
        "  - ~~[[sase#^old]]~~\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]] and [[sase#^live]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
    );
    assert_eq!(retirement.struck, 1);
    assert!(retirement.moved.is_empty());
    assert!(retirement
        .text
        .contains("  - ~~[[sase#^done]]~~ and [[sase#^live]]\n"));
}

#[test]
fn unrelated_already_done_link_is_left_untouched() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^done]]\n",
        "  - [[sase#^stale]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert_eq!(retirement.struck, 1);
    assert!(retirement.text.contains("  - [[sase#^stale]]\n"));
}

#[test]
fn dedupe_drops_carried_copy_when_destination_already_links_task() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^done]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert_eq!(retirement.struck, 1);
    assert!(retirement.moved.is_empty());
    assert_eq!(retirement.deduplicated.len(), 1);
    assert_eq!(retirement.deduplicated[0].block_id, "done");
    assert_eq!(retirement.removed_placeholders.len(), 1);
    assert_eq!(
        retirement.text,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] CAPTURE (0900-0930)\n",
            "  - ~~[[sase#^done]]~~\n",
        )
    );
}

#[test]
fn reconcile_without_flag_moves_instead_of_deduping() {
    use super::super::super::pomodoro as native_pomodoro;
    use super::super::super::task_status_hooks::{
        logical_lines, plan_structural_changes, scan_pomodoros,
        ResolvedReference,
    };
    let contents = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^done]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
    );
    let lines = logical_lines(contents);
    let section =
        native_pomodoro::pomodoros_section_range(&lines).expect("section");
    let model = scan_pomodoros(&lines, section);
    let resolved = BTreeMap::from([(
        reference("sase", "done"),
        ResolvedReference {
            path: PathBuf::from("sase.md"),
            statuses: vec!['x'],
        },
    )]);
    let settings = test_settings();
    let without = plan_structural_changes(
        &lines,
        &model,
        &resolved,
        &settings.done_statuses,
        &settings.status_types,
        &BTreeSet::new(),
        false,
        &BTreeMap::new(),
    );
    assert_eq!(without.moved.len(), 1);
    assert!(without.deduplicated.is_empty());
    let with = plan_structural_changes(
        &lines,
        &model,
        &resolved,
        &settings.done_statuses,
        &settings.status_types,
        &BTreeSet::new(),
        true,
        &BTreeMap::new(),
    );
    assert!(with.moved.is_empty());
    assert_eq!(with.deduplicated.len(), 1);
}

#[test]
fn dedupe_drops_carried_copy_when_completed_fallback_already_links_task() {
    // bob-cli-2l: a completed entry already links the task (live, marked)
    // and a later open untimed placeholder carries the same live link with
    // no open timed entry. Reconcile and capture retirement agree: the
    // carried copy is dropped instead of relocated as a duplicate, leaving
    // a single struck marked link in the completed entry.
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [x] Morning (0800-0830)\n",
        "  - 🍅 [[sase#^done]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
        "- [ ] Unrelated placeholder\n",
        "- [x] Recorded work [t:: 30m]\n",
        "- [x] Recorded off-clock [off:: 30m]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert!(retirement.changed);
    assert!(retirement.moved.is_empty());
    assert_eq!(retirement.deduplicated.len(), 1);
    assert_eq!(retirement.deduplicated[0].block_id, "done");
    assert_eq!(retirement.text.matches("sase#^done").count(), 1);
    assert!(retirement.text.contains("🍅 ~~[[sase#^done]]~~\n"));
    assert!(!retirement.text.contains("- [ ] SASE"));
    assert!(retirement.text.contains("- [ ] Unrelated placeholder\n"));
    assert!(retirement.text.contains("- [x] Recorded work [t:: 30m]\n"));
    assert!(retirement
        .text
        .contains("- [x] Recorded off-clock [off:: 30m]\n"));
}

#[test]
fn aliases_to_one_completed_identity_are_both_retired() {
    let day = concat!(
        "## Pomodoros\n\n",
        "- [ ] CAPTURE\n",
        "  - [[sase#^done]]\n",
        "  - [[sase.md#^done|same task]]\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase.md", "done", done("sase.md")),
        ]),
        &test_settings(),
    );

    assert_eq!(retirement.struck, 2);
    assert!(retirement.text.contains("~~[[sase#^done]]~~"));
    assert!(retirement.text.contains("~~[[sase.md#^done|same task]]~~"));
}

#[test]
fn retirement_keeps_notes_under_canceled_links() {
    let canceled = |text: &str| LinkStatus::Canceled {
        path: PathBuf::from("sase.md"),
        status: '-',
        text: text.to_string(),
    };
    let day = concat!(
        "## Pomodoros\n\n",
        "- [x] Morning (0800-0830)\n",
        "  - 🍅 [[sase#^gone]]\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^done]]\n",
        "  - [[sase#^gone]]\n",
        "    - authored note\n",
        "  - [[sase#^gone]] beside [[sase#^live]]\n",
        "- [ ] Emptied\n",
        "  - [[sase#^bare]]\n",
        "- [ ] Placeholder\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "gone", canceled("Dropped idea")),
            ("sase", "bare", canceled("Bare")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
    );

    assert_eq!(
        retirement.text,
        concat!(
            "## Pomodoros\n\n",
            "- [x] Morning (0800-0830)\n",
            "  - 🍅 [[sase#^gone]]\n",
            "- [ ] CAPTURE (0900-0930)\n",
            "  - ~~[[sase#^done]]~~\n",
            "  - Dropped idea\n",
            "    - authored note\n",
            "  - beside [[sase#^live]]\n",
            "- [ ] Placeholder\n",
        )
    );
    assert_eq!(retirement.removed_placeholders.len(), 1);
    assert!(retirement.removed_placeholders[0].line.contains("Emptied"));
}

#[test]
fn retirement_preserves_crlf() {
    let day = concat!(
        "## Pomodoros\r\n",
        "\r\n",
        "- [ ] CAPTURE (0900-0930)\r\n",
        "  - [[sase#^done]]\r\n",
    );
    let retirement = retire_completed_links(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
    );
    assert!(retirement.changed);
    assert!(retirement.text.contains("  - ~~[[sase#^done]]~~\r\n"));
}

fn took_source_range(
    day: &str,
    bullet_line_1based: usize,
) -> std::ops::Range<usize> {
    use super::super::super::pomodoro as native_pomodoro;
    let lines = logical_lines(day);
    let section =
        native_pomodoro::pomodoros_section_range(&lines).expect("section");
    let model = scan_pomodoros(&lines, section);
    let bullet = model
        .bullets
        .iter()
        .find(|bullet| bullet.line_index + 1 == bullet_line_1based)
        .expect("took source bullet");
    bullet.line_index..bullet.end_line
}

#[test]
fn took_fresh_row_returns_marked_subtree_with_children() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done|same task]]\n",
        "    - authored child\n",
        "    continued prose\n",
    );
    let source = took_source_range(day, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source.clone(),
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert_eq!(
        retirement.took_block.as_deref(),
        Some(concat!(
            "  - 🍅 ~~[[sase#^done|same task]]~~\n",
            "    - authored child\n",
            "    continued prose\n",
        ))
    );
    assert_eq!(
        retirement.took_source_lines,
        source.map(|index| index + 1).collect::<Vec<_>>()
    );
    // Source removed exactly once; ordinary fallback untouched.
    assert!(!retirement.text.contains("sase#^done"));
    assert!(retirement.text.contains("  - [[sase#^other]]\n"));
    assert!(retirement.moved.is_empty());
    assert!(retirement.took_consumed.is_empty());
}

#[test]
fn took_fresh_row_strips_embed_and_forces_marker() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - ![[sase#^done|aliased]]\n",
    );
    let source = took_source_range(day, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    // Embed stripped, single marked retired token kept with alias.
    assert_eq!(
        retirement.took_block.as_deref(),
        Some("  - 🍅 ~~[[sase#^done|aliased]]~~\n")
    );
    assert!(!retirement.text.contains("sase#^done"));
}

#[test]
fn took_fresh_row_never_dedupes_against_prior_record() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [x] Morning (0800-0830)\n",
        "  - 🍅 ~~[[sase#^done]]~~\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^live]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
        "  - [[sase#^second]]\n",
    );
    let source = took_source_range(day, 8);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done"), ("sase.md", "second")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "second", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    // Fresh row exists alongside the prior same-task record.
    assert_eq!(
        retirement.took_block.as_deref(),
        Some("  - 🍅 ~~[[sase#^done]]~~\n")
    );
    // Prior record stays in the ledger; the fresh source leaves the ledger
    // in the returned `took_block` (removed exactly once), so only the
    // prior record still names the task. Other completed identity still
    // falls back.
    assert_eq!(
        retirement.text.matches("sase#^done").count(),
        1,
        "prior record stays while fresh source leaves the ledger: {}",
        retirement.text
    );
    assert!(retirement.text.contains("🍅 ~~[[sase#^done]]~~\n"));
    assert_eq!(retirement.moved.len(), 1);
    assert_eq!(retirement.moved[0].block_id, "second");
    // Live sibling untouched.
    assert!(retirement.text.contains("  - [[sase#^live]]\n"));
}

#[test]
fn took_consume_keeps_notes_as_text() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
        "    - authored child\n",
    );
    let source = took_source_range(day, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::Consume {
            clean_text: "Dropped idea".to_string(),
        },
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert!(retirement.took_block.is_none());
    assert_eq!(retirement.took_consumed.len(), 1);
    assert!(retirement.text.contains("  - Dropped idea\n"));
    assert!(retirement.text.contains("    - authored child\n"));
    assert!(!retirement.text.contains("sase#^done"));
    assert_eq!(retirement.struck, 0);
    assert!(retirement.moved.is_empty());
}

#[test]
fn took_consume_deletes_bare_bullet_and_emptied_placeholder() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
    );
    let source = took_source_range(day, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source.clone(),
        destination: TookRetirementDestination::Consume {
            clean_text: "Done".to_string(),
        },
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert!(retirement.took_block.is_none());
    assert!(!retirement.text.contains("sase#^done"));
    assert!(!retirement.text.contains("- [ ] SASE"));
    assert_eq!(
        retirement.took_source_lines,
        source.map(|index| index + 1).collect::<Vec<_>>()
    );
}

#[test]
fn took_join_moves_only_into_the_named_target() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] (0900-0930) CAPTURE\n",
        "  - [[sase#^other]]\n",
        "- [ ] () SASE\n",
        "  - [[sase#^done]]\n",
        "    - authored child\n",
    );
    let join = |entry_line| {
        retire_completed_links_with_override(
            day,
            &completed(&[("sase.md", "done")]),
            &statuses(&[("sase", "done", done("sase.md"))]),
            &test_settings(),
            Some(&TookRetirementOverride {
                identity: (PathBuf::from("sase.md"), "done".to_string()),
                source_range: took_source_range(day, 6),
                destination: TookRetirementDestination::Join { entry_line },
            }),
        )
    };
    let joined = join(2);
    assert_eq!(joined.took_error, None);
    assert_eq!(joined.moved.len(), 1);
    assert_eq!(
        joined.text,
        concat!(
            "## Pomodoros\n",
            "\n",
            "- [ ] (0900-0930) CAPTURE\n",
            "  - [[sase#^other]]\n",
            "  - ~~[[sase#^done]]~~\n",
            "    - authored child\n",
        )
    );
    // Any other entry fails closed, and the link does not move.
    let changed = join(4);
    assert_eq!(changed.took_error.as_deref(), Some("join_target_changed"));
    assert!(changed.moved.is_empty());
    assert!(changed.text.contains("- [ ] () SASE\n"));
}

#[test]
fn took_override_fails_closed_without_silent_fallback() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]] and [[sase#^live]]\n",
    );
    // Non-dedicated source: mixed bullet cannot move to a fresh row.
    let source = took_source_range(day, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
        Some(&override_spec),
    );
    assert_eq!(
        retirement.took_error.as_deref(),
        Some("non_dedicated_source")
    );
    assert!(retirement.took_block.is_none());
    assert!(retirement.took_source_lines.is_empty());
    // No silent fallback: the mixed bullet stays struck in place.
    assert!(retirement.moved.is_empty());
    assert!(retirement
        .text
        .contains("  - ~~[[sase#^done]]~~ and [[sase#^live]]\n"));

    // Struck source also fails closed.
    let struck_day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^other]]\n",
        "- [ ] SASE\n",
        "  - ~~[[sase#^done]]~~\n",
    );
    let struck_source = took_source_range(struck_day, 6);
    let struck_override = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: struck_source,
        destination: TookRetirementDestination::FreshRow,
    };
    let struck_retirement = retire_completed_links_with_override(
        struck_day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&struck_override),
    );
    assert_eq!(
        struck_retirement.took_error.as_deref(),
        Some("struck_source")
    );
    assert!(struck_retirement.took_block.is_none());

    // Identity outside the retirement set fails closed.
    let valid_source = took_source_range(day, 6);
    let outside_override = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "missing".to_string()),
        source_range: valid_source,
        destination: TookRetirementDestination::FreshRow,
    };
    let outside_retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
        Some(&outside_override),
    );
    assert!(outside_retirement.took_error.is_some());
    assert!(outside_retirement.took_block.is_none());
}

#[test]
fn took_fresh_row_keeps_sibling_prose_outside_new_row() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
        "    - child note\n",
        "  - sibling prose with [[sase#^done]] mention\n",
        "  - [[sase#^live]]\n",
    );
    let source = took_source_range(day, 4);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert_eq!(
        retirement.took_block.as_deref(),
        Some(concat!("  - 🍅 ~~[[sase#^done]]~~\n", "    - child note\n",))
    );
    // Sibling prose and live link stay in the ledger, outside the row.
    assert!(retirement.text.contains("sibling prose"));
    assert!(retirement.text.contains("[[sase#^live]]"));
}

#[test]
fn took_fresh_row_preserves_crlf_outside_ledger() {
    let day = concat!(
        "## Pomodoros\r\n",
        "\r\n",
        "- [ ] SASE\r\n",
        "  - [[sase#^done]]\r\n",
        "    - child\r\n",
    );
    let source = took_source_range(day, 4);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done")]),
        &statuses(&[("sase", "done", done("sase.md"))]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert_eq!(
        retirement.took_block.as_deref(),
        Some("  - 🍅 ~~[[sase#^done]]~~\r\n    - child\r\n")
    );
    assert!(!retirement.text.contains("sase#^done"));
}

#[test]
fn took_override_keeps_ordinary_fallback_for_other_identities() {
    // With an existing running destination, the other identity moves.
    let with_destination = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] CAPTURE (0900-0930)\n",
        "  - [[sase#^live]]\n",
        "- [ ] SASE\n",
        "  - [[sase#^took]]\n",
        "  - [[sase#^other]]\n",
    );
    let source = took_source_range(with_destination, 6);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "took".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let with_retirement = retire_completed_links_with_override(
        with_destination,
        &completed(&[("sase.md", "took"), ("sase.md", "other")]),
        &statuses(&[
            ("sase", "took", done("sase.md")),
            ("sase", "other", done("sase.md")),
            ("sase", "live", live("sase.md", ' ')),
        ]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(with_retirement.took_error.is_none());
    assert!(with_retirement.took_block.is_some());
    assert_eq!(with_retirement.moved.len(), 1);
    assert_eq!(with_retirement.moved[0].block_id, "other");

    // Without a running destination, the other identity strikes in place.
    let without_destination = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] SASE\n",
        "  - [[sase#^took]]\n",
        "  - [[sase#^other]]\n",
    );
    let plain_source = took_source_range(without_destination, 4);
    let plain_override = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "took".to_string()),
        source_range: plain_source,
        destination: TookRetirementDestination::FreshRow,
    };
    let without_retirement = retire_completed_links_with_override(
        without_destination,
        &completed(&[("sase.md", "took"), ("sase.md", "other")]),
        &statuses(&[
            ("sase", "took", done("sase.md")),
            ("sase", "other", done("sase.md")),
        ]),
        &test_settings(),
        Some(&plain_override),
    );
    assert!(without_retirement.took_error.is_none());
    assert!(without_retirement.took_block.is_some());
    assert!(without_retirement.moved.is_empty());
    assert!(without_retirement
        .text
        .contains("  - ~~[[sase#^other]]~~\n"));
}

#[test]
fn took_fresh_row_ignores_same_name_placeholders() {
    let day = concat!(
        "## Pomodoros\n",
        "\n",
        "- [ ] SASE\n",
        "  - [[sase#^done]]\n",
        "- [ ] SASE\n",
        "  - [[other#^done]]\n",
    );
    let source = took_source_range(day, 4);
    let override_spec = TookRetirementOverride {
        identity: (PathBuf::from("sase.md"), "done".to_string()),
        source_range: source,
        destination: TookRetirementDestination::FreshRow,
    };
    let retirement = retire_completed_links_with_override(
        day,
        &completed(&[("sase.md", "done"), ("other.md", "done")]),
        &statuses(&[
            ("sase", "done", done("sase.md")),
            ("other", "done", done("other.md")),
        ]),
        &test_settings(),
        Some(&override_spec),
    );
    assert!(retirement.took_error.is_none());
    assert_eq!(
        retirement.took_block.as_deref(),
        Some("  - 🍅 ~~[[sase#^done]]~~\n")
    );
    // Same-name placeholder for a different task stays via ordinary path.
    assert!(retirement.text.contains("[[other#^done]]"));
}

const LEDGER_RETIRE_VECTORS: &str =
    include_str!("../../../../tests/fixtures/ledger_retire/vectors.json");

#[derive(serde::Deserialize)]
struct LedgerRetireVectors {
    day_path: String,
    cases: Vec<LedgerRetireVector>,
}

#[derive(serde::Deserialize)]
struct LedgerRetireVector {
    name: String,
    closed: Vec<LedgerRetireIdentity>,
    links: Vec<LedgerRetireLink>,
    day: String,
    expected: String,
    rust_only: Option<String>,
}

#[derive(serde::Deserialize)]
struct LedgerRetireIdentity {
    path: String,
    block_id: String,
}

#[derive(serde::Deserialize)]
struct LedgerRetireLink {
    target: String,
    block_id: String,
    path: String,
    status: char,
}

/// The shared contract with the plugin's Ctrl+Enter pass. See
/// `tests/fixtures/ledger_retire/README.md`.
#[test]
fn shared_ledger_retire_vectors_hold() {
    let vectors: LedgerRetireVectors =
        serde_json::from_str(LEDGER_RETIRE_VECTORS).unwrap();
    assert!(!vectors.cases.is_empty());
    let mut failures = Vec::new();
    for case in &vectors.cases {
        let name = &case.name;
        if let Some(reason) = &case.rust_only {
            assert!(!reason.trim().is_empty(), "{name}: say why");
        }
        let closed = case
            .closed
            .iter()
            .map(|task| (PathBuf::from(&task.path), task.block_id.clone()))
            .collect();
        let links = case
            .links
            .iter()
            .map(|link| {
                assert!(
                    !link.target.is_empty() || link.path == vectors.day_path,
                    "{name}: a same-note link resolves to the day"
                );
                let status = match link.status {
                    'x' => done(&link.path),
                    status => live(&link.path, status),
                };
                (reference(&link.target, &link.block_id), status)
            })
            .collect();
        let retirement = retire_completed_links(
            &case.day,
            &closed,
            &links,
            &test_settings(),
        );
        if retirement.text != case.expected
            || retirement.changed != (case.day != case.expected)
        {
            failures.push(format!(
                "{name}: expected\n{}\ngot\n{}",
                case.expected, retirement.text
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
