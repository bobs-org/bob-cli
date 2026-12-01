//! Permanently refused: lines that write no block.
//!
//! Every row stays refused through grammar 41. Each refusal carries the
//! same coded sentence on all four surfaces, with a deterministic
//! `DiagnosticRewrite` wherever the split is mechanical.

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
    assert_four_surfaces("permanent-toggle", "@bob+gap-time! %c", false);
}

#[test]
fn transfers_and_existing_snooze_take_no_clip() {
    assert_four_surfaces(
        "permanent-transfer",
        "@inbox+bench > @db+upgrade %c",
        false,
    );
    assert_four_surfaces("permanent-snooze", "@bob:gap-time! %c", false);
}

#[test]
fn templates_and_list_headers_take_no_clip() {
    // A `@route` header heads a list, so `%c` belongs on the bullet it
    // configures (`- a %c`). Parse, menu, dry-run, and commit agree.
    assert_four_surfaces("permanent-list-header", "@notes %c\n- a", false);
}
