//! Scoped ledger-retirement tests: strike, moves, placeholders,
//! mixed bullets, untouched elsewhere-done links, dedupe, and CRLF.
use super::super::super::task_status_hooks::RawReference;
use super::super::retirement::{retire_completed_links, LinkStatus};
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
