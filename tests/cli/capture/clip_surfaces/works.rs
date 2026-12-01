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

#[test]
fn parent_clip_is_previewed_inside_the_canonical_notes_drawer() {
    let surfaces = assert_four_surfaces(
        "works-req-notes",
        "Fix thing %c\n- [ ] Req",
        true,
    );
    let notes = surfaces
        .preview_rows
        .iter()
        .position(|row| row.text.contains("**Notes**"))
        .expect("canonical Notes drawer row");
    let clip = surfaces
        .preview_rows
        .iter()
        .position(|row| row.text.contains("hello from clipboard"))
        .expect("clip preview row");
    assert!(notes < clip, "clip must land inside the Notes drawer");
    assert!(
        surfaces.preview_rows[notes].role == "managed",
        "canonical Notes drawer should be marked managed"
    );
    assert_eq!(
        surfaces.preview_rows[notes].depth, 1,
        "Notes drawer should be a direct child"
    );
    assert_eq!(surfaces.preview_rows[clip].role, "clip");
    assert_eq!(surfaces.preview_rows[clip].depth, 2);
    assert!(
        surfaces.preview_rows[clip].text.starts_with("\t\t- "),
        "clip row must retain the Notes drawer indentation: {:?}",
        surfaces.preview_rows[clip].text
    );
}
