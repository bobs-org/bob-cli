//! Join the list anatomy to the physical Markdown lines it deliberately skips.

use std::{collections::HashMap, path::Path};

use serde::Serialize;

use super::{
    attachments::Attachments,
    is_refusal_row, list_item_body, note_lead,
    parts::{Metadata, Part},
    snapshot_notes, snapshot_reqs, snapshot_title, stable_key,
    strip_note_stamp, task_lane, AnatomyRole, AnatomyRow, ExportPosition,
    NoteTask, NoteView, Snapshot, SnapshotReq, Vault,
};
use crate::native::{capture_drawers::drawer_body_title, markdown};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Row {
    #[serde(skip)]
    pub(super) line: usize,
    id: String,
    parent: Option<String>,
    depth: usize,
    #[serde(flatten)]
    content: Content,
    #[serde(skip_serializing_if = "Option::is_none")]
    parts: Option<Vec<Part>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
enum Content {
    Req {
        req_n: usize,
        path: String,
        state: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        created_at: Option<String>,
    },
    Note {
        #[serde(skip_serializing_if = "Option::is_none")]
        stamp: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        signer: Option<String>,
    },
    Drawer {
        name: String,
    },
    Checklist {
        checked: bool,
    },
    Code {
        info: String,
        text: String,
    },
    Continuation,
    Subtask {
        title: String,
        locator: String,
        lane: &'static str,
    },
}

impl Snapshot {
    /// Count positions in the same source order as the attachment parts.
    /// This includes repeated embeds even when they share a single owner.
    pub(super) fn attachment_positions(
        &self,
        title_line: usize,
        index: usize,
    ) -> Vec<ExportPosition> {
        let mut positions = Vec::new();
        let mut counts = HashMap::new();
        let title = ("title", title_line, self.title_parts.as_slice());
        let rows = self.rows.iter().filter_map(|row| {
            let kind = match row.content {
                Content::Req { .. } => "requirement",
                Content::Note { .. } => "note",
                Content::Drawer { .. } => "drawer",
                Content::Checklist { .. } => "checklist",
                Content::Code { .. } => return None,
                Content::Continuation => "continuation",
                Content::Subtask { .. } => "subtask",
            };
            Some((kind, row.line, row.parts.as_deref()?))
        });
        for (owner_kind, line, parts) in std::iter::once(title).chain(rows) {
            let owner_position = counts.entry(owner_kind).or_insert(0);
            *owner_position += 1;
            let mut embed_position = 0;
            for part in parts {
                if let Part::Embed { attachment } = part {
                    embed_position += 1;
                    if *attachment == index {
                        positions.push(ExportPosition {
                            owner_kind,
                            owner_position: *owner_position,
                            embed_position,
                            line,
                        });
                    }
                }
            }
        }
        positions
    }
}

fn checkbox_text(body: &str) -> &str {
    body.split_once(']')
        .map_or(body, |(_, rest)| rest.trim_start())
}

impl Vault<'_> {
    pub(super) fn snapshot(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
        owned: &[&AnatomyRow],
    ) -> Snapshot {
        let line = note.line(task.line_index);
        let title = checkbox_text(list_item_body(line).unwrap_or(line));
        let reqs = snapshot_reqs(note, task);
        let mut attachments = Attachments::default();
        let mut metadata = Metadata::default();
        let title_parts = self.parts(
            relative,
            note,
            title,
            "title",
            &mut attachments,
            Some(&mut metadata),
        );
        let rows =
            self.rows(relative, note, task, owned, &reqs, &mut attachments);
        Snapshot {
            title: snapshot_title(
                &task.description,
                &format!("{}/", self.agents_folder),
            ),
            reqs,
            notes: snapshot_notes(note, owned),
            images: self.snapshot_images(note, line, owned),
            title_parts,
            rows,
            attachments: attachments.entries,
            metadata,
            relations: self.relations(relative, note, owned),
        }
    }

    fn rows(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
        owned: &[&AnatomyRow],
        reqs: &[SnapshotReq],
        attachments: &mut Attachments,
    ) -> Vec<Row> {
        let roles: HashMap<_, _> =
            owned.iter().map(|row| (row.line_index, row.role)).collect();
        let req_by_line: HashMap<_, _> = note
            .reqs
            .iter()
            .filter(|req| req.owner_line == task.line_index)
            .map(|req| req.line_index)
            .zip(reqs)
            .collect();
        let mut rows: Vec<Row> = Vec::new();
        // Only emitted containers can own another row. This excludes entire
        // managed subtrees and stops at the first nested task, even for
        // continuations and fences that have no anatomy role of their own.
        let mut parents = HashMap::<usize, usize>::new();
        let end = note.contents[..task.block_end].lines().count();
        for index in task.line_index + 1..end {
            if note.answers.contains(&index) {
                continue;
            }
            let info = &note.scan.markdown.lines[index];
            let (parent, depth) = match info.parent {
                Some(p) if p == task.line_index => (None, 1),
                Some(p) if let Some(&index) = parents.get(&p) => {
                    let row = &rows[index];
                    (Some(row.id.clone()), row.depth + 1)
                }
                _ => continue,
            };
            let line = note.line(index);
            let body = list_item_body(line).unwrap_or(line).trim();
            let (content, text) = match roles.get(&index) {
                Some(AnatomyRole::Req) => {
                    let req = req_by_line[&index];
                    (
                        Content::Req {
                            req_n: req.n,
                            path: req.path.clone(),
                            state: req.state,
                            created_at: req.created_at.clone(),
                        },
                        Some(req.text.as_str()),
                    )
                }
                Some(AnatomyRole::Note) if !is_refusal_row(line) => {
                    let (stamp, signer) = note_lead(body);
                    (
                        Content::Note { stamp, signer },
                        Some(strip_note_stamp(body)),
                    )
                }
                Some(AnatomyRole::Drawer) => {
                    let (name, _) =
                        drawer_body_title(body).expect("classified drawer");
                    (
                        Content::Drawer {
                            name: name.to_owned(),
                        },
                        Some(name),
                    )
                }
                Some(AnatomyRole::Checklist) => (
                    Content::Checklist {
                        checked: body.starts_with("[x]")
                            || body.starts_with("[X]"),
                    },
                    Some(checkbox_text(body)),
                ),
                Some(AnatomyRole::Subtask) => {
                    let subtask =
                        note.scan.task_at(index).expect("classified subtask");
                    (
                        Content::Subtask {
                            title: snapshot_title(
                                &subtask.description,
                                &format!("{}/", self.agents_folder),
                            ),
                            locator: stable_key(
                                relative,
                                &note.scan,
                                subtask,
                                self.settings,
                            ),
                            lane: task_lane(subtask).as_str(),
                        },
                        Some(checkbox_text(body)),
                    )
                }
                Some(_) => continue,
                None if let Some(f) = info.fence => {
                    let fence = &note.scan.markdown.fences[f];
                    let text =
                        fence.payload(note.contents).unwrap_or_else(|| {
                            // An unclosed ordinary fence still owns its body.
                            note.lines[index + 1..fence.end_line]
                                .iter()
                                .map(|line| {
                                    &line[markdown::strip_indent(
                                        line,
                                        fence.marker.content_indent_col,
                                    )..]
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                    (
                        Content::Code {
                            info: fence.info.trim().to_owned(),
                            text,
                        },
                        None,
                    )
                }
                None => (Content::Continuation, Some(line.trim())),
            };
            let id = format!("r{}", rows.len() + 1);
            let parts = text.map(|text| {
                self.parts(relative, note, text, &id, attachments, None)
            });
            if !matches!(content, Content::Subtask { .. }) {
                parents.insert(index, rows.len());
            }
            rows.push(Row {
                line: index + 1,
                id,
                parent,
                depth,
                content,
                parts,
            });
        }
        rows
    }
}
