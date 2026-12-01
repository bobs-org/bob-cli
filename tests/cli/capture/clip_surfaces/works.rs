//! Works today: the parent-line clip and the clipboard-notes form.
//!
//! Later phases keep these rows green while moving child sites to their
//! own anchors.

use super::assert_four_surfaces;

#[test]
fn new_task_parent_line_clip_writes_under_the_task() {
    assert_four_surfaces("works-parent", "Fix thing %c", true);
}

#[test]
fn clipboard_notes_form_files_directly_under_the_task() {
    assert_four_surfaces("works-clip-notes", "@bob+gap-time %c", true);
}

#[test]
fn section_bullet_clip_writes_under_the_section() {
    assert_four_surfaces("works-section", "@notes#Ideas jot %c", true);
}
