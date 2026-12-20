//! Focused tests for the read-only ref index over the mixed-corpus
//! fixture vault: one assertion per row field and per diagnostic code, query
//! classification and scoring tables, supersession, determinism, and a
//! side-effect check.
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::PathBuf;

use super::resolve::title_score;
use super::row::BlockedReason;
use super::*;
use crate::native::env::TestEnvGuard;

fn vault_dir() -> PathBuf {
    PathBuf::from("tests/fixtures/ref_library/vault")
}

fn fixture_config() -> LibraryConfig {
    let vault = vault_dir();
    LibraryConfig::for_ref_dir(vault.clone(), vault.join("ref"))
}

fn fixture_index() -> RefIndex {
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(OsStr::new("2026-10-06 12:00:00")),
    )]);
    build_index(&fixture_config()).expect("build fixture index")
}

fn row<'a>(index: &'a RefIndex, path: &str) -> &'a RefRow {
    index
        .row_by_path(path)
        .unwrap_or_else(|| panic!("missing fixture row {path}"))
}

fn codes(row: &RefRow) -> BTreeSet<&str> {
    row.diagnostics
        .iter()
        .map(|item| item.code.as_str())
        .collect()
}

#[test]
fn index_membership_and_coverage() {
    let index = fixture_index();
    assert_eq!(index.rows.len(), 46);
    assert_eq!(index.coverage.notes, 46);
    assert_eq!(index.coverage.skipped, 3);
    assert_eq!(index.coverage.ref_dir, "ref");
    assert_eq!(index.coverage.intake, "not_checked");
    assert!(!index.coverage.scope.is_empty());
    assert!(!index.coverage.annotations.is_empty());
    // The root hub, the conflict copy, hidden and asset notes, and the
    // non-markdown file are all outside the membership.
    for path in [
        "hub_ref.md",
        "ref/papers/real_note (conflict copy).md",
        "ref/.hidden/hidden_note.md",
        "ref/papers/note.assets/asset.md",
        "ref/papers/ignore.txt",
    ] {
        assert!(index.row_by_path(path).is_none(), "indexed {path}");
    }
    let paths = index
        .rows
        .iter()
        .map(|row| row.path.clone())
        .collect::<Vec<_>>();
    let mut sorted = paths.clone();
    sorted.sort();
    assert_eq!(paths, sorted, "rows are built in path order");
}

#[test]
fn section_cards_do_not_change_ref_list_annotation_or_reading_counts() {
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(OsStr::new("2026-10-24 12:00:00")),
    )]);
    let build = |region: &str| {
        let vault = tempfile::tempdir().expect("temp vault");
        let note = vault.path().join("ref/papers/sectioned.md");
        std::fs::create_dir_all(note.parent().expect("note parent"))
            .expect("create ref directory");
        std::fs::write(
            &note,
            format!(
                "---\nstatus: ready\nparent: reading_list\ntitle: Sectioned paper\nsource_pdf: \"[[lib/papers/sectioned.pdf]]\"\nhighlights_count: 2\n---\n\
                 # Sectioned paper\n\n\
                 - [ ] #task #ref [[lib/papers/sectioned.pdf]] #hide ^ref\n\n\
                 ## Highlights\n\n\
                 <!-- highlights:begin -->\n\n\
                 {region}\n\n\
                 <!-- highlights:end -->\n"
            ),
        )
        .expect("write reference note");
        let index = build_index(&LibraryConfig::for_ref_dir(
            vault.path().to_path_buf(),
            vault.path().join("ref"),
        ))
        .expect("build index");
        (vault, index)
    };
    let plain_region = concat!(
        "### Page 4\n\n",
        "> [!quote] A useful passage.\n>\n",
        "> > [!note] Comment A comment.\n\n",
        "^h-111111111111\n\n",
        "### Page 2\n\n",
        "> [!quote] Another passage.\n\n",
        "^h-222222222222"
    );
    let sectioned_region = concat!(
        "### Memory\n\n",
        "> [!summary|section] @memory · 1 highlight · Page 4\n",
        "> Remember this.\n\n",
        "^s-memory\n\n",
        "#### Page 4\n\n",
        "> [!quote] A useful passage.\n>\n",
        "> > [!note] Comment A comment.\n\n",
        "^h-111111111111\n\n",
        "### Other highlights\n\n",
        "#### Page 2\n\n",
        "> [!quote] Another passage.\n\n",
        "^h-222222222222"
    );
    let (_plain_vault, plain) = build(plain_region);
    let (_sectioned_vault, sectioned) = build(sectioned_region);
    let plain_row = row(&plain, "ref/papers/sectioned.md");
    let sectioned_row = row(&sectioned, "ref/papers/sectioned.md");

    assert_eq!(sectioned_row.annotation_count, plain_row.annotation_count);
    assert_eq!(sectioned_row.comment_count, plain_row.comment_count);
    assert_eq!(sectioned_row.annotation_count, 2);
    assert_eq!(sectioned_row.comment_count, 1);
    assert_eq!(sectioned_row.reading_state, plain_row.reading_state);
    assert_eq!(sectioned.counts.notes, plain.counts.notes);
    assert_eq!(sectioned.counts.queued, plain.counts.queued);
}

#[test]
fn synced_paper_row_covers_the_core_fields() {
    let index = fixture_index();
    let row = row(&index, "ref/papers/synced_paper.md");
    assert_eq!(row.link, "[[ref/papers/synced_paper]]");
    assert_eq!(row.title, "Synced Paper on Reference Indexing");
    assert_eq!(row.origin, "external");
    assert_eq!(row.ref_type.as_deref(), Some("papers"));
    assert_eq!(row.era, "modern");
    assert_eq!(row.status.as_deref(), Some("ready"));
    assert_eq!(row.status_sync, "ok");
    assert_eq!(row.frontmatter_status, None);
    assert_eq!(row.legacy_status, None);
    assert_eq!(row.reading_state, "queued");
    assert_eq!(row.reading_state_source, "ref_task:[ ]");
    assert_eq!(row.parent.as_deref(), Some("reading_list"));
    assert_eq!(
        row.urls,
        vec![
            "https://example.com/papers/synced-paper".to_string(),
            "https://example.com/papers/synced-paper-v2".to_string(),
        ]
    );
    assert_eq!(row.identity.arxiv, None);
    assert_eq!(row.identity.doi, None);
    assert!(row
        .identity
        .keys
        .contains(&"https://example.com/papers/synced-paper".to_string()));
    assert_eq!(row.annotation_count, 1);
    assert_eq!(row.comment_count, 1);
    let snapshot = row.snapshot.as_ref().expect("synced snapshot");
    assert_eq!(snapshot.synced_at.as_deref(), Some("2026-09-20T10:00:00"));
    assert_eq!(
        snapshot.highlights_count,
        Some(serde_json::Value::Number(3.into()))
    );
    assert_eq!(row.research_ref, None);
    assert_eq!(row.superseded_by, None);
    assert_eq!(
        codes(row),
        BTreeSet::from(["marker_mirror_excluded", "open_v1_tracker"])
    );
    assert!(!row.blocked);
}

#[test]
fn clipped_blog_row_covers_media_dates_and_tombstones() {
    let index = fixture_index();
    let row = row(&index, "ref/blogs/clipped_blog.md");
    assert_eq!(row.status.as_deref(), Some("read"));
    assert_eq!(row.status_sync, "ok");
    assert_eq!(row.reading_state, "finished");
    assert_eq!(row.reading_state_source, "ref_task:[x]");
    // Frontmatter `ref_type` wins over the directory name.
    assert_eq!(row.ref_type.as_deref(), Some("blog"));
    assert_eq!(row.origin, "external");
    assert_eq!(row.author.as_deref(), Some("Ada Lovelace"));
    assert_eq!(row.published.as_deref(), Some("2026-08-01"));
    assert_eq!(row.captured.as_deref(), Some("2026-08-15"));
    assert_eq!(row.added.as_deref(), Some("2026-08-15"));
    assert_eq!(row.added_source.as_deref(), Some("captured"));
    assert_eq!(row.finished.as_deref(), Some("2026-08-18"));
    assert_eq!(row.finished_source.as_deref(), Some("ref_task"));
    assert_eq!(
        row.source_pdf.as_deref(),
        Some("lib/blogs/capture-flows.pdf")
    );
    assert_eq!(row.audio.as_deref(), Some("lib/blogs/capture-flows.mp3"));
    // Four live blocks (highlight, commented highlight, note, image); the
    // tombstone is recorded nowhere in the counts.
    assert_eq!(row.annotation_count, 4);
    assert_eq!(row.comment_count, 2);
    assert!(row.diagnostics.is_empty());
}

#[test]
fn legacy_unread_is_superseded_by_the_pdf_capture() {
    let index = fixture_index();
    let row = row(&index, "ref/ai/legacy_unread.md");
    assert_eq!(row.era, "legacy");
    assert_eq!(row.status.as_deref(), Some("legacy"));
    assert_eq!(row.legacy_status.as_deref(), Some("unread"));
    assert_eq!(row.reading_state, "queued");
    assert_eq!(row.reading_state_source, "legacy_status:unread");
    assert_eq!(
        row.superseded_by.as_deref(),
        Some("ref/blogs/clipped_blog.md")
    );
    assert_eq!(row.added.as_deref(), Some("2026-01-01"));
    assert_eq!(row.added_source.as_deref(), Some("zorg_block"));
    // Library counts exclude superseded rows.
    assert_eq!(index.counts.notes, 45);
}

#[test]
fn legacy_status_table_maps_every_reading_state() {
    let index = fixture_index();
    for (path, state, source) in [
        (
            "ref/ai/legacy_collect.md",
            "started",
            "legacy_status:collect_fleeting_notes",
        ),
        (
            "ref/ai/legacy_review_lit.md",
            "finished",
            "legacy_status:review_lit_notes",
        ),
        (
            "ref/ai/legacy_review_fleeting.md",
            "finished",
            "legacy_status:review_fleeting_notes",
        ),
        ("ref/ai/legacy_read.md", "finished", "legacy_status:read"),
        (
            "ref/ai/legacy_abandoned.md",
            "dropped",
            "legacy_status:abandoned",
        ),
        ("ref/ai/legacy_book.md", "unknown", "legacy_status:book"),
        (
            "ref/ai/legacy_missing.md",
            "unknown",
            "legacy_status:missing",
        ),
    ] {
        let row = row(&index, path);
        assert_eq!(row.era, "legacy", "{path}");
        assert_eq!(row.reading_state, state, "{path}");
        assert_eq!(row.reading_state_source, source, "{path}");
    }
}

#[test]
fn chat_notes_are_agent_reports_with_queue_states() {
    let index = fixture_index();
    for (path, state) in [
        ("ref/chat/chat_next.md", "queued"),
        ("ref/chat/chat_ready.md", "queued"),
        ("ref/chat/chat_read.md", "finished"),
        ("ref/chat/chat_abandoned.md", "dropped"),
    ] {
        let row = row(&index, path);
        assert_eq!(row.origin, "agent-report", "{path}");
        assert_eq!(row.ref_type.as_deref(), Some("chat"), "{path}");
        assert_eq!(row.reading_state, state, "{path}");
    }
    let read = row(&index, "ref/chat/chat_read.md");
    assert_eq!(
        read.research_ref.as_deref(),
        Some("research:202610/some_topic")
    );
    // A list-valued parent keeps its first entry.
    assert_eq!(read.parent.as_deref(), Some("inbox"));
    let next = row(&index, "ref/chat/chat_next.md");
    assert_eq!(next.reading_state_source, "ref_task:[*]");
}

#[test]
fn pending_and_conflict_status_precedence() {
    let index = fixture_index();
    let pending = row(&index, "ref/papers/pending_note.md");
    assert_eq!(pending.status.as_deref(), Some("read"));
    assert_eq!(pending.status_sync, "pending");
    assert_eq!(pending.frontmatter_status.as_deref(), Some("ready"));
    assert_eq!(pending.reading_state, "finished");
    // Finished without a tracker date stays dateless until the Git pass.
    assert_eq!(pending.finished, None);
    assert_eq!(pending.finished_source, None);

    let conflict = row(&index, "ref/papers/conflict_note.md");
    assert_eq!(conflict.status.as_deref(), Some("conflict"));
    assert_eq!(conflict.status_sync, "conflict");
    assert_eq!(conflict.frontmatter_status.as_deref(), Some("next"));
    assert_eq!(conflict.reading_state, "unknown");
    assert_eq!(
        conflict.reading_state_source,
        "conflict:ref_task=[x],frontmatter=next"
    );
    assert_eq!(codes(conflict), BTreeSet::from(["status_conflict"]));
}

#[test]
fn tracker_diagnostics_fall_back_to_frontmatter() {
    let index = fixture_index();
    let two = row(&index, "ref/papers/two_trackers.md");
    assert_eq!(
        codes(two),
        BTreeSet::from(["multiple_ref_trackers", "open_v1_tracker"])
    );
    assert_eq!(two.status.as_deref(), Some("wip"));
    assert_eq!(two.reading_state, "started");
    assert_eq!(two.reading_state_source, "frontmatter:wip");
    assert!(!two.blocked);

    // Several trackers with one `[?]` still leave `blocked` false: only
    // exactly one `^ref` tracker with a `[?]` mark sets the overlay.
    let pair = row(&index, "ref/papers/two_trackers_blocked.md");
    assert_eq!(
        codes(pair),
        BTreeSet::from(["multiple_ref_trackers", "open_v1_tracker"])
    );
    assert!(!pair.blocked);
    assert_eq!(pair.reading_state, "unknown");
    assert_eq!(pair.reading_state_source, "none");

    let unknown = row(&index, "ref/papers/unknown_mark.md");
    assert_eq!(
        codes(unknown),
        BTreeSet::from(["unknown_ref_mark", "open_v1_tracker"])
    );
    assert!(!unknown.blocked);
    assert_eq!(unknown.status.as_deref(), Some("ready"));
    assert_eq!(unknown.reading_state, "queued");
    // No frontmatter title: the first H1 is the title.
    assert_eq!(unknown.title, "Unknown Mark Note");
    assert_eq!(unknown.snapshot, None);
}

#[test]
fn blocked_tracker_defers_to_frontmatter_without_diagnostic() {
    let index = fixture_index();
    let blocked = row(&index, "ref/papers/blocked_mark.md");
    assert_eq!(blocked.status.as_deref(), Some("next"));
    assert_eq!(blocked.status_sync, "ok");
    assert_eq!(blocked.reading_state, "queued");
    assert_eq!(blocked.reading_state_source, "ref_task:[?]");
    assert_eq!(codes(blocked), BTreeSet::from(["open_v1_tracker"]));
    assert_eq!(blocked.title, "Blocked Mark Note");
    assert!(blocked.blocked);
}

#[test]
fn malformed_yaml_falls_back_and_reports() {
    let index = fixture_index();
    let row = row(&index, "ref/papers/bad_yaml.md");
    assert!(codes(row).contains("invalid_yaml"));
    assert_eq!(row.status.as_deref(), Some("ready"));
    assert_eq!(row.title, "[unclosed list");
    // The fallback keeps the unquoted wikilink intact, so the parent
    // reads as the bare note name.
    assert_eq!(row.parent.as_deref(), Some("fallback_parent"));
}

#[test]
fn wikilink_parent_and_opaque_url() {
    let index = fixture_index();
    let wiki = row(&index, "ref/papers/wiki_parent.md");
    assert_eq!(wiki.parent.as_deref(), Some("sase_ref"));

    let go = row(&index, "ref/blogs/go_link.md");
    assert_eq!(codes(go), BTreeSet::from(["opaque_url", "open_v1_tracker"]));
    assert_eq!(go.identity.keys, vec!["raw:go/capture-thing".to_string()]);
}

#[test]
fn arxiv_and_doi_identities_share_keys_and_conflict() {
    let index = fixture_index();
    let pdf = row(&index, "ref/papers/arxiv_pdf.md");
    assert!(pdf
        .identity
        .keys
        .contains(&"https://arxiv.org/abs/1706.03762".to_string()));
    assert!(pdf.identity.keys.contains(&"arxiv:1706.03762".to_string()));
    assert_eq!(pdf.identity.arxiv.as_deref(), Some("1706.03762"));
    assert_eq!(codes(pdf), BTreeSet::from(["duplicate_identity"]));

    let doi = row(&index, "ref/papers/arxiv_doi.md");
    assert!(doi
        .identity
        .keys
        .contains(&"doi:10.48550/arxiv.1706.03762".to_string()));
    assert!(doi.identity.keys.contains(&"arxiv:1706.03762".to_string()));
    assert_eq!(
        doi.identity.doi.as_deref(),
        Some("10.48550/arxiv.1706.03762")
    );
    assert_eq!(doi.identity.arxiv.as_deref(), Some("1706.03762"));
    assert_eq!(
        codes(doi),
        BTreeSet::from(["duplicate_identity", "open_v1_tracker"])
    );
    // Both notes are PDF-backed, so neither is superseded.
    assert_eq!(pdf.superseded_by, None);
    assert_eq!(doi.superseded_by, None);
}

#[test]
fn tracker_dates_cover_bracket_cancelled_and_emoji_forms() {
    let index = fixture_index();
    for (path, date) in [
        ("ref/papers/dates_done.md", "2026-09-01"),
        ("ref/papers/dates_cancelled.md", "2026-07-04"),
        ("ref/papers/dates_emoji.md", "2026-08-15"),
    ] {
        let row = row(&index, path);
        assert_eq!(row.finished.as_deref(), Some(date), "{path}");
        assert_eq!(row.finished_source.as_deref(), Some("ref_task"), "{path}");
    }
    let cancelled = row(&index, "ref/papers/dates_cancelled.md");
    assert_eq!(cancelled.reading_state, "dropped");
}

#[test]
fn added_dates_cover_created_and_zorg_block() {
    let index = fixture_index();
    let created = row(&index, "ref/papers/created_note.md");
    assert_eq!(created.added.as_deref(), Some("2026-09-10"));
    assert_eq!(created.added_source.as_deref(), Some("created"));
    // No title and no H1: the humanized stem is the title.
    assert_eq!(created.title, "created note");

    let zorg = row(&index, "ref/ai/zorg_block.md");
    assert_eq!(zorg.added.as_deref(), Some("2025-12-31"));
    assert_eq!(zorg.added_source.as_deref(), Some("zorg_block"));

    let unknown = row(&index, "ref/papers/unknown_mark.md");
    assert_eq!(unknown.added, None);
    assert_eq!(unknown.added_source, None);
}

#[test]
fn added_at_uses_a_matching_created_instant() {
    let fields = |lines: &[&str]| {
        let raw = lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>();
        super::added_date(&ParsedFrontmatter::parse(&raw))
    };

    assert_eq!(
        fields(&["created: '2026-10-17T09:12:44-0400'"]),
        (
            Some("2026-10-17".to_string()),
            Some("created".to_string()),
            Some("2026-10-17T09:12:44-04:00".to_string()),
        )
    );
    assert_eq!(
        fields(&["created: '2026-10-17T13:12:44Z'"]),
        (
            Some("2026-10-17".to_string()),
            Some("created".to_string()),
            Some("2026-10-17T13:12:44+00:00".to_string()),
        )
    );
    assert_eq!(
        fields(&[
            "captured: '2026-10-17'",
            "created: '2026-10-17T09:12:44-0400'",
        ]),
        (
            Some("2026-10-17".to_string()),
            Some("captured".to_string()),
            Some("2026-10-17T09:12:44-04:00".to_string()),
        )
    );
    assert_eq!(
        fields(&[
            "captured: '2026-10-16'",
            "created: '2026-10-17T09:12:44-0400'",
        ]),
        (
            Some("2026-10-16".to_string()),
            Some("captured".to_string()),
            None,
        )
    );
    assert_eq!(
        fields(&["created: '2026-10-17'"]),
        (
            Some("2026-10-17".to_string()),
            Some("created".to_string()),
            None,
        )
    );
    assert_eq!(
        fields(&["source_block: '^z-251231-abcdef'"]),
        (
            Some("2025-12-31".to_string()),
            Some("zorg_block".to_string()),
            None,
        )
    );
}

#[test]
fn rows_for_a_few_notes_match_the_full_index() {
    let temp = tempfile::tempdir().expect("temp vault");
    let ref_dir = temp.path().join("ref");
    let write = |stem: &str, earlier: &[&str]| {
        let path = ref_dir.join("notes").join(format!("{stem}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let earlier = earlier
            .iter()
            .map(|stem| format!("\n  - \"[[ref/notes/{stem}|v1]]\""))
            .collect::<String>();
        std::fs::write(
            path,
            format!(
                "---\ntype: \"[[ref]]\"\ntitle: {stem}\nsource_note: \"[[post]]\"\nsource_pdf: lib/notes/{stem}.pdf\ncaptured: 2026-12-13T08:37-0500\nearlier:{earlier}\n---\n\n# {stem}\n"
            ),
        )
        .unwrap();
    };
    write("post_261212", &[]);
    write("post_261213", &[]);
    write("post_261213__v2", &["post_261213"]);
    // Its middle reading is gone, so its number comes from its own list.
    write(
        "post_261213__v4",
        &["post_261213__v3", "post_261213__v2", "post_261213"],
    );
    write("another", &[]);
    let config = LibraryConfig::for_ref_dir(temp.path().to_path_buf(), ref_dir);

    let facts = |row: &RefRow| {
        (
            row.path.clone(),
            row.title.clone(),
            row.ref_type.clone(),
            row.source_pdf.clone(),
            row.captured.clone(),
            row.family.clone(),
            row.reading,
            row.earlier.clone(),
        )
    };
    let expected = build_index(&config)
        .expect("full index")
        .rows
        .iter()
        .filter(|row| row.path.contains("/post_"))
        .map(facts)
        .collect::<Vec<_>>();
    assert_eq!(
        expected.iter().map(|row| row.6).collect::<Vec<_>>(),
        [None, Some(1), Some(2), Some(4)]
    );
    // Any order, with a repeat and a note that has since gone.
    let mut paths = expected
        .iter()
        .map(|row| row.0.clone())
        .rev()
        .collect::<Vec<_>>();
    paths.push(paths[0].clone());
    paths.push("ref/notes/post_gone.md".to_string());
    let rows = rows_for_notes(&config, &paths);
    assert_eq!(rows.iter().map(facts).collect::<Vec<_>>(), expected);
}

#[test]
fn added_uses_captured_date_part_with_stamp_fallback() {
    let fields = |lines: &[&str]| {
        let raw = lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>();
        super::added_date(&ParsedFrontmatter::parse(&raw))
    };

    // Minute stamp supplies `added` as its date part and `added_at` from
    // the stamp when `created` does not match.
    assert_eq!(
        fields(&["captured: '2026-10-16T12:00-0400'"]),
        (
            Some("2026-10-16".to_string()),
            Some("captured".to_string()),
            Some("2026-10-16T12:00:00-04:00".to_string()),
        )
    );
    // A matching `created` instant still wins over the stamp fallback.
    assert_eq!(
        fields(&[
            "captured: '2026-10-16T12:00-0400'",
            "created: '2026-10-16T09:12:44-0400'",
        ]),
        (
            Some("2026-10-16".to_string()),
            Some("captured".to_string()),
            Some("2026-10-16T09:12:44-04:00".to_string()),
        )
    );
    // Date-only rows keep their current values: no stamp fallback.
    assert_eq!(
        fields(&[
            "captured: '2026-10-16'",
            "created: '2026-10-17T09:12:44-0400'",
        ]),
        (
            Some("2026-10-16".to_string()),
            Some("captured".to_string()),
            None,
        )
    );
}

#[test]
fn top_level_note_has_no_status_type_or_tracker() {
    let index = fixture_index();
    let row = row(&index, "ref/toplevel_note.md");
    assert_eq!(row.status, None);
    assert_eq!(row.reading_state, "unknown");
    assert_eq!(row.reading_state_source, "none");
    assert_eq!(row.ref_type, None);
    assert_eq!(codes(row), BTreeSet::from(["missing_type"]));
}

#[test]
fn region_oddities_exclude_preamble_and_report_unparsed() {
    let index = fixture_index();
    let row = row(&index, "ref/papers/real_note.md");
    assert_eq!(row.annotation_count, 1);
    assert_eq!(row.comment_count, 0);
    assert_eq!(
        codes(row),
        BTreeSet::from([
            "preamble_excluded",
            "unparsed_region",
            "open_v1_tracker"
        ])
    );
}

#[test]
fn every_diagnostic_code_is_represented() {
    let index = fixture_index();
    let mut all = BTreeSet::new();
    for row in &index.rows {
        for diagnostic in &row.diagnostics {
            all.insert(diagnostic.code.as_str());
        }
    }
    assert_eq!(
        all,
        BTreeSet::from([
            "invalid_yaml",
            "multiple_ref_trackers",
            "unknown_ref_mark",
            "status_conflict",
            "marker_mirror_excluded",
            "preamble_excluded",
            "unparsed_region",
            "opaque_url",
            "duplicate_identity",
            "missing_type",
            "open_v1_tracker",
        ])
    );
}

#[test]
fn query_classification_table() {
    for (query, kind) in [
        ("https://example.com/x", QueryKind::Url),
        ("HTTP://example.com/x", QueryKind::Url),
        ("spotify:episode:4UgVFWty2I8hGAgSvT7pjC", QueryKind::Url),
        ("Spotify:Show:4UgVFWty2I8hGAgSvT7pjC", QueryKind::Url),
        ("spotify:episode:short", QueryKind::Name),
        ("1706.03762", QueryKind::Arxiv),
        ("arxiv:1706.03762", QueryKind::Arxiv),
        ("1706.03762v2", QueryKind::Arxiv),
        ("hep-th/9901001", QueryKind::Arxiv),
        ("math.GT/0309136v2", QueryKind::Arxiv),
        ("10.48550/arXiv.1706.03762", QueryKind::Doi),
        ("doi:10.1234/abc-def", QueryKind::Doi),
        ("audible:us:1250834384", QueryKind::Audible),
        ("AUDIBLE:1250834384", QueryKind::Audible),
        ("audible:uk:1473564956", QueryKind::Audible),
        ("youtube:CikQoscoTsQ", QueryKind::Youtube),
        ("YOUTUBE:CikQoscoTsQ", QueryKind::Youtube),
        ("youtube:short", QueryKind::Name),
        ("ref/papers/x", QueryKind::Path),
        ("note.pdf", QueryKind::Path),
        ("ea_graph", QueryKind::Name),
        ("attention is all you need", QueryKind::Title),
    ] {
        assert_eq!(classify_query(query), kind, "{query}");
    }
}

#[test]
fn title_scoring_table() {
    // Normalized equality scores 100.
    assert_eq!(
        title_score("Attention Is All You Need", "attention is all you need"),
        100
    );
    // Stopwords drop out before the Dice score: 2*2/(2+4) rounds to 67.
    assert_eq!(
        title_score("capture flows", "Clipped Blog on Capture Flows"),
        67
    );
    // Containment with a 3-token shorter side rises to at least 90.
    assert_eq!(
        title_score(
            "capture flows roundup",
            "Capture Flows Roundup Extra Notes Here"
        ),
        90
    );
    // A 2-token containment stays at its Dice value.
    assert_eq!(title_score("capture flows", "Capture Flows Roundup"), 80);
    assert_eq!(title_score("the", "the"), 0);
    assert_eq!(title_score("", "Anything"), 0);
    assert_eq!(title_score("no shared words here", "entirely different"), 0);
}

#[test]
fn url_queries_match_identity_including_www_variants() {
    let index = fixture_index();
    for query in [
        "https://example.com/blog/capture-flows",
        "https://www.example.com/blog/capture-flows/",
    ] {
        let hits = resolve_query(&index.rows, &index.bob_dir, query);
        // The PDF capture and its superseded legacy twin share the key;
        // the non-superseded row orders first.
        assert_eq!(hits.len(), 2, "{query}");
        assert!(hits.iter().all(|hit| hit.kind == MatchKind::Identity));
        assert_eq!(
            index.rows[hits[0].row].path, "ref/blogs/clipped_blog.md",
            "{query}"
        );
        assert_eq!(
            index.rows[hits[1].row].path, "ref/ai/legacy_unread.md",
            "{query}"
        );
    }
}

#[test]
fn arxiv_queries_strip_versions_and_order_by_state() {
    let index = fixture_index();
    for query in [
        "https://arxiv.org/abs/1706.03762",
        "https://arxiv.org/pdf/1706.03762v2",
        "arxiv:1706.03762",
        "1706.03762v2",
    ] {
        let hits = resolve_query(&index.rows, &index.bob_dir, query);
        assert_eq!(hits.len(), 2, "{query}");
        assert!(hits.iter().all(|hit| hit.kind == MatchKind::Identity));
        // Finished outranks queued in primary-match order.
        assert_eq!(
            index.rows[hits[0].row].path, "ref/papers/arxiv_pdf.md",
            "{query}"
        );
    }
    // A bare arXiv DOI derives the stored-side `doi:` key plus the
    // `arxiv:` key, so it matches both twin notes in primary-match order.
    let doi =
        resolve_query(&index.rows, &index.bob_dir, "10.48550/arXiv.1706.03762");
    assert_eq!(doi.len(), 2);
    assert!(doi.iter().all(|hit| hit.kind == MatchKind::Identity));
    assert_eq!(index.rows[doi[0].row].path, "ref/papers/arxiv_pdf.md");
    assert_eq!(index.rows[doi[1].row].path, "ref/papers/arxiv_doi.md");
    // A percent-encoded DOI URL query matches the same twins.
    let encoded = resolve_query(
        &index.rows,
        &index.bob_dir,
        "https://doi.org/10.48550%2FarXiv.1706.03762",
    );
    assert_eq!(encoded.len(), 2);
    assert!(encoded.iter().all(|hit| hit.kind == MatchKind::Identity));
    assert_eq!(index.rows[encoded[0].row].path, "ref/papers/arxiv_pdf.md");
    assert_eq!(index.rows[encoded[1].row].path, "ref/papers/arxiv_doi.md");
}

#[test]
fn medium_twins_share_one_identity_key() {
    // bob-cli-7u: the same Medium article under `@` and `%40` spellings
    // must share one identity key, so `ref find` with either spelling
    // discovers a note recorded under the other, and library
    // supersession/duplicate classification sees one resource.
    let at_sign = "https://medium.com/@edominguez.se/so-i-switched-to-neovim-in-2025-163b85aa0935";
    let encoded =
        "https://medium.com/%40edominguez.se/so-i-switched-to-neovim-in-2025-163b85aa0935";
    let stored_at = stored_identity(&[at_sign.to_string()]);
    let stored_encoded = stored_identity(&[encoded.to_string()]);
    assert_eq!(stored_at.keys, stored_encoded.keys);
    assert_eq!(stored_at.keys.len(), 1);
    for query in [at_sign, encoded] {
        let keys = url_query_keys(query);
        assert!(
            keys.iter().any(|key| stored_at.keys.contains(key)),
            "query {query} must look up the shared key"
        );
    }
}

#[test]
fn spotify_spellings_share_one_identity_key() {
    // A legacy share-token source and every query spelling of the same
    // episode (clean link, intl/embed prefixes, `spotify:` URI) meet on
    // the canonical key; a different episode does not.
    let stored = stored_identity(&[
        "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC?si=wMZ6dnubS8ib7JhCQ-6vLQ&sci=spotify%3Acard-config%3A2A4FnHWC7nYa7BcALmtBOK"
            .to_string(),
    ]);
    assert_eq!(
        stored.keys,
        vec!["https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC"]
    );
    for query in [
        "https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC",
        "https://open.spotify.com/intl-de/embed/episode/4UgVFWty2I8hGAgSvT7pjC?t=30",
        "spotify:episode:4UgVFWty2I8hGAgSvT7pjC",
        "SPOTIFY:EPISODE:4UgVFWty2I8hGAgSvT7pjC",
    ] {
        let keys = url_query_keys(query);
        assert!(
            keys.iter().any(|key| stored.keys.contains(key)),
            "query {query} must look up the canonical key: {keys:?}"
        );
    }
    let other = url_query_keys("spotify:episode:5ygCxO9NxH38Ns7ghTBDDm");
    assert!(!other.iter().any(|key| stored.keys.contains(key)));
    // A stored URI spelling earns the same canonical key.
    let stored_uri =
        stored_identity(
            &["spotify:episode:4UgVFWty2I8hGAgSvT7pjC".to_string()],
        );
    assert_eq!(stored_uri.keys, stored.keys);
    assert!(stored_uri.opaque.is_empty());
}

#[test]
fn youtube_spellings_share_canonical_and_video_identity_keys() {
    let id = "CikQoscoTsQ";
    let stored =
        stored_identity(&[format!("https://youtu.be/{id}?si=share&t=83s")]);
    assert_eq!(
        stored.keys,
        vec![
            format!("https://www.youtube.com/watch?v={id}"),
            format!("youtube:{id}"),
        ]
    );
    for query in [
        format!("https://youtube.com/watch?v={id}"),
        format!("https://youtube.com/shorts/{id}?t=1m23s"),
        format!("https://youtube-nocookie.com/embed/{id}"),
        format!("YOUTUBE:{id}"),
    ] {
        let keys = if query.to_ascii_lowercase().starts_with("youtube:") {
            vec![format!("youtube:{id}")]
        } else {
            url_query_keys(&query)
        };
        assert!(
            keys.iter().any(|key| stored.keys.contains(key)),
            "{query} must find the stored video: {keys:?}"
        );
    }
    let other = url_query_keys("https://youtu.be/Abcdefghijk");
    assert!(!other.contains(&format!("youtube:{id}")));
}

#[test]
fn audible_spellings_share_canonical_and_audible_keys() {
    // A tracking-parameter source and every spelling of the same book
    // (slug, m. host, webplayer, lowercase ASIN) meet on the canonical
    // key plus the stored `audible:<code>:<ASIN>` key; a different
    // marketplace is a different book.
    let stored = stored_identity(&[
        "https://www.audible.com/pd/1250834384?source_code=x&pf_rd_p=y"
            .to_string(),
    ]);
    assert_eq!(
        stored.keys,
        vec![
            "https://www.audible.com/pd/1250834384",
            "audible:us:1250834384",
        ]
    );
    for query in [
        "https://www.audible.com/pd/1250834384",
        "https://www.audible.com/pd/Four-Thousand-Weeks/1250834384",
        "https://m.audible.com/pd/1250834384",
        "https://audible.com/pd/1250834384",
        "https://www.audible.com/webplayer?asin=1250834384",
        "https://www.audible.com/ac/x/1250834384",
    ] {
        let keys = url_query_keys(query);
        assert!(
            keys.iter()
                .any(|key| key == "https://www.audible.com/pd/1250834384"),
            "query {query} must look up the canonical key: {keys:?}"
        );
        assert!(
            keys.iter().any(|key| key == "audible:us:1250834384"),
            "query {query} must look up the audible key: {keys:?}"
        );
    }
    // The UK edition is a different book.
    let other = url_query_keys("https://www.audible.co.uk/pd/1473564956");
    assert!(!other.iter().any(|key| stored.keys.contains(key)));
}

#[test]
fn path_name_and_title_queries() {
    let index = fixture_index();
    let by_path =
        resolve_query(&index.rows, &index.bob_dir, "ref/papers/synced_paper");
    assert_eq!(by_path.len(), 1);
    assert_eq!(by_path[0].kind, MatchKind::Path);

    let by_pdf = resolve_query(
        &index.rows,
        &index.bob_dir,
        "lib/papers/synced_paper.pdf",
    );
    assert_eq!(by_pdf.len(), 1);
    assert_eq!(by_pdf[0].kind, MatchKind::SourcePdf);

    let by_stem = resolve_query(&index.rows, &index.bob_dir, "dup_stem");
    assert_eq!(by_stem.len(), 2);
    assert!(by_stem.iter().all(|hit| hit.kind == MatchKind::Stem));

    let by_title =
        resolve_query(&index.rows, &index.bob_dir, "Attention Is All You Need");
    assert_eq!(by_title[0].kind, MatchKind::TitleExact);
    assert_eq!(index.rows[by_title[0].row].path, "ref/papers/arxiv_pdf.md");

    // More than five title matches collapse to the top five by score.
    let many = resolve_query(&index.rows, &index.bob_dir, "legacy");
    assert_eq!(many.len(), 5);
    let scores = many
        .iter()
        .map(|hit| hit.score.unwrap_or(0))
        .collect::<Vec<_>>();
    let mut ordered = scores.clone();
    ordered.sort_by(|a, b| b.cmp(a));
    assert_eq!(scores, ordered);
}

#[test]
fn url_miss_falls_back_to_slug_title_candidates() {
    let index = fixture_index();
    let hits = resolve_query(
        &index.rows,
        &index.bob_dir,
        "https://example.com/blog/capture-flows-roundup",
    );
    assert!(!hits.is_empty());
    assert!(hits.iter().all(|hit| hit.kind == MatchKind::SlugTitle));
    assert_eq!(index.rows[hits[0].row].path, "ref/blogs/clipped_blog.md");
}

#[test]
fn same_index_twice_serializes_identically() {
    let first = fixture_index();
    let second = fixture_index();
    let to_json = |index: &RefIndex| {
        serde_json::to_string(&index.rows).expect("serialize rows")
    };
    assert_eq!(to_json(&first), to_json(&second));
}

#[test]
fn building_the_index_writes_nothing() {
    let before = fixture_bytes();
    let _ = fixture_index();
    assert_eq!(fixture_bytes(), before);
}

#[test]
fn task_priority_and_scheduled_and_blocked_by_cover_the_contract() {
    let index = fixture_index();

    let priorities = [
        ("ref/chat/chat_ready.md", Some("highest")),
        ("ref/chat/chat_next.md", Some("high")),
        ("ref/blogs/go_link.md", Some("medium")),
        ("ref/papers/created_note.md", Some("low")),
        ("ref/papers/wiki_parent.md", Some("lowest")),
        ("ref/papers/arxiv_doi.md", None),
        ("ref/papers/inline_code.md", None),
        ("ref/papers/prereq_open.md", Some("high")),
        ("ref/papers/sched_future.md", Some("highest")),
    ];
    for (path, expected) in priorities {
        let task = row(&index, path).task.as_ref().expect(path);
        assert_eq!(task.priority.as_deref(), expected, "{path}");
    }

    let future = row(&index, "ref/papers/sched_future.md");
    assert!(future.blocked);
    assert_eq!(
        future.task.as_ref().expect("task").scheduled.as_deref(),
        Some("2026-10-23")
    );
    assert_eq!(
        future.blocked_by,
        vec![BlockedReason::LocalSchedule {
            date: "2026-10-23".to_string()
        }]
    );

    let today = row(&index, "ref/papers/sched_today.md");
    assert!(today.blocked);
    assert_eq!(
        today.task.as_ref().expect("task").scheduled.as_deref(),
        Some("2026-10-06")
    );
    assert!(today.blocked_by.is_empty(), "{:?}", today.blocked_by);

    let dep_ref = row(&index, "ref/papers/dep_open_ref.md");
    match &dep_ref.blocked_by[..] {
        [BlockedReason::LocalDependency { prerequisites }] => {
            assert_eq!(prerequisites.len(), 1);
            assert_eq!(prerequisites[0].id, "sase__ref-prereq-open");
            assert_eq!(prerequisites[0].title, "Open Prerequisite Paper");
            assert_eq!(prerequisites[0].path, "sase.md");
            assert_eq!(
                prerequisites[0].block_id.as_deref(),
                Some("ref-prereq-open")
            );
            assert_eq!(prerequisites[0].mark, '*');
            assert_eq!(
                prerequisites[0].ref_path.as_deref(),
                Some("ref/papers/prereq_open.md")
            );
        }
        other => panic!("expected open-ref dependency: {other:?}"),
    }

    let dep_plain = row(&index, "ref/papers/dep_open_plain.md");
    match &dep_plain.blocked_by[..] {
        [BlockedReason::LocalDependency { prerequisites }] => {
            assert_eq!(prerequisites[0].id, "sase__plain-open");
            assert_eq!(prerequisites[0].title, "Open non-ref work");
            assert_eq!(prerequisites[0].ref_path, None);
        }
        other => panic!("expected plain dependency: {other:?}"),
    }

    for path in [
        "ref/papers/dep_closed.md",
        "ref/papers/dep_done.md",
        "ref/papers/dep_unresolved.md",
        "ref/papers/inline_code.md",
        "ref/papers/blocked_mark.md",
    ] {
        let blocked = row(&index, path);
        assert!(blocked.blocked, "{path}");
        assert!(
            blocked.blocked_by.is_empty(),
            "{path}: {:?}",
            blocked.blocked_by
        );
    }

    let project = row(&index, "ref/papers/prj_blocked.md");
    assert_eq!(
        project.blocked_by,
        vec![BlockedReason::Project {
            project: "sase_post_blog.md".to_string(),
            link: "[[sase_post_blog]]".to_string(),
        }]
    );

    let combo = row(&index, "ref/papers/combo_blocked.md");
    assert_eq!(combo.blocked_by.len(), 3, "{:?}", combo.blocked_by);
    assert!(matches!(
        combo.blocked_by[0],
        BlockedReason::LocalDependency { .. }
    ));
    assert_eq!(
        combo.blocked_by[1],
        BlockedReason::LocalSchedule {
            date: "2026-11-01".to_string()
        }
    );
    assert!(matches!(combo.blocked_by[2], BlockedReason::Project { .. }));

    let v1 = row(&index, "ref/papers/v1_scheduled.md");
    assert_eq!(
        v1.task.as_ref().expect("v1 task").scheduled.as_deref(),
        Some("2026-10-23")
    );
    assert_eq!(
        v1.blocked_by,
        vec![BlockedReason::LocalSchedule {
            date: "2026-10-23".to_string()
        }]
    );

    let synced = row(&index, "ref/papers/synced_paper.md");
    assert!(!synced.blocked);
    assert!(synced.blocked_by.is_empty());
}

#[test]
fn extra_pass_and_additive_id_resolution_agree_on_the_fixture() {
    let index = fixture_index();
    let wanted = index
        .rows
        .iter()
        .filter(|row| row.blocked)
        .filter_map(|row| row.task_line.as_deref())
        .flat_map(super::blocked_by::depends_on_ids_for_test)
        .collect::<BTreeSet<_>>();
    let (extra_time, additive_time, extra_n, additive_n) =
        super::blocked_by::measure_id_resolution(&index.bob_dir, &wanted);
    assert!(extra_n <= additive_n, "{extra_n} vs {additive_n}");
    assert!(
        extra_time <= additive_time * 20,
        "extra {extra_time:?} additive {additive_time:?}"
    );
}

#[test]
fn missing_ref_dir_is_an_error() {
    let vault = vault_dir();
    let config = LibraryConfig::for_ref_dir(
        vault.clone(),
        vault.join("ref-does-not-exist"),
    );
    let error = build_index(&config).expect_err("missing ref dir");
    assert!(error.to_string().contains("reference directory not found"));
}

#[test]
fn video_format_is_short_for_shorts_and_null_otherwise() {
    let temp = tempfile::tempdir().expect("temp vault");
    let ref_dir = temp.path().join("ref");
    let write = |dir: &str, stem: &str, front: &str| {
        let path = ref_dir.join(dir).join(format!("{stem}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!(
                "---\ntitle: {stem}\nstatus: ready\nparent: bob\n{front}---\n\n# {stem}\n\n- [ ] #task #ref ^ref\n"
            ),
        )
        .unwrap();
    };
    write(
        "videos",
        "short_note",
        "source_url: https://www.youtube.com/watch?v=CikQoscoTsQ\nvideo_format: short\n",
    );
    write("papers", "plain_note", "source_pdf: lib/papers/plain.pdf\n");
    let config = LibraryConfig::for_ref_dir(temp.path().to_path_buf(), ref_dir);
    let index = build_index(&config).expect("build index");
    let short = index
        .row_by_path("ref/videos/short_note.md")
        .expect("short row");
    assert_eq!(short.video_format.as_deref(), Some("short"));
    let plain = index
        .row_by_path("ref/papers/plain_note.md")
        .expect("plain row");
    assert_eq!(plain.video_format, None);
    let json = serde_json::to_value(short).expect("serialize short row");
    assert_eq!(
        json.get("video_format").and_then(|v| v.as_str()),
        Some("short")
    );
    let json = serde_json::to_value(plain).expect("serialize plain row");
    assert!(json.get("video_format").is_some());
    assert!(json.get("video_format").unwrap().is_null());
}

fn fixture_bytes() -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut stack = vec![vault_dir().join("ref")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read fixture dir") {
            let entry = entry.expect("fixture entry");
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                entries.push((
                    path.clone(),
                    std::fs::read(&path).expect("read fixture file"),
                ));
            }
        }
    }
    entries.sort();
    entries
}
