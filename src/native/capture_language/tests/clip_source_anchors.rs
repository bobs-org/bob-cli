//! Grammar-41 line-owned clip collection.
//!
//! `%c` is scoped to its physical line: a bullet holding only `%c` is a
//! slot, and every other line's request stays on its own anchor.

use super::*;

fn public(raw: &str) -> Result<ParsedCaptureText, String> {
    execute(raw)
}

fn line_owned(raw: &str) -> Result<ParsedCaptureText, String> {
    parse_capture_text_line_owned(raw)
}

fn editor_line_owned(raw: &str) -> EditorParse {
    parse_for_editor(raw)
}

#[test]
fn public_same_line_duplicate_uses_per_line_copy() {
    let error = public("body %c %c").expect_err("duplicate");
    assert_eq!(
        error,
        super::super::clip_placement::same_line_clip_duplicate_error()
    );
}

#[test]
fn public_cross_line_clips_are_independent_sites() {
    let parsed = public("@work parent %c\n- child %c").expect("parse");
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
}

#[test]
fn public_child_clip_stays_on_its_own_anchor() {
    let parsed = public("Fix thing\n- child note %c").expect("parse");
    assert_eq!(parsed.clip, None);
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].body, "child note");
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
    assert!(parsed.sub_bullets[0].source.is_some());
    assert!(!parsed.sub_bullets[0].slot);
}

#[test]
fn public_marker_only_bullet_is_a_slot() {
    let parsed = public("Fix thing\n- %c").expect("parse");
    assert_eq!(parsed.clip, None);
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert!(parsed.sub_bullets[0].slot);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
}

#[test]
fn public_slot_with_nested_children_refuses() {
    let error = public("Fix thing\n- %c\n  - nested").expect_err("slot");
    assert_eq!(
        error,
        super::super::clip_placement::slot_with_children_error()
    );
}

#[test]
fn public_percent_n_parent_and_clip_child_compose() {
    let parsed = public("Do work %n\n- context %c").expect("parse");
    assert_eq!(parsed.clip, None);
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
}

#[test]
fn public_escaped_and_mid_line_percent_stay_literal() {
    let parsed = public("body \\%c").expect("escaped");
    assert_eq!(parsed.body, "body %c");
    assert_eq!(parsed.clip, None);

    let parsed = public("save % now").expect("prose");
    assert_eq!(parsed.body, "save % now");
    assert_eq!(parsed.clip, None);
}

#[test]
fn line_owned_parent_clip_stays_on_the_parent() {
    let parsed = line_owned("Fix thing %c\n- child note").expect("parse");
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, None);
    assert!(!parsed.sub_bullets[0].slot);
}

#[test]
fn line_owned_child_clip_does_not_fold_onto_parent() {
    let parsed = line_owned("Fix thing\n- child note %c").expect("parse");
    assert_eq!(parsed.clip, None);
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].body, "child note");
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
    let source = parsed.sub_bullets[0].source.as_ref().expect("source");
    assert_eq!(source.line, 2);
    assert_eq!(source.ordinal, 1);
    assert!(!parsed.sub_bullets[0].slot);
    let lines = super::super::clip_placement::collect_clip_line_sites(
        1,
        0,
        "Fix thing".len(),
        "Fix thing",
        None,
        false,
        &parsed.sub_bullets,
    );
    let kind = parsed.kind.clone();
    let descriptor = super::super::clip_placement::ClipDescriptor {
        kind: &kind,
        parent_body: "Fix thing",
        route: None,
        parent_raw: "Fix thing",
        has_clip: true,
        has_first_level_bullet: true,
        scheduled_offset: None,
        priority_level: None,
        fresh_present: false,
        task_tags: &[],
        task_tag_catalog: crate::native::task_tags::TaskTagCatalog::builtin_ref(
        ),
        is_template: false,
        forced_clip: false,
        is_existing_snooze: false,
        is_relationship_only: false,
        lines: &lines,
    };
    let placements =
        super::super::clip_placement::resolve_line_owned_clips(&descriptor)
            .expect("placements");
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].request, Some(ClipRequest::current()));
    let source = placements[0].source.as_ref().expect("placement source");
    assert_eq!(source.ordinal, 1);
    let anchor = placements[0].anchor.as_ref().expect("anchor");
    assert_eq!(anchor.kind.as_str(), "note");
    assert_eq!(anchor.text, "child note");
    assert_eq!(anchor.line, 2);
    assert_eq!(placements[0].target_label, "under “child note” · note");
}

#[test]
fn line_owned_allows_percent_c_and_percent_c3_on_different_lines() {
    let parsed = line_owned("Fix thing %c\n- child %c3").expect("parse");
    assert_eq!(parsed.clip, Some(ClipRequest::current()));
    assert_eq!(
        parsed.sub_bullets[0].clip,
        Some(ClipRequest::from_count(
            std::num::NonZeroUsize::new(3).expect("3")
        ))
    );
}

#[test]
fn line_owned_same_line_duplicate_uses_per_line_copy() {
    let error = line_owned("body %c %c").expect_err("duplicate");
    assert_eq!(
        error,
        super::super::clip_placement::same_line_clip_duplicate_error()
    );
}

#[test]
fn line_owned_preserves_slots() {
    let parsed = line_owned("Fix thing\n- %c").expect("parse");
    assert_eq!(parsed.clip, None);
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert!(parsed.sub_bullets[0].slot);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
    assert_eq!(parsed.sub_bullets[0].body, "");
}

#[test]
fn line_owned_equal_text_siblings_have_distinct_source_identity() {
    let parsed = line_owned("Fix thing\n- same %c\n- same %c3").expect("parse");
    assert_eq!(parsed.sub_bullets.len(), 2);
    assert_eq!(parsed.sub_bullets[0].body, "same");
    assert_eq!(parsed.sub_bullets[1].body, "same");
    let left = parsed.sub_bullets[0].source.as_ref().expect("left");
    let right = parsed.sub_bullets[1].source.as_ref().expect("right");
    assert_ne!(left, right);
    assert_eq!(left.ordinal, 1);
    assert_eq!(right.ordinal, 2);
    assert_eq!(left.line, 2);
    assert_eq!(right.line, 3);
}

#[test]
fn line_owned_list_header_teaches_per_bullet_clip() {
    let error = line_owned("@notes %c\n- a").expect_err("header");
    assert_eq!(
        error,
        super::super::clip_placement::list_header_clip_error_for("@notes")
    );
}

#[test]
fn line_owned_textless_requirement_needs_its_own_text() {
    let error = line_owned("Fix thing\n- [ ] %c").expect_err("req");
    assert_eq!(
        error,
        super::super::clip_placement::textless_requirement_clip_error()
    );
}

#[test]
fn line_owned_slot_with_nested_children_refuses() {
    let error = line_owned("Fix thing\n- %c\n  - nested").expect_err("slot");
    assert_eq!(
        error,
        super::super::clip_placement::slot_with_children_error()
    );
}

#[test]
fn line_owned_task_minting_list_slot_refuses() {
    let error = line_owned("@dev\n- %c").expect_err("mint");
    assert_eq!(
        error,
        super::super::clip_placement::task_minting_slot_error()
    );
}

#[test]
fn line_owned_unicode_spans_index_the_draft() {
    let raw = "Café %c\n- naïve note %c3";
    let parsed = line_owned(raw).expect("parse");
    assert_eq!(parsed.body, "Café");
    let source = parsed.sub_bullets[0].source.as_ref().expect("source");
    assert_eq!(&raw[source.start..source.end], "- naïve note %c3");
    assert_eq!(source.line, 2);
}

#[test]
fn line_owned_blank_lines_keep_per_item_clips() {
    let items = parse_capture_draft_line_owned("Fix thing %c\n\nOther %c3")
        .expect("draft");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].line_start, 1);
    assert_eq!(items[1].line_start, 3);
    assert!(items[0].end > items[0].start);
    assert_eq!(items[0].parsed.clip, Some(ClipRequest::current()));
    assert_eq!(
        items[1].parsed.clip,
        Some(ClipRequest::from_count(
            std::num::NonZeroUsize::new(3).expect("3")
        ))
    );
}

#[test]
fn line_owned_list_expansion_keeps_per_bullet_clips() {
    let items =
        parse_capture_draft_line_owned("@dev\n- a %c\n- b %c3").expect("draft");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].parsed.clip, Some(ClipRequest::current()));
    assert_eq!(
        items[1].parsed.clip,
        Some(ClipRequest::from_count(
            std::num::NonZeroUsize::new(3).expect("3")
        ))
    );
    assert!(items[0]
        .parsed
        .sub_bullets
        .iter()
        .all(|bullet| bullet.clip.is_none()));
    assert!(items[1]
        .parsed
        .sub_bullets
        .iter()
        .all(|bullet| bullet.clip.is_none()));
}

#[test]
fn editor_line_owned_keeps_child_clip_and_source() {
    let parsed = editor_line_owned("Fix thing\n- child note %c");
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
    assert!(parsed.sub_bullets[0].source.is_some());
    assert!(!codes(&parsed).contains(&"duplicate_capture_marker"));
}

#[test]
fn editor_line_owned_same_line_duplicate_uses_per_line_copy() {
    let parsed = editor_line_owned("body %c %c");
    assert!(codes(&parsed).contains(&"duplicate_capture_marker"));
    assert!(parsed.diagnostics.iter().any(|diagnostic| {
        diagnostic.message
            == super::super::clip_placement::same_line_clip_duplicate_error()
    }));
}

#[test]
fn editor_public_same_line_duplicate_uses_per_line_copy() {
    let parsed = editor("body %c %c");
    assert!(codes(&parsed).contains(&"duplicate_capture_marker"));
    assert!(parsed.diagnostics.iter().any(|diagnostic| {
        diagnostic.message
            == super::super::clip_placement::same_line_clip_duplicate_error()
    }));
}

#[test]
fn editor_public_keeps_slots_and_child_clips() {
    let parsed = editor("Fix thing\n- child note %c");
    assert_eq!(parsed.sub_bullets.len(), 1);
    assert_eq!(parsed.sub_bullets[0].clip, Some(ClipRequest::current()));
    assert!(parsed.sub_bullets[0].source.is_some());
    let slot = editor("Fix thing\n- %c");
    assert!(
        slot.sub_bullets.iter().any(|bullet| bullet.slot),
        "{:?}",
        slot.sub_bullets
    );
}

#[test]
fn clip_anchor_kinds_are_wire_stable() {
    assert_eq!(ClipAnchorKind::Task.as_str(), "task");
    assert_eq!(ClipAnchorKind::Note.as_str(), "note");
    assert_eq!(ClipAnchorKind::Requirement.as_str(), "requirement");
    assert_eq!(ClipAnchorKind::Drawer.as_str(), "drawer");
    assert_eq!(ClipAnchorKind::ExistingTask.as_str(), "existing_task");
    assert_eq!(ClipAnchorKind::Slot.as_str(), "slot");
    assert_eq!(ClipAnchorKind::WorkLog.as_str(), "work_log");
    let anchor = ClipAnchor {
        line: 1,
        kind: ClipAnchorKind::Note,
        text: "child".to_string(),
    };
    assert_eq!(anchor.kind.as_str(), "note");
    let source = ClipSourceIdentity {
        line: 2,
        start: 0,
        end: 1,
        ordinal: 1,
    };
    assert_eq!(source.ordinal, 1);
}
