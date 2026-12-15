//! Pure note-snapshot planning: title/date defaults and projection assembly.

use chrono::NaiveDate;
use serde_yaml::Value as YamlValue;

use super::{
    album_projection::{project_album_snapshot, AlbumProjectionError},
    classify::{
        ClassifiedNote, NoteKind, SourceLoader, SourceRead, SourceStore,
    },
    obsidian::{project_obsidian_syntax_as, SnapshotSettings},
    resolve::AttachmentIndex,
    serialize::serialize_projected_markdown,
    transclusion::{
        project_snapshot_from_syntax, SnapshotProjection,
        SnapshotProjectionOptions,
    },
    view::{
        Inline, SnapshotMasthead, SnapshotSummary, SnapshotWarning,
        SnapshotWarningKind,
    },
};
use crate::native::parent_notes::ResolvedParent;

/// Where the selected note display title came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SnapshotTitleSource {
    Override,
    Frontmatter,
    Heading,
    Stem,
}

impl SnapshotTitleSource {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Frontmatter => "frontmatter",
            Self::Heading => "first H1",
            Self::Stem => "humanized stem",
        }
    }
}

/// A source-and-projection plan, independent of target collision/install policy.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnapshotPlan {
    pub note: ClassifiedNote,
    pub projection: SnapshotProjection,
    pub projected_markdown: String,
    pub source_markdown: String,
    pub source_digest: String,
    pub source_kind: &'static str,
    pub display_title: String,
    pub identity_title: String,
    pub title_source: SnapshotTitleSource,
    pub consumed_title_heading: Option<String>,
    pub snapshot_date: NaiveDate,
    pub dated_stem: String,
    pub parent: Option<ResolvedParent>,
    pub parent_default_reason: Option<String>,
    pub summary: SnapshotSummary,
    pub warnings: Vec<SnapshotWarning>,
    /// Edition coverage and counters consumed by the create integration.
    pub album: Option<super::album_projection::AlbumEditionSummary>,
}

/// Select defaults and build the snapshot projection from one cached syntax pass.
/// An explicit parent, when present, is already resolved by create's preflight.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_snapshot<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: ClassifiedNote,
    settings: &SnapshotSettings,
    snapshot_date: NaiveDate,
    title_override: Option<&str>,
    include_closed: bool,
    show_hidden: bool,
    section_names: &[String],
    parent: ResolvedParent,
    parent_default_reason: Option<String>,
    plain: bool,
) -> Result<SnapshotPlan, String> {
    let mut plan = plan_projection(
        store,
        note,
        settings,
        snapshot_date,
        title_override,
        include_closed,
        show_hidden,
        section_names,
        plain,
    )?;
    plan.parent = Some(parent);
    plan.parent_default_reason = parent_default_reason;
    Ok(plan)
}

/// [`plan_snapshot`] without a reading task: every source read a print
/// makes, and nothing about where its task goes. Source-set capture runs
/// this, so the files it keeps are exactly the files a print reads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_projection<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: ClassifiedNote,
    settings: &SnapshotSettings,
    snapshot_date: NaiveDate,
    title_override: Option<&str>,
    include_closed: bool,
    show_hidden: bool,
    section_names: &[String],
    plain: bool,
) -> Result<SnapshotPlan, String> {
    let mut attachments =
        AttachmentIndex::new(store.vault_root().to_path_buf());
    // A track page is `bob albums sync` output, never a source: its edition
    // prints from the album and its records, so the page itself is only
    // looked up. `-M` prints the page as written, which makes it content.
    let host_read = if note.kind == NoteKind::Track && !plain {
        SourceRead::Lookup
    } else {
        SourceRead::SUBJECT
    };
    let syntax = project_obsidian_syntax_as(
        store,
        &mut attachments,
        &note.identity,
        settings,
        host_read,
    )?;

    let source_stem = note
        .identity
        .route
        .rsplit('/')
        .next()
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            format!("note route has no filename stem: {}", note.identity.route)
        })?;
    let selected_title = select_title(&syntax, source_stem, title_override);
    let (display_title, title_source, consumed_title_heading) =
        selected_title.clone();
    let identity_title = if title_source == SnapshotTitleSource::Override {
        display_title.clone()
    } else {
        format!("{} · {}", display_title, snapshot_date.format("%Y-%m-%d"))
    };
    let date_stem = snapshot_date.format("%y%m%d");
    let dated_stem = format!("{source_stem}_{date_stem}");
    let source_markdown = String::from_utf8(syntax.parsed.raw_bytes.to_vec())
        .map_err(|error| {
        format!(
            "read vault note {} as UTF-8: {error}",
            note.canonical_path.display()
        )
    })?;
    let source_digest = syntax.parsed.sha256.clone();
    let mut fallback_warnings = Vec::new();
    if matches!(
        note.kind,
        NoteKind::Album | NoteKind::Record | NoteKind::Track
    ) {
        match project_album_snapshot(
            store,
            &note,
            settings,
            snapshot_date,
            title_override,
            include_closed,
            show_hidden,
            section_names,
            &syntax,
            selected_title,
        ) {
            Ok(Some(edition)) => {
                let projected_markdown =
                    serialize_projected_markdown(&edition.projection.view)
                        .map_err(|error| {
                            format!("serialize note snapshot: {error}")
                        })?;
                let summary = edition.projection.view.summary.clone();
                let warnings = edition.projection.view.warnings.clone();
                return Ok(SnapshotPlan {
                    note,
                    projection: edition.projection,
                    projected_markdown,
                    source_markdown,
                    source_digest: edition.source_digest,
                    source_kind: edition.source_kind,
                    display_title: edition.display_title,
                    identity_title: edition.identity_title,
                    title_source: edition.title_source,
                    consumed_title_heading: edition.consumed_title_heading,
                    snapshot_date,
                    dated_stem: edition.dated_stem,
                    parent: None,
                    parent_default_reason: None,
                    summary,
                    warnings,
                    album: Some(edition.album),
                });
            }
            Ok(None) => {}
            Err(error)
                if plain
                    && note.kind == NoteKind::Track
                    && matches!(
                        error,
                        AlbumProjectionError::TrackUnavailable(_)
                    ) =>
            {
                fallback_warnings.push(SnapshotWarning {
                    kind: SnapshotWarningKind::InvalidSource,
                    origin: None,
                    message: error.to_string(),
                });
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let masthead = note_masthead(
        &note,
        &identity_title,
        &display_title,
        snapshot_date,
        include_closed,
        syntax
            .parsed
            .frontmatter
            .as_ref()
            .map(|front| &front.metadata),
    );
    let mut projection = project_snapshot_from_syntax(
        store,
        &note,
        settings,
        SnapshotProjectionOptions {
            masthead,
            snapshot_date,
            include_closed,
            consumed_title_heading: consumed_title_heading.clone(),
        },
        attachments,
        syntax,
    )?;
    if !section_names.is_empty() {
        let requested = section_names
            .iter()
            .map(|name| name.trim().to_lowercase())
            .collect::<std::collections::BTreeSet<_>>();
        if requested.iter().any(String::is_empty) {
            return Err("section names cannot be empty".to_string());
        }
        let mut available = projection
            .view
            .sections
            .iter()
            .map(|section| {
                section
                    .heading
                    .content
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        for section in &projection.view.sections {
            available.extend(section.blocks.iter().filter_map(|block| {
                match block {
                    super::view::Block::Heading(heading) => Some(
                        heading
                            .content
                            .iter()
                            .filter_map(|inline| match inline {
                                Inline::Text(text) => Some(text.as_str()),
                                _ => None,
                            })
                            .collect::<String>(),
                    ),
                    _ => None,
                }
            }));
        }
        let matched = available
            .iter()
            .any(|name| requested.contains(&name.to_lowercase()));
        if !matched {
            return Err(format!(
                "none of the requested sections exist: {}; available sections: {}",
                section_names.join(", "),
                if available.is_empty() { "none".to_string() } else { available.join(" · ") },
            ));
        }
        let mut selected_nested = Vec::new();
        for section in &projection.view.sections {
            collect_named_heading_sections(
                section,
                &requested,
                &mut selected_nested,
            );
        }
        projection.view.sections.retain(|section| {
            let name = section
                .heading
                .content
                .iter()
                .filter_map(|inline| match inline {
                    Inline::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>();
            requested.contains(&name.to_lowercase())
        });
        if !selected_nested.is_empty() {
            projection.view.sections = selected_nested;
        }
        projection.view.summary.sections =
            projection.view.sections.len() as u64;
        projection.view.summary.task_counts.clear();
        for section in &projection.view.sections {
            count_section_tasks(
                &section.blocks,
                &mut projection.view.summary.task_counts,
            );
        }
    }
    let projected_markdown = serialize_projected_markdown(&projection.view)
        .map_err(|error| format!("serialize note snapshot: {error}"))?;
    let summary = projection.view.summary.clone();
    let mut warnings = projection.view.warnings.clone();
    warnings.extend(fallback_warnings);
    let source_kind = match note.kind {
        NoteKind::Ordinary => "note",
        NoteKind::Prose => "prose",
        NoteKind::Area => "area",
        NoteKind::Project | NoteKind::TerminalProject => "project",
        NoteKind::Album => "album",
        // A record without a resolvable parent album falls back to the
        // ordinary-note rendering path.
        NoteKind::Record => "note",
        NoteKind::Track => "track",
    };

    Ok(SnapshotPlan {
        note,
        projection,
        projected_markdown,
        source_markdown,
        source_digest,
        source_kind,
        display_title,
        identity_title,
        title_source,
        consumed_title_heading,
        snapshot_date,
        dated_stem,
        parent: None,
        parent_default_reason: None,
        summary,
        warnings,
        album: None,
    })
}

fn collect_named_heading_sections(
    section: &super::view::SnapshotSection,
    requested: &std::collections::BTreeSet<String>,
    output: &mut Vec<super::view::SnapshotSection>,
) {
    use super::view::{Block, SnapshotSection};
    let headings = section
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            if let Block::Heading(heading) = block {
                let name = heading
                    .content
                    .iter()
                    .filter_map(|inline| match inline {
                        Inline::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>();
                Some((index, heading.clone(), name))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (position, (index, heading, name)) in headings.iter().enumerate() {
        if !requested.contains(&name.to_lowercase()) {
            continue;
        }
        let end = headings
            .get(position + 1)
            .map(|(next, _, _)| *next)
            .unwrap_or(section.blocks.len());
        output.push(SnapshotSection {
            source: section.source.clone(),
            heading: heading.clone(),
            blocks: section.blocks[index + 1..end].to_vec(),
        });
    }
}

fn count_section_tasks(
    blocks: &[super::view::Block],
    counts: &mut std::collections::BTreeMap<
        super::view::SnapshotTaskStatus,
        u64,
    >,
) {
    use super::view::Block;
    for block in blocks {
        match block {
            Block::Task(task) => {
                *counts.entry(task.status).or_default() += 1;
                count_section_tasks(&task.children, counts);
            }
            Block::List { items, .. } => {
                for item in items {
                    count_section_tasks(&item.children, counts);
                }
            }
            Block::Embed { blocks, .. }
            | Block::LiveQuery { blocks }
            | Block::Compact { blocks }
            | Block::Callout { blocks, .. }
            | Block::Quote { blocks } => count_section_tasks(blocks, counts),
            _ => {}
        }
    }
}

pub(super) fn select_title(
    syntax: &super::obsidian::SyntaxProjection,
    source_stem: &str,
    title_override: Option<&str>,
) -> (String, SnapshotTitleSource, Option<String>) {
    if let Some(title) = title_override.filter(|title| !title.is_empty()) {
        return (title.to_string(), SnapshotTitleSource::Override, None);
    }
    if let Some(title) = syntax
        .parsed
        .frontmatter
        .as_ref()
        .and_then(|front| front.metadata.get("title"))
        .and_then(yaml_scalar_text)
        .filter(|title| !title.trim().is_empty())
    {
        return (title, SnapshotTitleSource::Frontmatter, None);
    }
    if let Some(candidate) = &syntax.title_candidate {
        return (
            candidate.display_text.clone(),
            SnapshotTitleSource::Heading,
            Some(candidate.anchor_id.clone()),
        );
    }
    (
        crate::native::ref_library::migrate_zorg::titleize_id(source_stem),
        SnapshotTitleSource::Stem,
        None,
    )
}

fn yaml_scalar_text(value: &YamlValue) -> Option<String> {
    match value {
        YamlValue::String(value) => Some(value.clone()),
        YamlValue::Number(value) => Some(value.to_string()),
        YamlValue::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

fn note_masthead(
    note: &ClassifiedNote,
    identity_title: &str,
    display_title: &str,
    snapshot_date: NaiveDate,
    include_closed: bool,
    metadata: Option<&YamlValue>,
) -> SnapshotMasthead {
    let date = snapshot_date.format("%b %-d, %Y");
    let return_links = metadata
        .and_then(|metadata| metadata.get("bob-return-links"))
        .is_none_or(|value| match value {
            YamlValue::Bool(value) => *value,
            YamlValue::String(value) => !value.eq_ignore_ascii_case("false"),
            _ => true,
        });
    let (kicker, dek) = match note.kind {
        NoteKind::Prose => {
            let dek = metadata
                .and_then(|metadata| metadata.get("summary"))
                .and_then(yaml_scalar_text)
                .map(|summary| vec![Inline::Text(summary)]);
            (vec![Inline::Text("PROSE".to_string())], dek)
        }
        _ => (vec![Inline::Text("NOTE".to_string())], None),
    };
    SnapshotMasthead {
        title: identity_title.to_string(),
        kicker,
        display_title: vec![Inline::Text(display_title.to_string())],
        dek,
        meta: Vec::new(),
        stats: Vec::new(),
        omitted: None,
        snapshot_line: vec![Inline::Text(format!(
            "Snapshot of {display_title} · {} · {date}",
            note.identity.route
        ))],
        footer: vec![Inline::Text(format!(
            "{display_title} · {date}{}",
            if include_closed {
                " · closed tasks included"
            } else {
                ""
            }
        ))],
        glyph_table: "glyphs.lua".to_string(),
        return_links,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::native::highlights_ref::note_snapshot::{
        classify_target, default_parent, CountingLoader, SnapshotTarget,
        SourceStore,
    };

    fn plan_for_source(
        contents: &str,
        title_override: Option<&str>,
    ) -> (SnapshotPlan, usize) {
        let directory = tempfile::tempdir().expect("temp vault");
        let root = directory.path();
        let source = root.join("zk/harbor_cranes.md");
        let parent_path = root.join("Area.md");
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("create source directory");
        fs::write(&source, contents).expect("write source");
        fs::write(&parent_path, "---\ntype: [[area]]\n---\n# Area\n")
            .expect("write parent");
        let source = source.canonicalize().expect("canonical source");
        let parent_path = parent_path.canonicalize().expect("canonical parent");
        let root = root.canonicalize().expect("canonical root");
        let loader = CountingLoader::with_files(vec![
            (source, contents.as_bytes().to_vec()),
            (parent_path, b"---\ntype: [[area]]\n---\n# Area\n".to_vec()),
        ]);
        let mut store =
            SourceStore::with_loader(&root, loader).expect("source store");
        let SnapshotTarget::VaultNote(note) =
            classify_target(&mut store, "zk/harbor_cranes")
                .expect("classify source")
        else {
            panic!("expected vault note");
        };
        let parent =
            default_parent(&mut store, &note).expect("infer parent from cache");
        let settings = SnapshotSettings::read(&root);
        let plan = plan_snapshot(
            &mut store,
            note,
            &settings,
            NaiveDate::from_ymd_opt(2026, 10, 16).expect("date"),
            title_override,
            false,
            false,
            &[],
            parent.resolved,
            Some(parent.reason),
            false,
        )
        .expect("build snapshot plan");
        (plan, store.loader().reads())
    }

    #[test]
    fn plan_uses_one_cached_source_for_title_parent_and_projection() {
        let (plan, reads) = plan_for_source(
            "---\nparent: [[Area]]\n---\n# Harbor Cranes\n\nA note.\n",
            None,
        );

        assert_eq!(reads, 2, "the note and its parent are each read once");
        assert_eq!(plan.display_title, "Harbor Cranes");
        assert_eq!(plan.title_source, SnapshotTitleSource::Heading);
        assert!(plan.consumed_title_heading.is_some());
        assert_eq!(plan.identity_title, "Harbor Cranes · 2026-10-16");
        assert_eq!(
            plan.projection.view.masthead.footer,
            vec![Inline::Text("Harbor Cranes · Oct 16, 2026".to_string())]
        );
        assert_eq!(plan.dated_stem, "harbor_cranes_261016");
        assert_eq!(
            plan.parent.as_ref().map(|parent| parent.route.as_str()),
            Some("Area")
        );
        assert_eq!(plan.source_digest.len(), 64);
        assert!(plan.projected_markdown.contains("Harbor Cranes"));
    }

    #[test]
    fn plan_title_precedence_keeps_frontmatter_heading_and_exact_override() {
        let with_frontmatter = concat!(
            "---\nparent: [[Area]]\ntitle: Frontmatter Name\n---\n",
            "# Body Heading\n\nA note.\n",
        );
        let (frontmatter, _) = plan_for_source(with_frontmatter, None);
        assert_eq!(frontmatter.display_title, "Frontmatter Name");
        assert_eq!(frontmatter.title_source, SnapshotTitleSource::Frontmatter);
        assert!(frontmatter.consumed_title_heading.is_none());
        assert!(frontmatter.projected_markdown.contains("Body Heading"));

        let (override_plan, _) =
            plan_for_source(with_frontmatter, Some("Exact Identity"));
        assert_eq!(override_plan.display_title, "Exact Identity");
        assert_eq!(override_plan.identity_title, "Exact Identity");
        assert_eq!(override_plan.title_source, SnapshotTitleSource::Override);
        assert!(override_plan.consumed_title_heading.is_none());
    }

    #[test]
    fn prose_plan_uses_prose_kicker_summary_dek_and_no_content_heading() {
        let (plan, _) = plan_for_source(
            "---\ntype: [[prose]]\nsummary: A short dek.\nparent: [[Area]]\n---\n# Harbor Cranes\n\nOpening runs from the masthead.\n\n## Later\n\nSection body.\n",
            None,
        );
        assert_eq!(plan.source_kind, "prose");
        assert_eq!(
            plan.projection.view.masthead.kicker,
            vec![Inline::Text("PROSE".to_string())]
        );
        assert_eq!(
            plan.projection.view.masthead.dek,
            Some(vec![Inline::Text("A short dek.".to_string())])
        );
        assert!(!plan.projected_markdown.contains("# Content"));
        assert!(!plan.projected_markdown.contains("snapshot-content"));
        assert!(
            plan.projected_markdown
                .contains("Opening runs from the masthead"),
            "{}",
            plan.projected_markdown
        );
        assert!(
            plan.projected_markdown.contains("Later"),
            "{}",
            plan.projected_markdown
        );
        assert!(
            !plan.projection.view.preamble.is_empty(),
            "prose opening should live in the preamble"
        );

        let (article, _) = plan_for_source(
            "---\ntype: [[article]]\nsummary: Legacy dek.\nparent: [[Area]]\n---\n# Harbor Cranes\n\nLegacy opening.\n",
            None,
        );
        assert_eq!(article.source_kind, "prose");
        assert_eq!(
            article.projection.view.masthead.kicker,
            vec![Inline::Text("PROSE".to_string())]
        );
        assert_eq!(
            article.projection.view.masthead.dek,
            Some(vec![Inline::Text("Legacy dek.".to_string())])
        );

        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/note_snapshot/prose-profile.projected.md");
        if std::env::var_os("BOB_UPDATE_GOLDENS").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            fs::write(&path, &plan.projected_markdown)
                .expect("update prose-profile golden");
            return;
        }
        let expected = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("read prose-profile golden {}: {error}", path.display())
        });
        assert_eq!(
            plan.projected_markdown,
            expected,
            "prose-profile golden: {}",
            path.display()
        );
    }
}
