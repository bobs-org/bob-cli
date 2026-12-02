//! Notebook `%c` corpus: lists, section bullets, sub-note slots, and
//! notebook creation seed the clipboard through the same four surfaces.

use super::{assert_four_surfaces, ClipAnchor, Surfaces};

/// The menu names the destination; notebook writes are new blocks, so no
/// block-diff row carries `clip`.
fn assert_lands(surfaces: &Surfaces, destination: &str) {
    assert_eq!(
        surfaces.menu_details,
        vec![format!("→ {destination} · `%c3` for the last three clips")]
    );
    assert!(
        surfaces.block_clip_rows.is_empty(),
        "{:?}",
        surfaces.block_clip_rows
    );
}

#[test]
fn notebook_list_slot_files_stamped_notes() {
    let surfaces =
        assert_four_surfaces("notebooks-list-slot", "@dev_tools\n- %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "note".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let clip = surfaces
        .preview_rows
        .iter()
        .find(|row| row.role == "clip")
        .expect("list slot clip row");
    assert!(
        clip.text.contains("hello from clipboard"),
        "list slot should splice clipboard notes: {:?}",
        clip.text
    );
    assert!(
        clip.text.contains("[created::"),
        "list slot notes are stamped: {:?}",
        clip.text
    );
    assert_lands(&surfaces, "here, in place of this bullet");
}

#[test]
fn notebook_section_nested_slot_files_in_the_section() {
    let surfaces = assert_four_surfaces(
        "notebooks-section-slot",
        "@dev_tools\n- #Git\n  - %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 3,
            kind: "note".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "here, in place of this bullet");
}

#[test]
fn notebook_sub_note_slot_replaces_the_slot() {
    let surfaces = assert_four_surfaces(
        "notebooks-sub-note-slot",
        "@dev_tools+existing\n- %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "note".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "here, in place of this bullet");
}

#[test]
fn notebook_create_parent_clip_seeds_top_notes() {
    let surfaces = assert_four_surfaces(
        "notebooks-create-parent",
        "Keep @dev^nvim@ %n %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 1,
            kind: "note".to_string(),
            text: "Keep".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let clip = surfaces
        .preview_rows
        .iter()
        .find(|row| row.role == "clip")
        .expect("create parent clip row");
    assert!(
        clip.text.starts_with("- hello from clipboard"),
        "parent `%c` seeds a top-level note: {:?}",
        clip.text
    );
    assert!(
        clip.text.contains("[created::"),
        "create parent clip notes are stamped: {:?}",
        clip.text
    );
    assert_lands(&surfaces, "top notes of “Keep”");
}

#[test]
fn notebook_create_tip_clip_nests_under_the_seed_note() {
    let surfaces = assert_four_surfaces(
        "notebooks-create-tip",
        "Keep @dev^nvim@ %n\n- Tip %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "note".to_string(),
            text: "Tip".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let rows = &surfaces.preview_rows;
    assert!(
        rows.iter()
            .any(|row| row.text.contains("Tip") && row.role == "authored"),
        "Tip seed note should remain: {rows:?}"
    );
    let clip = rows
        .iter()
        .find(|row| row.role == "clip")
        .expect("tip clip row");
    assert!(
        clip.text.starts_with("\t- hello from clipboard"),
        "Tip `%c` nests as unstamped detail: {:?}",
        clip.text
    );
    assert_lands(&surfaces, "under “Tip” · note");
}

#[test]
fn notebook_create_seed_slot_splices_top_notes() {
    let surfaces = assert_four_surfaces(
        "notebooks-create-slot",
        "Keep @dev^nvim@ %n\n- %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, "here, in place of this bullet");
}

#[test]
fn notebook_create_bold_section_slot_lands_under_the_heading() {
    let surfaces = assert_four_surfaces(
        "notebooks-create-keys",
        "Keep @dev^nvim@ %n\n- **Keys**\n  - %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 3,
            kind: "slot".to_string(),
            text: String::new(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let rows = &surfaces.preview_rows;
    let heading = rows
        .iter()
        .position(|row| row.text == "## Keys")
        .expect("Keys heading");
    let clip = rows
        .iter()
        .position(|row| row.role == "clip")
        .expect("section slot clip");
    assert!(heading < clip, "clip must land under ## Keys: {rows:?}");
    assert!(
        rows[clip].text.starts_with("- hello from clipboard"),
        "section slot notes are stamped: {:?}",
        rows[clip].text
    );
    assert_lands(&surfaces, "here, in place of this bullet");
}

#[test]
fn notebook_list_slot_with_children_refuses() {
    let surfaces = assert_four_surfaces(
        "notebooks-slot-children",
        "@dev_tools\n- %c\n  - nested",
        false,
    );
    assert_eq!(surfaces.parse_code.as_deref(), Some("slot_with_children"));
    assert!(!surfaces.sentinel_touched);
}
