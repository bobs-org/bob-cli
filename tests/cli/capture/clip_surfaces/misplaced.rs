//! Misplaced today: grammar 41 nests these under their own line.
//!
//! These rows pin today's item-wide bytes. The `clip-line-owned` phase
//! flips them to the line-owned answers.

use super::assert_four_surfaces;

#[test]
fn child_note_clip_files_under_the_parent_today() {
    // A child-line `%c` under a new task lands under the parent today;
    // grammar 41 nests it under the child note instead.
    assert_four_surfaces(
        "misplaced-child",
        "Fix thing\n- child note %c",
        true,
    );
}

#[test]
fn marker_only_bullet_is_a_slot_taking_clip_lines() {
    // A bullet holding only `%c` splices the clip lines at its depth and
    // position.
    assert_four_surfaces("misplaced-slot", "Fix thing\n- %c", true);
}
