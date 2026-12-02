//! Permanently refused: lines that write no block.
//!
//! Every row stays refused through grammar 41. Grammar rows carry one
//! shared code on all four surfaces; the explicit-toggle and
//! existing-snooze rows predate the single-resolver contract and pin
//! agreement-to-refuse only, with a deterministic `DiagnosticRewrite`
//! wherever the split is mechanical.

use super::{assert_four_surfaces, assert_four_surfaces_refuse};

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
    // The explicit toggle's parse and execute codes predate the
    // single-resolver contract (the commit reports an uncoded usage
    // error), so this row pins agreement-to-refuse only.
    assert_four_surfaces_refuse("permanent-toggle", "@bob+gap-time! %c");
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
}

#[test]
fn templates_and_list_headers_take_no_clip() {
    // A `@route` header heads a list, so `%c` belongs on the bullet it
    // configures (`- a %c`). Parse, menu, dry-run, and commit agree.
    assert_four_surfaces("permanent-list-header", "@notes %c\n- a", false);
}
