//! Vault-local link facts shared by inline parts and managed relations.

use std::{collections::HashMap, path::Path};

use serde::Serialize;

use super::{
    line_links, note_tasks, percent_decode, reports::Report, slash_path,
    snapshot_title, stable_key, task_lane, AnatomyRole, AnatomyRow,
    LinkResolution, NoteView, Vault,
};
use crate::native::{
    agents::links::agent_link_spans,
    done_archive::is_archive_path,
    note_tasks::BlockIdLookup,
    relation_labels::{self, relation_label_key, Prefs},
    task_relations::{parse::relation_entries_by_offset, RelationEntryKind},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Target {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fragment_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lane: Option<&'static str>,
    chain_stems: Vec<String>,
    agent_stems: Vec<String>,
    mail: bool,
    /// The note is in the `done/` archive.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Relation {
    kind: &'static str,
    origin: &'static str,
    targets: Vec<RelationTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct RelationTarget {
    display: String,
    /// As stored. On a Linked From line it is the other task's label, read
    /// from that task's side.
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    /// The one sentence that says what the label means.
    #[serde(skip_serializing_if = "Option::is_none")]
    label_description: Option<String>,
    /// The label is the one Bob itself gives a new report's reading task,
    /// so it does not show that somebody chose it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    default_label: bool,
    /// A generated `💬 mentions` entry. It never has a label.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    mention: bool,
    #[serde(flatten)]
    target: Target,
}

impl Vault<'_> {
    pub(super) fn relations(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        owned: &[&AnatomyRow],
    ) -> Vec<Relation> {
        owned
            .iter()
            .filter_map(|row| {
                let kind = row.kind?;
                if row.role != AnatomyRole::Link
                    || !matches!(
                        kind,
                        "depends-on" | "blocks" | "links" | "linked-from"
                    )
                {
                    return None;
                }
                let line = note.line(row.line_index);
                let mut entries: HashMap<_, _> =
                    relation_entries_by_offset(line).into_iter().collect();
                let targets = line_links(line)
                    .into_iter()
                    .filter_map(|link| {
                        let raw = link.destination(line);
                        let (display, target) = self.local_target(
                            relative,
                            note,
                            raw,
                            link.alias.unwrap_or_default(),
                            link.embed,
                        )?;
                        let entry = entries.remove(&link.start);
                        let mention = entry.as_ref().is_some_and(|entry| {
                            entry.kind == RelationEntryKind::Mention
                        });
                        let label = entry.and_then(|entry| entry.label);
                        let default_label = target.report.is_some()
                            && label.as_deref().is_some_and(|label| {
                                self.reports.is_default_label(label)
                            });
                        Some(RelationTarget {
                            display,
                            default_label,
                            label_description: label
                                .as_deref()
                                .and_then(|label| self.label_sentence(label)),
                            label,
                            mention,
                            target,
                        })
                    })
                    .collect();
                Some(Relation {
                    kind,
                    origin: row.origin?.name(),
                    targets,
                })
            })
            .collect()
    }

    /// The sentence for a relation label. The first label reads the journal;
    /// nothing here scans the vault for the label catalog.
    fn label_sentence(&mut self, label: &str) -> Option<String> {
        let root = self.root;
        let warnings = &mut self.warnings;
        let prefs = self.label_prefs.get_or_insert_with(|| {
            match relation_labels::load_prefs(root) {
                Ok((prefs, found)) => {
                    warnings.extend(found);
                    prefs
                }
                Err(error) => {
                    warnings.push(format!(
                        "relation label descriptions are left out: {error}"
                    ));
                    Prefs::default()
                }
            }
        });
        relation_labels::label_description(prefs, &relation_label_key(label))
            .map(str::to_owned)
    }

    /// A link's display text and target, or `None` for an agent link.
    pub(super) fn local_target(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        raw: &str,
        label: String,
        embed: bool,
    ) -> Option<(String, Target)> {
        let agent_prefix = format!("{}/", self.agents_folder);
        (!percent_decode(raw)
            .trim_start_matches("./")
            .starts_with(&agent_prefix))
        .then(|| self.any_target(relative, note, raw, label, embed))
    }

    /// [`Self::local_target`] for prose where an agent link is just a link.
    pub(super) fn any_target(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        raw: &str,
        label: String,
        embed: bool,
    ) -> (String, Target) {
        let decoded = percent_decode(raw);
        let destination = decoded.trim_start_matches("./");
        let target = self.target(relative, note, destination, embed);
        let display = if label.is_empty() {
            target.stem.clone().unwrap_or_else(|| {
                let name = destination.split('#').next().unwrap_or_default();
                name.rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches(".md")
                    .to_owned()
            })
        } else {
            label
        };
        (display, target)
    }

    /// Resolve a decoded note path with an optional heading or block fragment.
    /// A block in prose is a note link, never a task inferred from its ID.
    fn target(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        destination: &str,
        embed: bool,
    ) -> Target {
        let (name, fragment) = destination
            .split_once('#')
            .map_or((destination, None), |(name, id)| (name, Some(id)));
        let block = fragment.and_then(|s| s.strip_prefix('^'));
        let mail = (!self.settings.gmail_folder.is_empty()
            && Path::new(name).starts_with(&self.settings.gmail_folder))
            || self.mail_link(relative, name).is_some();
        let mut target = Target {
            kind: "missing",
            path: None,
            stem: None,
            fragment_kind: fragment.map(|_| {
                if block.is_some() {
                    "block"
                } else {
                    "heading"
                }
            }),
            locator: None,
            title: None,
            report: None,
            lane: None,
            chain_stems: Vec::new(),
            agent_stems: Vec::new(),
            mail,
            archived: false,
        };
        let path = match self.resolve_note(Some(relative), name) {
            Ok(LinkResolution::Found(path)) => path,
            Ok(LinkResolution::Ambiguous) => {
                target.kind = "ambiguous";
                return target;
            }
            Ok(LinkResolution::Missing) => return target,
            Err(error) => {
                if !self.warnings.contains(&error.message) {
                    self.warnings.push(error.message);
                }
                return target;
            }
        };
        target.archived = is_archive_path(&path);
        target.mail |= self.is_mail(&path);
        target.path = Some(slash_path(&path));
        target.stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string);
        // For same-note links use the very scan that produced this request,
        // even if the underlying note changes while reporting it.
        let external = block
            .filter(|_| path != relative)
            .and_then(|_| self.note_text(&path).ok());
        target.chain_stems = self
            .parent_chain(&path, external.as_deref())
            .into_iter()
            .map(|entry| entry.stem)
            .collect();
        target.kind = "note";
        if let Some(id) = block {
            let external_scan;
            let (scan, contents) = if path == relative {
                (&note.scan, note.contents)
            } else if let Some(contents) = external.as_deref() {
                external_scan = note_tasks::scan(contents, self.settings);
                (&external_scan, contents)
            } else {
                target.kind = "missing";
                return target;
            };
            match scan.by_block_id(id) {
                BlockIdLookup::Found(task) => {
                    target.kind = "task";
                    target.locator =
                        Some(stable_key(&path, scan, task, self.settings));
                    target.lane = Some(task_lane(task).as_str());
                    target.title = Some(snapshot_title(
                        &task.description,
                        &format!("{}/", self.agents_folder),
                    ));
                    let line = contents
                        .lines()
                        .nth(task.line_index)
                        .unwrap_or_default();
                    if !embed {
                        target.report = self.task_report(&path, id, line);
                    }
                    target.agent_stems =
                        agent_link_spans(line, self.agents_folder)
                            .iter()
                            .map(|link| link.stem().to_owned())
                            .collect();
                }
                BlockIdLookup::NotATask { .. } => {}
                BlockIdLookup::Missing => target.kind = "missing",
                BlockIdLookup::Duplicate(_) => target.kind = "ambiguous",
            }
        }
        if !embed && target.kind == "note" {
            target.report = self.note_report(&path);
        }
        target
    }
}
