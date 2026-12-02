//! Line-owned placements: every `%c` files beneath its own anchor.
//!
//! Grammar 41 scopes `%c` to its physical line. A bullet holding only
//! `%c` is a slot whose clipboard rows replace that bullet; every other
//! line's request nests beneath its anchor's complete authored subtree.
//! Adjacent equal-text anchors stay distinguishable by line.

use super::{assert_four_surfaces, ClipAnchor, Surfaces};

/// The menu names each site's destination, and a new block's clip rows
/// travel in `preview_rows`, never as block-diff rows.
fn assert_lands(surfaces: &Surfaces, destinations: &[&str]) {
    let expected = destinations
        .iter()
        .map(|destination| {
            format!("→ {destination} · `%c3` for the last three clips")
        })
        .collect::<Vec<_>>();
    assert_eq!(surfaces.menu_details, expected);
    assert!(
        surfaces.block_clip_rows.is_empty(),
        "a new block has no block-diff rows: {:?}",
        surfaces.block_clip_rows
    );
}

#[test]
fn child_note_clip_nests_under_the_child() {
    let surfaces = assert_four_surfaces(
        "line-owned-child",
        "Fix thing\n- child note %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "note".to_string(),
            text: "child note".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let rows = &surfaces.preview_rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].role, "parent");
    assert_eq!(rows[0].depth, 0);
    assert_eq!(rows[1].text, "\t- child note");
    assert_eq!(rows[1].role, "authored");
    assert_eq!(rows[2].role, "clip");
    assert_eq!(rows[2].depth, 2);
    assert!(
        rows[2].text.starts_with("\t\t- "),
        "child clip nests under its note: {:?}",
        rows[2].text
    );
    assert_lands(&surfaces, &["under “child note” · note"]);
}

#[test]
fn parent_and_child_clips_keep_their_own_anchors() {
    let surfaces = assert_four_surfaces(
        "line-owned-multi",
        "Fix thing %c\n- child note %c",
        true,
    );
    assert_eq!(surfaces.menu_per_site, vec![None, None]);
    assert_eq!(
        surfaces.parse_anchors,
        vec![
            ClipAnchor {
                line: 1,
                kind: "task".to_string(),
                text: "Fix thing".to_string(),
            },
            ClipAnchor {
                line: 2,
                kind: "note".to_string(),
                text: "child note".to_string(),
            },
        ]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(
        &surfaces,
        &["under “Fix thing” · task", "under “child note” · note"],
    );
}

#[test]
fn slot_splices_at_its_own_position() {
    let surfaces = assert_four_surfaces(
        "line-owned-slot",
        "Fix thing\n- first\n- %c\n- last",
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
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1].text, "\t- first");
    assert_eq!(rows[1].role, "authored");
    assert_eq!(rows[2].role, "clip");
    assert_eq!(rows[2].depth, 1);
    assert_eq!(rows[3].text, "\t- last");
    assert_eq!(rows[3].role, "authored");
    assert_lands(&surfaces, &["here, in place of this bullet"]);
}

#[test]
fn requirement_clip_nests_under_the_requirement() {
    let surfaces =
        assert_four_surfaces("line-owned-req", "Fix thing\n- [ ] Req %c", true);
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "requirement".to_string(),
            text: "[ ] Req".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let rows = &surfaces.preview_rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].text, "\t- [ ] Req");
    assert_eq!(rows[2].role, "clip");
    assert_eq!(rows[2].depth, 2);
    assert_lands(&surfaces, &["under “Req” · requirement"]);
}

#[test]
fn drawer_clip_fills_the_drawer() {
    let surfaces = assert_four_surfaces(
        "line-owned-drawer",
        "Plan trip\n- **Future Work** %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "drawer".to_string(),
            text: "**Future Work**".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let rows = &surfaces.preview_rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].text, "\t- **Future Work**");
    assert_eq!(rows[1].role, "managed");
    assert_eq!(rows[2].role, "clip");
    assert_eq!(rows[2].depth, 2);
    assert_lands(&surfaces, &["into **Future Work**"]);
}

#[test]
fn shortcut_drawer_clip_resolves_the_drawer_title() {
    let surfaces = assert_four_surfaces(
        "line-owned-shortcut-drawer",
        "Plan trip\n- #future-work %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![ClipAnchor {
            line: 2,
            kind: "drawer".to_string(),
            text: "Future Work".to_string(),
        }]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    assert_lands(&surfaces, &["into **Future Work**"]);
}

#[test]
fn equal_text_anchors_stay_distinguishable_by_line() {
    let surfaces = assert_four_surfaces(
        "line-owned-equal-text",
        "Plan\n- same %c\n- same %c",
        true,
    );
    assert_eq!(
        surfaces.parse_anchors,
        vec![
            ClipAnchor {
                line: 2,
                kind: "note".to_string(),
                text: "same".to_string(),
            },
            ClipAnchor {
                line: 3,
                kind: "note".to_string(),
                text: "same".to_string(),
            },
        ]
    );
    assert_eq!(surfaces.parse_anchors, surfaces.clip_anchors);
    let clips: Vec<_> = surfaces
        .preview_rows
        .iter()
        .filter(|row| row.role == "clip")
        .collect();
    assert_eq!(clips.len(), 2, "both equal-text sites clip");
    assert_lands(&surfaces, &["under “same” · note", "under “same” · note"]);
}
