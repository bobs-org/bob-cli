//! Report facts for a linked ref note or the task it points back to.
//! Follow only links on the task line, never a walk of the reference library.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{line_links, percent_decode, slash_path, LinkResolution, Vault};
use crate::native::{
    config,
    highlights_ref::{local_links::StoredSourceRepo, split_frontmatter},
    ref_library::{self, front_string, ParsedFrontmatter},
    ref_tasks::{find_managed_embed, find_trackers, ManagedEmbed},
    relation_labels::relation_label_key,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    captured: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo: Option<StoredSourceRepo>,
}

#[derive(Clone)]
struct ReportNote {
    report: Report,
    reading: Option<ManagedEmbed>,
    legacy_tracker: bool,
}

/// Multiple links can name the same note, and two notes can share a store.
/// Keep misses too, so a damaged record is tried only once per scan.
pub(super) struct Reports {
    dir: PathBuf,
    notes: HashMap<PathBuf, Option<ReportNote>>,
    repos: HashMap<PathBuf, Option<StoredSourceRepo>>,
    /// The key of `highlights.report_task_relation`, read by the first
    /// label on a link to a report.
    default_label: Option<Option<String>>,
}

impl Reports {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            dir: ref_library::configured_ref_dir(root),
            notes: HashMap::new(),
            repos: HashMap::new(),
            default_label: None,
        }
    }

    /// Whether `bob ref create -R` gives new reports this label. A setting
    /// that Bob cannot read gives them none.
    pub(super) fn is_default_label(&mut self, label: &str) -> bool {
        let default = self.default_label.get_or_insert_with(|| {
            let highlights =
                config::load_highlights_config(&config::config_path()).ok()?;
            let label = highlights.report_task_relation().ok()??;
            Some(relation_label_key(label))
        });
        default.as_deref() == Some(relation_label_key(label).as_str())
    }

    fn parse(
        &mut self,
        root: &Path,
        under_ref: &Path,
        contents: &str,
    ) -> Option<ReportNote> {
        let (lines, body) = split_frontmatter(contents)
            .unwrap_or_else(|| (Vec::new(), contents.to_owned()));
        let front = ParsedFrontmatter::parse(&lines);
        let (_, origin) = ref_library::reference_type_and_origin(
            &slash_path(under_ref),
            &front,
        );
        if origin != "agent-report" {
            return None;
        }
        let repo =
            front_string(&front, "source_markdown").and_then(|pointer| {
                self.repos
                    .entry(PathBuf::from(&pointer))
                    .or_insert_with(|| {
                        ref_library::saved_source_repo(root, &pointer)
                    })
                    .clone()
            });
        Some(ReportNote {
            report: Report {
                title: front_string(&front, "title"),
                captured: front_string(&front, "captured"),
                agent: ref_library::reference_producer(&front)
                    .map(|producer| producer.name),
                repo,
            },
            reading: find_managed_embed(&body),
            legacy_tracker: !find_trackers(&body).is_empty(),
        })
    }
}

impl Vault<'_> {
    fn report_note(&mut self, path: &Path) -> Option<ReportNote> {
        if let Some(known) = self.reports.notes.get(path) {
            return known.clone();
        }
        let absolute = self.root.join(path);
        if !ref_library::is_library_member_path(&self.reports.dir, &absolute) {
            return None;
        }
        let contents = self.note_text(path).ok()?;
        let under_ref = absolute.strip_prefix(&self.reports.dir).ok()?;
        let note = self.reports.parse(self.root, under_ref, &contents);
        self.reports.notes.insert(path.to_path_buf(), note.clone());
        note
    }

    pub(super) fn note_report(&mut self, path: &Path) -> Option<Report> {
        Some(self.report_note(path)?.report)
    }

    pub(super) fn task_report(
        &mut self,
        path: &Path,
        id: &str,
        line: &str,
    ) -> Option<Report> {
        if id == "ref"
            && let Some(note) = self.report_note(path)
            && note.legacy_tracker
        {
            return Some(note.report);
        }
        // A mention alone says nothing about ownership. The note's
        // managed embed must point to this exact residence and block.
        line_links(line)
            .into_iter()
            .filter(|link| !link.embed)
            .find_map(|link| {
                let name = percent_decode(&link.target);
                let reference = self
                    .note_index
                    .resolve(Some(path), name.trim_start_matches("./"))?;
                let note = self.report_note(&reference)?;
                let reading = note.reading?;
                if reading.block_id != id {
                    return None;
                }
                match self
                    .resolve_note(Some(&reference), &reading.target)
                    .ok()?
                {
                    LinkResolution::Found(found) if found == path => {
                        Some(note.report)
                    }
                    _ => None,
                }
            })
    }
}
