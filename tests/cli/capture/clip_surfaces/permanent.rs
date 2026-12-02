//! Permanently refused: lines that write no block.
//!
//! Every row stays refused through grammar 41. Every row carries one shared
//! coded sentence on all four surfaces: the menu `disabled_reason`, the
//! `capture-parse` diagnostic, and the stripped dry-run and commit errors
//! agree.

use super::assert_four_surfaces;

#[test]
fn session_operators_take_no_clip() {
    assert_four_surfaces("permanent-start", "= %c", false);
    assert_four_surfaces("permanent-resize", "+2 %c", false);
    assert_four_surfaces("permanent-shift", "++2 %c", false);
    assert_four_surfaces("permanent-split", "=/ %c", false);
    assert_four_surfaces("permanent-merge", "=* %c", false);
}

#[test]
fn task_complete_and_toggles_take_no_clip() {
    let surfaces =
        assert_four_surfaces("permanent-complete", "!bob:gap-time %c", false);
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("invalid_task_complete")
    );
    let surfaces =
        assert_four_surfaces("permanent-toggle", "@bob+gap-time! %c", false);
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("unsupported_explicit_toggle")
    );
    assert_eq!(
        surfaces.menu_disabled.as_deref(),
        Some("explicit toggle `!` is only valid on a marker-only `@<route>+<block-id>!` capture; it cannot be combined with body text, authored children, clipboard, schedule, or priority")
    );
}

#[test]
fn transfers_and_existing_snooze_take_no_clip() {
    assert_four_surfaces(
        "permanent-transfer",
        "@inbox+bench > @db+upgrade %c",
        false,
    );
    // An existing-task snooze drop writes no notes: every surface refuses
    // with execution's `invalid_snooze` sentence, even though the editor
    // classifies the item as a Pomodoro link.
    let surfaces =
        assert_four_surfaces("permanent-snooze", "@bob:gap-time! %c", false);
    assert_eq!(surfaces.parse_code.as_deref(), Some("invalid_snooze"));
    let surfaces = assert_four_surfaces(
        "permanent-existing-snooze-clip",
        "@bob:gap-time %z2 %c",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("invalid_snooze"));
    assert_eq!(
        surfaces.menu_disabled.as_deref(),
        Some("an existing-task snooze takes no `%c`; link the task first (`@route:id`), then capture the clipboard as its own item")
    );
    let surfaces = assert_four_surfaces(
        "permanent-listen-clip",
        "https://example.com/a %l %c",
        false,
    );
    assert_eq!(
        surfaces.parse_code.as_deref(),
        Some("directive_not_applicable")
    );
    assert_eq!(
        surfaces.menu_disabled.as_deref(),
        Some("`%l` queues companion audio for a bare URL")
    );
}

#[test]
fn templates_and_list_headers_take_no_clip() {
    let surfaces =
        assert_four_surfaces("permanent-list-header", "@notes %c\n- a", false);
    assert_eq!(surfaces.parse_code.as_deref(), Some("list_header_marker"));
    assert_eq!(
        surfaces.menu_disabled.as_deref(),
        Some("`@notes` heads a list, so it takes no `%c`: put `%c` on each bullet that should clip")
    );
}
