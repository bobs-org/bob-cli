//! Vault-local link facts shared by inline parts and managed relations.

use std::{fs, path::Path};

use serde::Serialize;

use super::{
    note_tasks, slash_path, snapshot_title, stable_key, task_lane,
    LinkResolution, NoteView, Vault,
};
use crate::native::{
    agents::links::agent_link_spans, note_tasks::BlockIdLookup,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Target {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fragment_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lane: Option<&'static str>,
    chain_stems: Vec<String>,
    agent_stems: Vec<String>,
    mail: bool,
}

impl Vault<'_> {
    /// Resolve a decoded note path with an optional heading or block fragment.
    /// A block in prose is a note link, never a task inferred from its ID.
    pub(super) fn target(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        destination: &str,
    ) -> Target {
        let (name, fragment) = destination
            .split_once('#')
            .map_or((destination, None), |(name, id)| (name, Some(id)));
        let block = fragment.and_then(|s| s.strip_prefix('^'));
        let is_mail = |path: &Path| {
            !self.settings.gmail_folder.is_empty()
                && path.starts_with(&self.settings.gmail_folder)
        };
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
            lane: None,
            chain_stems: Vec::new(),
            agent_stems: Vec::new(),
            mail: is_mail(Path::new(name)),
        };
        let path = match self.note_index.resolve_detailed(Some(relative), name)
        {
            LinkResolution::Found(path) => path,
            LinkResolution::Ambiguous => {
                target.kind = "ambiguous";
                return target;
            }
            LinkResolution::Missing => return target,
        };
        target.mail |= is_mail(&path);
        target.path = Some(slash_path(&path));
        target.stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string);
        // For same-note links use the very scan that produced this request,
        // even if the underlying note changes while reporting it.
        let external = block
            .filter(|_| path != relative)
            .and_then(|_| fs::read_to_string(self.root.join(&path)).ok());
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
        target
    }
}
