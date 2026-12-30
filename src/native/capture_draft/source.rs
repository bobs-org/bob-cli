//! Read the task from the editor snapshot, including physical lines with no list role.
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
};

use serde::Serialize;

use super::Refusal;
use crate::native::{
    agent_tags,
    agents::links::strip_agent_links,
    capture::{line_spans, list_item_body},
    capture_drawers::{drawer_body_title, drawer_header_body, drawer_key},
    capture_language::{normalize_task_text, req_bullets::FREE_LEVELS},
    collect_done::{trailing_block_id_in_line, vault_relative_link_target},
    config,
    note_stamp::strip_note_stamp,
    note_tasks::{self, NoteTaskSettings},
    task_anatomy::{anatomy_for_note, AnatomyRole},
    task_demote,
    task_dependencies::opened_wikilink_spans,
    task_line_tags,
    task_reqs::{forest_for_note, ReqMark, MAX_REQ_DEPTH},
};

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Subtask,
    DroppedReq,
    CarriedReq,
    CodeBlock,
    EmptyDrawer,
}

#[derive(Debug, Serialize)]
pub(super) struct Omission {
    kind: Kind,
    count: usize,
}

impl fmt::Display for Omission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let noun = match self.kind {
            Kind::Subtask => "subtask",
            Kind::DroppedReq => "dropped requirement",
            Kind::CarriedReq => "carried requirement",
            Kind::CodeBlock => "code block",
            Kind::EmptyDrawer => "empty drawer",
        };
        write!(
            f,
            "{} {noun}{}",
            self.count,
            if self.count == 1 { "" } else { "s" }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Title,
    Req,
    Drawer,
    Note,
}

#[derive(Debug)]
pub(super) struct Row {
    pub line: usize,
    pub role: Role,
    pub depth: usize,
    pub body: String,
}

#[derive(Default)]
pub(super) struct Source {
    pub rows: Vec<Row>,
    pub left_out: Vec<Omission>,
    pub raised: usize,
}

impl Source {
    fn omit(&mut self, kind: Kind) {
        if let Some(entry) = self.left_out.iter_mut().find(|o| o.kind == kind) {
            entry.count += 1;
        } else {
            self.left_out.push(Omission { kind, count: 1 });
        }
    }

    fn finish(&mut self, target: Option<&str>) -> Result<(), Refusal> {
        let mut drawers = HashSet::new();
        let mut rows = std::mem::take(&mut self.rows).into_iter().peekable();
        while let Some(mut row) = rows.next() {
            if row.role == Role::Drawer {
                if rows.peek().is_none_or(|next| next.depth <= row.depth) {
                    self.omit(Kind::EmptyDrawer);
                    continue;
                }
                if !drawers.insert(drawer_key(&row.body)) {
                    return Err(Refusal::unsafe_row(
                        row.line,
                        "Capture would combine two drawers with the same name.",
                    ));
                }
                row.body = drawer_header_body(&row.body);
            }
            row.body = normalize_task_text(&row.body);
            if row.body.is_empty() {
                return Err(if row.role == Role::Title {
                    Refusal {
                        code: "task_has_no_text",
                        message:
                            "This task has no text after removing metadata."
                                .into(),
                    }
                } else {
                    Refusal::unsafe_row(row.line, "This bullet has no text.")
                });
            }
            if let Some(target) = target {
                for link in opened_wikilink_spans(&row.body).into_iter().rev() {
                    let at = link.open + 2;
                    if row.body[at..].starts_with('#') {
                        row.body.insert_str(at, target);
                    }
                }
            }
            self.rows.push(row);
        }
        Ok(())
    }
}

fn clean_title(title: &str) -> String {
    let mut words = strip_agent_links(title);
    let tags = task_line_tags::read(
        &words,
        &config::load_task_tags_config(&config::config_path()).catalog,
    );
    let mut cuts = tags
        .present
        .into_iter()
        .chain(tags.bob_owned)
        .map(|tag| tag.span)
        .chain(
            agent_tags::line_tag_spans(&words)
                .into_iter()
                .map(|(start, end, _)| start..end),
        )
        .collect::<Vec<_>>();
    cuts.sort_unstable_by_key(|span| span.start);
    cuts.dedup();
    for cut in cuts.into_iter().rev() {
        words.replace_range(cut, "");
    }
    words
}

fn note_body(body: &str) -> String {
    let text = strip_note_stamp(body).trim_end();
    let text = trailing_block_id_in_line(text)
        .and_then(|id| text.strip_suffix(&format!("^{id}")))
        .unwrap_or(text);
    strip_agent_links(text)
}

pub(super) fn read(
    buffer: &str,
    line: usize,
    note: Option<&Path>,
    settings: &NoteTaskSettings,
) -> Result<Source, Refusal> {
    let lines = line_spans(buffer);
    let scan = note_tasks::scan(buffer, settings);
    let task = line
        .checked_sub(1)
        .and_then(|i| scan.task_at(i))
        .ok_or_else(|| Refusal {
            code: "not_a_task",
            message: format!("Line {line} is not a task in live Markdown."),
        })?;
    let target = note
        .map(|path| vault_relative_link_target(path, "source note"))
        .transpose()
        .map_err(|err| Refusal::unsafe_row(line, err))?;
    let title = task_demote::task_title(
        lines[task.line_index].text,
        task,
        &settings.global_filter,
    );
    let mut source = Source::default();
    source.rows.push(Row {
        line,
        role: Role::Title,
        depth: 0,
        body: clean_title(&title),
    });

    let reqs = forest_for_note(&lines, &scan, settings);
    let roles: HashMap<_, _> = anatomy_for_note(&lines, &scan, &reqs, settings)
        .into_iter()
        .filter(|row| row.owner_line == task.line_index)
        .map(|row| (row.line_index, row))
        .collect();
    let reqs: HashMap<_, _> = reqs.iter().map(|r| (r.line_index, r)).collect();
    // Only retained containers can own a row. Track the nearest requirement
    // separately so its two note levels do not consume requirement depth.
    let mut parents = HashMap::from([(task.line_index, (0usize, 0usize))]);
    for (i, span) in lines
        .iter()
        .enumerate()
        .skip(line)
        .take_while(|(_, s)| s.end <= task.block_end)
    {
        let info = &scan.markdown.lines[i];
        let Some(&(parent, req_depth)) =
            info.parent.and_then(|p| parents.get(&p))
        else {
            continue;
        };
        let Some(row) = roles.get(&i) else {
            if let Some(f) = info.fence {
                let fence = &scan.markdown.fences[f];
                if fence.info.split_whitespace().next() != Some("sase") {
                    source.omit(Kind::CodeBlock);
                }
            } else if !span.text.trim().is_empty() {
                let owner = &mut source.rows[parent];
                if owner.role == Role::Drawer {
                    return Err(Refusal::unsafe_row(
                        i + 1,
                        "A drawer entry needs a bullet.",
                    ));
                }
                owner.body.push(' ');
                owner.body.push_str(span.text.trim());
            }
            continue;
        };
        let body = list_item_body(span.text).unwrap_or_default().trim();
        let (role, text) = match row.role {
            AnatomyRole::Subtask => {
                source.omit(Kind::Subtask);
                continue;
            }
            AnatomyRole::Req => {
                let req = reqs.get(&i).ok_or_else(|| {
                    Refusal::unsafe_row(
                        i + 1,
                        "Cannot identify this requirement.",
                    )
                })?;
                match req.mark {
                    ReqMark::Dropped => {
                        source.omit(Kind::DroppedReq);
                        continue;
                    }
                    ReqMark::Carried => {
                        source.omit(Kind::CarriedReq);
                        continue;
                    }
                    ReqMark::Unknown(_) => {
                        return Err(Refusal::unsafe_row(
                            i + 1,
                            "Unrecognized requirement checkbox.",
                        ))
                    }
                    ReqMark::Open | ReqMark::LegacyMet => {
                        (Role::Req, strip_agent_links(req.semantic_text()))
                    }
                }
            }
            AnatomyRole::Drawer => {
                let (title, _) =
                    drawer_body_title(body).expect("classified drawer");
                (Role::Drawer, title.to_owned())
            }
            AnatomyRole::Checklist => (
                Role::Note,
                note_body(
                    body.split_once(']').map_or(body, |(_, s)| s.trim_start()),
                ),
            ),
            AnatomyRole::Note => (Role::Note, note_body(body)),
            _ => continue,
        };
        let (depth, req_depth) = if role == Role::Req {
            let depth = (req_depth + 1).min(MAX_REQ_DEPTH);
            (depth, depth)
        } else {
            (
                (source.rows[parent].depth + 1)
                    .min(req_depth + usize::from(FREE_LEVELS)),
                req_depth,
            )
        };
        source.raised += usize::from(depth < row.depth);
        parents.insert(i, (source.rows.len(), req_depth));
        source.rows.push(Row {
            line: i + 1,
            role,
            depth,
            body: text,
        });
    }
    source.finish(target.as_deref())?;
    Ok(source)
}
