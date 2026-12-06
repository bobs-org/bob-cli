//! Track model: which Choices fields mint stored track pages, which records
//! belong to each track, and how a track file is identified by path.
//!
//! Pure projections only: the path predicates below stat `<stem>.md`, but
//! nothing here reads or writes a track. `tracks_sync` plans the writes
//! that `bob albums sync` commits; `track_render` renders the bytes.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use super::{grouping::GroupingRecord, TrackSelection};
use crate::native::{
    albums::AlbumDeclaration,
    records::{
        schema::{
            validate_literal_values, FieldKind, RecordScalar, RecordValue,
        },
        IndexedFieldValue,
    },
};

#[path = "track_render.rs"]
mod render;
pub(crate) use render::{
    chapter_children, classify_orphan, classify_track, render_track_with_cache,
    track_alias, track_choice_description, track_membership_grouping,
    track_tally_head, TrackBodyCache, TrackState,
};

/// One declared track value plus its member records in canonical walk order.
///
/// `members` is inclusive: every record whose validated value is the page's
/// choice or any descendant (scalar outline fields only; list fields keep
/// today's direct behaviour). `direct_members` holds only the records whose
/// value is exactly the page's choice. A parent chapter renders those first,
/// then each subtrack as a nested section assembled from source records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackMembership {
    pub(crate) field: String,
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) members: Vec<GroupingRecord>,
    pub(crate) direct_members: Vec<GroupingRecord>,
}

/// Choices fields that mint tracks, in schema order: every Choices field by
/// default, the valid listed entries for an explicit list, and none when
/// tracks are off or held.
pub(crate) fn effective_track_fields(
    declaration: &AlbumDeclaration,
) -> Vec<&crate::native::records::schema::RecordField> {
    let Some(record_type) = declaration.record_type.as_ref() else {
        return Vec::new();
    };
    match &declaration.tracks {
        TrackSelection::Default => record_type
            .fields
            .iter()
            .filter(|field| matches!(&field.kind, FieldKind::Choices(_)))
            .collect(),
        TrackSelection::Listed(keys) => record_type
            .fields
            .iter()
            .filter(|field| {
                matches!(&field.kind, FieldKind::Choices(_))
                    && keys.iter().any(|key| key == &field.key)
            })
            .collect(),
        TrackSelection::Off | TrackSelection::Invalid => Vec::new(),
    }
}

/// Whether a declared choice key is safe to use as a track filename.
/// Unsafe when it is empty or over 64 bytes, contains a path separator,
/// reserved character, or control character, starts with a dot, is `.` or
/// `..`, ends with a space or dot, ends with `.md` (ASCII case-insensitive),
/// or has an ASCII case-twin among the same field's keys.
pub(crate) fn track_key_is_path_safe(
    field: &crate::native::records::schema::RecordField,
    key: &str,
) -> bool {
    if key.is_empty() || key.len() > 64 {
        return false;
    }
    if key == "." || key == ".." {
        return false;
    }
    if key.starts_with('.') {
        return false;
    }
    if key.ends_with(' ') || key.ends_with('.') {
        return false;
    }
    if key.len() >= 3 && key[key.len() - 3..].eq_ignore_ascii_case(".md") {
        return false;
    }
    if key.bytes().any(|byte| {
        byte < 0x20
            || byte == 0x7f
            || matches!(
                byte,
                b'/' | b'\\'
                    | b':'
                    | b'*'
                    | b'?'
                    | b'"'
                    | b'<'
                    | b'>'
                    | b'|'
                    | b'#'
                    | b'['
                    | b']'
            )
    }) {
        return false;
    }
    // One segment only: no separators survived the byte check, but reject
    // anything the path printer would split.
    if key.split('/').count() != 1 {
        return false;
    }
    let FieldKind::Choices(choices) = &field.kind else {
        return false;
    };
    if !choices.iter().any(|choice| choice.value == key) {
        return false;
    }
    choices
        .iter()
        .filter(|choice| choice.value.eq_ignore_ascii_case(key))
        .count()
        <= 1
}

/// The nearest path-unsafe ancestor of `key` through declared `parent`
/// links (root first walk, iterative with a visited set). Returns the
/// ancestor's key when one exists, `Some(key)` when the key itself is
/// unsafe, and `None` when the whole chain is safe.
pub(crate) fn unsafe_outline_ancestor(
    field: &crate::native::records::schema::RecordField,
    key: &str,
) -> Option<String> {
    use crate::native::records::schema::effective_choice_parent;
    let FieldKind::Choices(choices) = &field.kind else {
        return None;
    };
    let by_key: std::collections::HashMap<&str, &str> = choices
        .iter()
        .map(|choice| {
            (
                choice.value.as_str(),
                effective_choice_parent(choice).unwrap_or(""),
            )
        })
        .collect();
    // Own key first: report itself when directly unsafe.
    if !track_key_is_path_safe(field, key) {
        // Distinguish "itself unsafe" from "descends from unsafe" by
        // checking ancestors first: when an ancestor is also unsafe, name
        // the ancestor (the root cause).
        let mut cursor = by_key.get(key).copied().unwrap_or("");
        let mut visited = std::collections::HashSet::new();
        visited.insert(key.to_owned());
        while !cursor.is_empty() {
            if !visited.insert(cursor.to_owned()) {
                break;
            }
            // Ancestor safety ignores the descendant's twin check: ask
            // whether the ancestor key itself is path-safe.
            if !track_key_is_path_safe(field, cursor) {
                return Some(cursor.to_owned());
            }
            cursor = by_key.get(cursor).copied().unwrap_or("");
        }
        return Some(key.to_owned());
    }
    // Own key is safe; walk ancestors for an unsafe one.
    let mut cursor = by_key.get(key).copied().unwrap_or("");
    let mut visited = std::collections::HashSet::new();
    visited.insert(key.to_owned());
    while !cursor.is_empty() {
        if !visited.insert(cursor.to_owned()) {
            break;
        }
        if !track_key_is_path_safe(field, cursor) {
            return Some(cursor.to_owned());
        }
        cursor = by_key.get(cursor).copied().unwrap_or("");
    }
    None
}

/// Effective track safety: the key itself is path-safe and no declared
/// ancestor is path-unsafe. A descendant of a path-unsafe choice is itself
/// skipped as unsafe.
pub(crate) fn track_key_is_effectively_safe(
    field: &crate::native::records::schema::RecordField,
    key: &str,
) -> bool {
    if !track_key_is_path_safe(field, key) {
        return false;
    }
    unsafe_outline_ancestor(field, key).is_none()
}

/// Project one entry per declared value of every effective field (empty
/// values included; path-unsafe keys skipped), with members filtered from
/// the album's canonical walk order (`walk_order` holds member paths in
/// `walk::project_walk` slot order). A record joins a track when its
/// validated value equals the key (scalar) or its validated list contains
/// it (list, deduplicated); unparseable or undeclared values join nothing,
/// and a record invalid in an unrelated field still joins through the
/// fields that validate.
///
/// Scalar outline fields mint inclusive members: every record whose value
/// is the key or any descendant, in pre-order. List fields keep today's
/// direct behaviour. Entries follow field schema order, then pre-order
/// within each field (declared order for flat fields).
pub(crate) fn project_track_membership(
    declaration: &AlbumDeclaration,
    fields: &[&crate::native::records::schema::RecordField],
    records: &[GroupingRecord],
    walk_order: &[String],
) -> Vec<TrackMembership> {
    let position: HashMap<&str, usize> = walk_order
        .iter()
        .enumerate()
        .map(|(index, path)| (path.as_str(), index))
        .collect();
    let mut out = Vec::new();
    for field in fields {
        let FieldKind::Choices(_) = &field.kind else {
            continue;
        };
        let outline = declaration.effective_outline(&field.key);
        // Pre-order within the field: outline pre-order when nested,
        // declared choice order when flat.
        let ordered: Vec<(String, String)> = match outline {
            Some(outline) if !field.list => outline
                .preorder()
                .iter()
                .map(|node| (node.key.clone(), node.label.clone()))
                .collect(),
            _ => match &field.kind {
                FieldKind::Choices(choices) => choices
                    .iter()
                    .map(|choice| (choice.value.clone(), choice.label.clone()))
                    .collect(),
                _ => Vec::new(),
            },
        };
        for (key, label) in ordered {
            if !track_key_is_effectively_safe(field, &key) {
                continue;
            }
            let mut direct_members: Vec<GroupingRecord> = records
                .iter()
                .filter(|record| record_joins_track(field, record, &key))
                .cloned()
                .collect();
            let mut members: Vec<GroupingRecord> = match outline {
                Some(outline) if !field.list => records
                    .iter()
                    .filter(|record| {
                        record_joins_track_inclusive(
                            declaration,
                            field,
                            outline,
                            record,
                            &key,
                        )
                    })
                    .cloned()
                    .collect(),
                _ => direct_members.clone(),
            };
            for members in [&mut members, &mut direct_members] {
                members.sort_by(|left, right| {
                    position
                        .get(left.path.as_str())
                        .copied()
                        .unwrap_or(usize::MAX)
                        .cmp(
                            &position
                                .get(right.path.as_str())
                                .copied()
                                .unwrap_or(usize::MAX),
                        )
                        .then_with(|| {
                            crate::native::albums::grouping::title_order(
                                left, right,
                            )
                        })
                });
            }
            out.push(TrackMembership {
                field: field.key.clone(),
                value: key,
                label,
                members,
                direct_members,
            });
        }
    }
    out
}

/// The record's validated scalar choice for `field`, when it holds one.
fn record_scalar_choice(
    field: &crate::native::records::schema::RecordField,
    record: &GroupingRecord,
) -> Option<String> {
    let (_, value) =
        record.fields.iter().find(|(name, _)| name == &field.key)?;
    let IndexedFieldValue::Scalar(text) = value else {
        return None;
    };
    if text.trim().is_empty() {
        return None;
    }
    let today = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let validated =
        validate_literal_values(field, &vec![text.clone()], today).ok()?;
    match validated {
        RecordValue::Scalar(RecordScalar::Choice(choice)) => Some(choice),
        _ => None,
    }
}

/// Whether one record belongs to one track value inclusively: its scalar
/// value is the key or any descendant of the key in `outline`. List fields
/// never use this path; they keep direct membership.
fn record_joins_track_inclusive(
    _declaration: &AlbumDeclaration,
    _field: &crate::native::records::schema::RecordField,
    outline: &crate::native::records::choice_outline::ChoiceOutline,
    record: &GroupingRecord,
    key: &str,
) -> bool {
    let Some(value) = record_scalar_choice(_field, record) else {
        return false;
    };
    if value == key {
        return true;
    }
    outline.is_descendant(&value, key)
}

/// Whether one record belongs to one track value: its stored value for the
/// field validates and equals (scalar) or contains (list) the key.
fn record_joins_track(
    field: &crate::native::records::schema::RecordField,
    record: &GroupingRecord,
    key: &str,
) -> bool {
    let Some((_, value)) =
        record.fields.iter().find(|(name, _)| name == &field.key)
    else {
        return false;
    };
    let raw: Vec<String> = match value {
        IndexedFieldValue::Scalar(text) if !text.trim().is_empty() => {
            vec![text.clone()]
        }
        IndexedFieldValue::List(items) if field.list => items
            .iter()
            .filter(|item| !item.trim().is_empty())
            .cloned()
            .collect(),
        IndexedFieldValue::Scalar(_)
        | IndexedFieldValue::List(_)
        | IndexedFieldValue::Null
        | IndexedFieldValue::Unsupported => return false,
    };
    if raw.is_empty() {
        return false;
    }
    // Stored members are already delimited; literal semantics keep a member
    // such as "Science, fiction" intact.
    let today = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch");
    let Ok(validated) = validate_literal_values(field, &raw, today) else {
        return false;
    };
    match validated {
        RecordValue::Scalar(RecordScalar::Choice(choice)) => choice == key,
        RecordValue::List(values) => values.iter().any(|scalar| {
            matches!(scalar, RecordScalar::Choice(choice) if choice == key)
        }),
        _ => false,
    }
}

/// Canonical track path: `<stem>/tracks/<field>/<key>.md` for roots and
/// `<stem>/tracks/<field>/<ancestors…>/<key>.md` for subtracks. `ancestors`
/// are choice keys, root first.
pub(crate) fn track_path(
    stem: &str,
    field: &str,
    ancestors: &[String],
    key: &str,
) -> PathBuf {
    let mut path = PathBuf::from(format!("{stem}/tracks/{field}"));
    for ancestor in ancestors {
        path.push(ancestor);
    }
    path.push(format!("{key}.md"));
    path
}

/// Vault-relative link target for a track page (no `.md` suffix), mirroring
/// [`track_path`] without the file extension.
pub(crate) fn track_link(
    stem: &str,
    field: &str,
    ancestors: &[String],
    key: &str,
) -> String {
    let mut link = format!("{stem}/tracks/{field}");
    for ancestor in ancestors {
        link.push('/');
        link.push_str(ancestor);
    }
    link.push('/');
    link.push_str(key);
    link
}

/// Ancestor keys for a track value, root first; empty for roots and flat
/// fields. Falls back to no ancestors when the outline is absent.
pub(crate) fn track_ancestors(
    declaration: &AlbumDeclaration,
    field_key: &str,
    key: &str,
) -> Vec<String> {
    declaration
        .effective_outline(field_key)
        .and_then(|outline| outline.node(key))
        .map(|node| node.ancestors.clone())
        .unwrap_or_default()
}

/// Whether a vault-relative path sits under a root album's `tracks/`
/// directory: exactly `<stem>/tracks/…` where `is_album_stem(stem)` holds.
/// Never matches a directory merely named `tracks` elsewhere.
pub(crate) fn is_album_tracks_path(
    path: &Path,
    is_album_stem: impl Fn(&str) -> bool,
) -> bool {
    let mut components = path.components();
    let (Some(first), Some(second)) = (components.next(), components.next())
    else {
        return false;
    };
    let (Some(first), Some(second)) =
        (first.as_os_str().to_str(), second.as_os_str().to_str())
    else {
        return false;
    };
    second == "tracks" && is_album_stem(first)
}

/// Vault-filesystem version of [`is_album_tracks_path`]: exactly
/// `<stem>/tracks/…` where `<stem>.md` exists at the vault root. Walkers
/// that hold the vault root but no album registry use this to skip track
/// files and prune track directories without extra reads per file beyond
/// the one `<stem>.md` stat on `tracks/` candidates.
pub(crate) fn is_album_tracks_path_in_vault(
    vault_root: &Path,
    relative_path: &Path,
) -> bool {
    is_album_tracks_path(relative_path, |stem| {
        vault_root.join(format!("{stem}.md")).is_file()
    })
}

/// Whether a vault-relative directory is or sits under a root album's
/// `tracks/` directory. Walkers prune these directories so track files
/// are never opened.
pub(crate) fn is_album_tracks_dir_in_vault(
    vault_root: &Path,
    relative_dir: &Path,
) -> bool {
    let mut components = relative_dir.components();
    let (Some(first), Some(second)) = (components.next(), components.next())
    else {
        return false;
    };
    let (Some(first), Some(second)) =
        (first.as_os_str().to_str(), second.as_os_str().to_str())
    else {
        return false;
    };
    if second != "tracks" {
        return false;
    }
    vault_root.join(format!("{first}.md")).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::albums::parse_album_declaration;

    const SCHEMA: &str = concat!(
        "---\n",
        "type: [[album]]\n",
        "record:\n",
        "  noun: spot\n",
        "  fields:\n",
        "    status: {values: {to_try: To try, liked: Liked}}\n",
        "    slot: {list: true, values: {morning: Morning, evening: Evening}}\n",
        "    note: {}\n",
        "---\n",
    );

    fn track_album(extra: &str) -> AlbumDeclaration {
        let text = SCHEMA.replacen("---\n", &format!("---\n{extra}"), 1);
        parse_album_declaration(Path::new("eat.md"), &text)
            .expect("album declaration")
    }

    fn record(
        stem: &str,
        title: &str,
        fields: Vec<(&str, IndexedFieldValue)>,
    ) -> GroupingRecord {
        GroupingRecord {
            path: format!("eat/{stem}.md"),
            stem: stem.to_owned(),
            title: title.to_owned(),
            created: None,
            fields: fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        }
    }

    fn scalar(value: &str) -> IndexedFieldValue {
        IndexedFieldValue::Scalar(value.to_owned())
    }

    fn list(values: &[&str]) -> IndexedFieldValue {
        IndexedFieldValue::List(
            values.iter().map(|value| (*value).to_owned()).collect(),
        )
    }

    #[test]
    fn default_tracks_every_choices_field_in_schema_order() {
        let declaration = track_album("");
        assert_eq!(declaration.tracks, TrackSelection::Default);
        assert!(!declaration.tracks_authored);
        let fields = effective_track_fields(&declaration);
        assert_eq!(
            fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            ["status", "slot"]
        );
        assert!(fields.iter().any(|field| field.list));
    }

    #[test]
    fn listed_selection_keeps_schema_order_and_drops_invalid_entries() {
        let declaration = track_album("tracks: [slot, status]\n");
        assert_eq!(
            declaration.tracks,
            TrackSelection::Listed(vec![
                "slot".to_owned(),
                "status".to_owned()
            ])
        );
        assert!(declaration.tracks_authored);
        // Effective order follows the schema, not the authored order.
        let fields = effective_track_fields(&declaration);
        assert_eq!(
            fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            ["status", "slot"]
        );

        let mixed = track_album("tracks: [missing, note, status]\n");
        assert_eq!(
            mixed.tracks,
            TrackSelection::Listed(vec!["status".to_owned()])
        );
        assert!(mixed
            .findings
            .iter()
            .any(|finding| finding.code == "album_tracks_invalid"
                && finding.key_path.as_deref() == Some("tracks.missing")));
        // `note` is text, not choices.
        assert!(mixed
            .findings
            .iter()
            .any(|finding| finding.code == "album_tracks_invalid"
                && finding.key_path.as_deref() == Some("tracks.note")));
        let fields = effective_track_fields(&mixed);
        assert_eq!(
            fields
                .iter()
                .map(|field| field.key.as_str())
                .collect::<Vec<_>>(),
            ["status"]
        );
    }

    #[test]
    fn off_and_invalid_hold_every_track() {
        let off = track_album("tracks: false\n");
        assert_eq!(off.tracks, TrackSelection::Off);
        assert!(off.tracks_authored);
        assert!(effective_track_fields(&off).is_empty());

        for shape in [
            "tracks: status\n",
            "tracks: 42\n",
            "tracks: {status: true}\n",
            "tracks:\n",
            "tracks: [status, 42]\n",
        ] {
            let held = track_album(shape);
            assert_eq!(held.tracks, TrackSelection::Invalid, "{shape}");
            assert!(held.tracks_authored, "{shape}");
            assert!(effective_track_fields(&held).is_empty(), "{shape}");
            let finding = held
                .findings
                .iter()
                .find(|finding| finding.code == "album_tracks_invalid")
                .unwrap_or_else(|| panic!("{shape}: {:?}", held.findings));
            assert_eq!(finding.key_path.as_deref(), Some("tracks"));
        }
    }

    #[test]
    fn path_safe_keys_pass_and_reserved_or_twin_keys_fail() {
        let declaration = track_album("");
        let record_type = declaration.record_type.as_ref().unwrap();
        let field = record_type.field("status").unwrap();
        assert!(track_key_is_path_safe(field, "to_try"));
        assert!(track_key_is_path_safe(field, "liked"));
        let long = "x".repeat(65);
        let mut unsafe_keys = vec![
            "",
            "a/b",
            "a\\b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a#b",
            "a[b",
            "a]b",
            "a\tb",
            ".hidden",
            ".",
            "..",
            "trailing ",
            "trailing.",
        ];
        unsafe_keys.push(long.as_str());
        for unsafe_key in unsafe_keys {
            assert!(
                !track_key_is_path_safe(field, unsafe_key),
                "{unsafe_key:?}"
            );
        }
        // Undeclared keys never mint tracks.
        assert!(!track_key_is_path_safe(field, "missing"));

        let twinned = parse_album_declaration(
            Path::new("eat.md"),
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status: {values: {Liked: A, liked: B}}\n---\n",
        )
        .unwrap();
        let record_type = twinned.record_type.as_ref().unwrap();
        let field = record_type.field("status").unwrap();
        assert!(!track_key_is_path_safe(field, "Liked"));
        assert!(!track_key_is_path_safe(field, "liked"));
        assert!(
            twinned
                .findings
                .iter()
                .filter(|finding| finding.code == "album_track_key_unsafe")
                .count()
                >= 2
        );
        let finding = twinned
            .findings
            .iter()
            .find(|finding| finding.code == "album_track_key_unsafe")
            .unwrap();
        assert_eq!(
            finding.key_path.as_deref(),
            Some("record.fields.status.values.Liked")
                .or(Some("record.fields.status.values.liked"))
        );
    }

    #[test]
    fn md_suffix_keys_are_path_unsafe() {
        let declaration = parse_album_declaration(
            Path::new("eat.md"),
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status: {values: {foo: Foo, bar: Bar}}\n---\n",
        )
        .unwrap();
        let record_type = declaration.record_type.as_ref().unwrap();
        let field = record_type.field("status").unwrap();
        assert!(track_key_is_path_safe(field, "foo"));
        // Suffix check is ASCII case-insensitive.
        for unsafe_key in ["foo.md", "foo.MD", "foo.Md", "a.Md"] {
            // Undeclared keys are unsafe regardless; declare them first.
            let declared = parse_album_declaration(
                Path::new("eat.md"),
                &format!(
                    "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status: {{values: {{{unsafe_key}: Label, ok: Ok}}}}\n---\n"
                ),
            )
            .unwrap();
            let record_type = declared.record_type.as_ref().unwrap();
            let field = record_type.field("status").unwrap();
            assert!(
                !track_key_is_path_safe(field, unsafe_key),
                "{unsafe_key:?}"
            );
            assert!(
                !track_key_is_effectively_safe(field, unsafe_key),
                "{unsafe_key:?}"
            );
        }
    }

    #[test]
    fn descendant_of_unsafe_ancestor_is_skipped_as_unsafe() {
        let declaration = parse_album_declaration(
            Path::new("eat.md"),
            "---\ntype: [[album]]\nrecord:\n  noun: spot\n  fields:\n    status:\n      values:\n        ok: Ok\n        bad.md: Bad\n        child: {label: Child, parent: bad.md}\n        grandchild: {label: Grandchild, parent: child}\n---\n",
        )
        .unwrap();
        let record_type = declaration.record_type.as_ref().unwrap();
        let field = record_type.field("status").unwrap();
        // The unsafe ancestor itself is refused.
        assert!(!track_key_is_effectively_safe(field, "bad.md"));
        // Safe-looking descendants are still skipped, naming the ancestor.
        assert!(!track_key_is_effectively_safe(field, "child"));
        assert!(!track_key_is_effectively_safe(field, "grandchild"));
        assert_eq!(
            unsafe_outline_ancestor(field, "child").as_deref(),
            Some("bad.md")
        );
        assert_eq!(
            unsafe_outline_ancestor(field, "grandchild").as_deref(),
            Some("bad.md")
        );
        assert!(track_key_is_effectively_safe(field, "ok"));
        // Findings name the unsafe ancestor for descendants.
        let unsafe_findings: Vec<_> = declaration
            .findings
            .iter()
            .filter(|finding| finding.code == "album_track_key_unsafe")
            .collect();
        assert!(unsafe_findings.len() >= 3);
        assert!(
            unsafe_findings
                .iter()
                .any(|finding| finding.message.contains("bad.md")),
            "{:?}",
            unsafe_findings
                .iter()
                .map(|finding| &finding.message)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn scalar_and_list_membership_follow_validated_values() {
        let declaration = track_album("");
        let fields = effective_track_fields(&declaration);
        let status = fields.iter().find(|field| field.key == "status").unwrap();
        let slot = fields.iter().find(|field| field.key == "slot").unwrap();
        let records = vec![
            record("a", "A", vec![("status", scalar("liked"))]),
            record(
                "b",
                "B",
                vec![
                    ("status", scalar("to_try")),
                    ("slot", list(&["morning", "evening"])),
                ],
            ),
            record("c", "C", vec![("status", scalar("nope"))]),
            record("d", "D", vec![("slot", list(&["morning", "morning"]))]),
            record("e", "E", vec![]),
            // Invalid in an unrelated field still joins through status.
            record(
                "f",
                "F",
                vec![("status", scalar("liked")), ("slot", list(&["bogus"]))],
            ),
        ];
        let order: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let membership = project_track_membership(
            &declaration,
            &[status, slot],
            &records,
            &order,
        );

        let liked = membership
            .iter()
            .find(|entry| entry.field == "status" && entry.value == "liked")
            .unwrap();
        assert_eq!(
            liked
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["a", "f"]
        );
        let morning = membership
            .iter()
            .find(|entry| entry.field == "slot" && entry.value == "morning")
            .unwrap();
        // One record lands on both list tracks; duplicates join once.
        assert_eq!(
            morning
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["b", "d"]
        );
        let evening = membership
            .iter()
            .find(|entry| entry.field == "slot" && entry.value == "evening")
            .unwrap();
        assert_eq!(
            evening
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        // Every declared value gets an entry, empty ones included.
        assert_eq!(membership.len(), 4);
        let to_try = membership
            .iter()
            .find(|entry| entry.field == "status" && entry.value == "to_try")
            .unwrap();
        assert_eq!(to_try.label, "To try");
        assert_eq!(to_try.members.len(), 1);
    }

    #[test]
    fn members_follow_walk_order_not_title_order() {
        let declaration = track_album("");
        let fields = effective_track_fields(&declaration);
        let status = fields.iter().find(|field| field.key == "status").unwrap();
        let records = vec![
            record("b", "Zebra", vec![("status", scalar("liked"))]),
            record("a", "Apple", vec![("status", scalar("liked"))]),
            record("c", "Mango", vec![("status", scalar("liked"))]),
        ];
        // Walk order disagrees with title order.
        let order = vec![
            "eat/c.md".to_owned(),
            "eat/a.md".to_owned(),
            "eat/b.md".to_owned(),
        ];
        let membership =
            project_track_membership(&declaration, &[status], &records, &order);
        let liked = membership
            .iter()
            .find(|entry| entry.value == "liked")
            .unwrap();
        assert_eq!(
            liked
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
    }

    #[test]
    fn members_follow_project_walk_slot_order() {
        use crate::native::albums::walk::{project_walk, walk_field};

        let text = SCHEMA.replacen("---\n", "---\nwalk_by: status\n", 1);
        let declaration =
            parse_album_declaration(Path::new("eat.md"), &text).unwrap();
        let records = vec![
            record("b", "Bravo", vec![("status", scalar("liked"))]),
            record("a", "Alpha", vec![("status", scalar("liked"))]),
            record("c", "Charlie", vec![("status", scalar("to_try"))]),
        ];
        let projection = project_walk(&records, walk_field(&declaration));
        // `to_try` sorts before `liked` (declared order), so Charlie leads.
        let order: Vec<String> = projection
            .slots
            .iter()
            .map(|slot| slot.member.path.clone())
            .collect();
        assert_eq!(order[0], "eat/c.md");
        let fields = effective_track_fields(&declaration);
        let status = fields.iter().find(|field| field.key == "status").unwrap();
        let membership =
            project_track_membership(&declaration, &[status], &records, &order);
        let liked = membership
            .iter()
            .find(|entry| entry.value == "liked")
            .unwrap();
        assert_eq!(
            liked
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn track_members_follow_outline_preorder_walk() {
        use crate::native::albums::walk::{
            project_walk_with_outline, walk_field,
        };

        let markdown = "---\ntype: [[album]]\nwalk_by: section\nrecord:\n  noun: spot\n  fields:\n    status: {values: {to_try: To try, liked: Liked}}\n    section:\n      values:\n        child: {label: Child, parent: branch}\n        root_two: Root Two\n        branch: Branch\n        root_one: Root One\n---\n";
        let declaration =
            parse_album_declaration(Path::new("eat.md"), markdown).unwrap();
        let records = vec![
            record(
                "branch",
                "Z Branch",
                vec![
                    ("status", scalar("liked")),
                    ("section", scalar("branch")),
                ],
            ),
            record(
                "child",
                "A Child",
                vec![("status", scalar("liked")), ("section", scalar("child"))],
            ),
            record(
                "root_one",
                "Root One",
                vec![
                    ("status", scalar("liked")),
                    ("section", scalar("root_one")),
                ],
            ),
            record(
                "root_two",
                "Root Two",
                vec![
                    ("status", scalar("liked")),
                    ("section", scalar("root_two")),
                ],
            ),
        ];
        let outline = declaration.effective_outline("section");
        let walk = project_walk_with_outline(
            &records,
            walk_field(&declaration),
            outline,
        );
        let order: Vec<String> = walk
            .slots
            .iter()
            .map(|slot| slot.member.path.clone())
            .collect();
        assert_eq!(
            order,
            [
                "eat/root_two.md",
                "eat/branch.md",
                "eat/child.md",
                "eat/root_one.md",
            ]
        );
        let status = declaration
            .record_type
            .as_ref()
            .unwrap()
            .field("status")
            .unwrap();
        let liked =
            project_track_membership(&declaration, &[status], &records, &order)
                .into_iter()
                .find(|track| track.value == "liked")
                .unwrap();
        assert_eq!(
            liked
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["root_two", "branch", "child", "root_one"]
        );
    }

    #[test]
    fn canonical_track_path_is_album_tracks_field_key() {
        assert_eq!(
            track_path("eat", "status", &[], "liked"),
            PathBuf::from("eat/tracks/status/liked.md")
        );
        assert_eq!(
            track_path("eat", "section", &["what".to_owned()], "macros"),
            PathBuf::from("eat/tracks/section/what/macros.md")
        );
        assert_eq!(
            track_link("eat", "section", &["what".to_owned()], "macros"),
            "eat/tracks/section/what/macros"
        );
    }

    #[test]
    fn nested_outline_mints_preorder_inclusive_membership() {
        let declaration = parse_album_declaration(
            Path::new("eat.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "record:\n",
                "  noun: spot\n",
                "  fields:\n",
                "    section:\n",
                "      label: Section\n",
                "      values:\n",
                "        intro: Intro\n",
                "        what: What\n",
                "        macros: {label: Macros, parent: what}\n",
                "        tools: {label: Tools, parent: what}\n",
                "        automation: {label: Automation, parent: macros}\n",
                "---\n",
            ),
        )
        .expect("nested album");
        assert!(!declaration.is_outline_held("section"));
        let outline =
            declaration.effective_outline("section").expect("outlined");
        assert!(outline.has_nesting());
        let fields = effective_track_fields(&declaration);
        let section = fields
            .iter()
            .find(|field| field.key == "section")
            .expect("section field");
        let records = vec![
            record("r_intro", "Intro", vec![("section", scalar("intro"))]),
            record("r_what", "What", vec![("section", scalar("what"))]),
            record("r_macros", "Macros", vec![("section", scalar("macros"))]),
            record("r_tools", "Tools", vec![("section", scalar("tools"))]),
            record("r_auto", "Auto", vec![("section", scalar("automation"))]),
        ];
        let order: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let membership = project_track_membership(
            &declaration,
            &[section],
            &records,
            &order,
        );
        // Pre-order: intro, what, macros, automation, tools.
        assert_eq!(
            membership
                .iter()
                .map(|entry| entry.value.as_str())
                .collect::<Vec<_>>(),
            ["intro", "what", "macros", "automation", "tools"]
        );
        let by_key = |key: &str| {
            membership.iter().find(|entry| entry.value == key).unwrap()
        };
        // Inclusive members plus a direct count, in album walk order.
        assert_eq!(
            by_key("what")
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["r_what", "r_macros", "r_tools", "r_auto"]
        );
        assert_eq!(by_key("what").direct_members.len(), 1);
        assert_eq!(
            by_key("macros")
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["r_macros", "r_auto"]
        );
        assert_eq!(by_key("macros").direct_members.len(), 1);
        assert_eq!(by_key("automation").direct_members.len(), 1);
        assert_eq!(
            by_key("automation")
                .members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["r_auto"]
        );
        // Direct bodies stay direct-only.
        assert_eq!(
            by_key("what")
                .direct_members
                .iter()
                .map(|member| member.stem.as_str())
                .collect::<Vec<_>>(),
            ["r_what"]
        );
        // Nested paths encode ancestry.
        assert_eq!(
            track_path(
                "eat",
                "section",
                &track_ancestors(&declaration, "section", "automation"),
                "automation",
            ),
            PathBuf::from("eat/tracks/section/what/macros/automation.md")
        );
        assert_eq!(
            track_ancestors(&declaration, "section", "automation"),
            vec!["what".to_owned(), "macros".to_owned()]
        );
        assert!(track_ancestors(&declaration, "section", "intro").is_empty());
    }

    #[test]
    fn list_fields_keep_direct_membership_when_outlined() {
        // `parent` on a list field holds the outline, so the field reads
        // flat and keeps today's direct behaviour.
        let declaration = parse_album_declaration(
            Path::new("eat.md"),
            concat!(
                "---\n",
                "type: [[album]]\n",
                "record:\n",
                "  noun: spot\n",
                "  fields:\n",
                "    slot: {list: true, values: {morning: Morning, evening: Evening}}\n",
                "---\n",
            ),
        )
        .expect("list album");
        let fields = effective_track_fields(&declaration);
        let slot = fields.iter().find(|field| field.key == "slot").unwrap();
        let records = vec![
            record("a", "A", vec![("slot", list(&["morning"]))]),
            record("b", "B", vec![("slot", list(&["morning", "evening"]))]),
        ];
        let order: Vec<String> =
            records.iter().map(|record| record.path.clone()).collect();
        let membership =
            project_track_membership(&declaration, &[slot], &records, &order);
        let morning = membership
            .iter()
            .find(|entry| entry.value == "morning")
            .unwrap();
        assert_eq!(morning.members.len(), 2);
        assert_eq!(morning.direct_members.len(), 2);
        assert_eq!(morning.direct_members.len(), morning.members.len());
    }

    #[test]
    fn tracks_predicate_matches_only_album_tracks_dirs() {
        let is_album = |stem: &str| stem == "eat";
        for matched in [
            "eat/tracks/status/liked.md",
            "eat/tracks/status.md",
            "eat/tracks/a/b/c.md",
        ] {
            assert!(
                is_album_tracks_path(Path::new(matched), is_album),
                "{matched}"
            );
        }
        for unmatched in [
            "tv/tracks/status/liked.md",
            "eat/status/liked.md",
            "eat/tracks.md",
            "projects/eat/tracks/status/liked.md",
            "eat.md",
        ] {
            assert!(
                !is_album_tracks_path(Path::new(unmatched), is_album),
                "{unmatched}"
            );
        }
    }
}
