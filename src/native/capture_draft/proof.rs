//! A candidate must mean one plain task in both parsers and write the expected block.
use std::{ops::Range, path::Path};

use super::{
    source::{Role, Row},
    Refusal,
};
use crate::native::{
    agent_tags, capture,
    capture_editor_policies::EditorPolicies,
    capture_language::{
        self as language, AuthoredSubBullet, CaptureKind, EditorMode, Severity,
        SpanKind,
    },
    capture_links,
    daily_headline::markdown_link_span,
    gmail::ids::find_gmail_urls,
    note_tasks::NoteTaskSettings,
    task_anatomy::{task_anatomy, AnatomyRole},
    task_block_layout,
};

/// A problem with a byte range can be retried by quoting punctuation there.
/// A semantic refusal (e.g. an agent request) must never be worked around.
struct Problem {
    range: Option<Range<usize>>,
    reason: String,
}

impl Problem {
    fn at(range: Range<usize>, reason: impl Into<String>) -> Self {
        Self {
            range: Some(range),
            reason: reason.into(),
        }
    }
    fn stop(reason: impl Into<String>) -> Self {
        Self {
            range: None,
            reason: reason.into(),
        }
    }
}

struct Candidate<'a> {
    rows: &'a [Row],
    text: String,
    // Ranges exclude indentation, list and requirement markers.
    bodies: Vec<Range<usize>>,
}

impl<'a> Candidate<'a> {
    fn new(rows: &'a [Row]) -> Self {
        let mut text = String::new();
        let mut bodies = Vec::new();
        for row in rows {
            if row.depth > 0 {
                text.push('\n');
                text.push_str(&"  ".repeat(row.depth - 1));
                text.push_str("- ");
            }
            if row.role == Role::Req {
                text.push_str("[ ] ");
            }
            let start = text.len();
            text.push_str(&row.body);
            bodies.push(start..text.len());
        }
        Self { rows, text, bodies }
    }

    fn index(&self, offset: usize) -> usize {
        self.bodies
            .partition_point(|r| r.end < offset)
            .min(self.rows.len() - 1)
    }

    fn escape(&mut self, range: &Range<usize>) -> bool {
        let index = self.index(range.start);
        let body = self.bodies[index].clone();
        if self.rows[index].role == Role::Drawer {
            return false;
        }
        let start = range.start.max(body.start);
        let end = range.end.min(body.end);
        let Some(part) = self.text.get(start..end) else {
            return false;
        };
        let Some(at) = part.char_indices().find_map(|(i, ch)| {
            let at = start + i;
            if !ch.is_ascii_punctuation()
                || ch == '\\'
                || self.text[..at].ends_with('\\')
            {
                return None;
            }
            let word_start = self.text[body.start..at]
                .rfind(' ')
                .map_or(body.start, |i| body.start + i + 1);
            let word = self.text[word_start..body.end]
                .split_whitespace()
                .next()
                .unwrap_or_default();
            if word.contains("://")
                || capture_links::is_protected_markup_range(
                    &self.text,
                    at,
                    at + 1,
                )
                || self.text[body.start..=at].match_indices('[').any(
                    |(i, _)| {
                        markdown_link_span(&self.text, body.start + i)
                            .is_some_and(|(_, end)| at < end)
                    },
                )
            {
                return None;
            }
            Some(at)
        }) else {
            return false;
        };
        self.text.insert(at, '\\');
        self.bodies[index].end += 1;
        for body in &mut self.bodies[index + 1..] {
            body.start += 1;
            body.end += 1;
        }
        true
    }

    /// Align the candidate, original and result together. Only a slash added
    /// here before punctuation is optional in the result. An original slash
    /// must still be present, even if the parser treated it as an escape.
    fn compare(&self, index: usize, actual: &str) -> Result<(), Problem> {
        let range = &self.bodies[index];
        let actual = language::normalize_task_text(actual);
        let mut parsed = actual.chars().peekable();
        let mut typed = self.text[range.clone()].char_indices();
        for original in self.rows[index].body.chars() {
            let (i, ch) = typed.next().expect("candidate contains original");
            if ch == '\\' && original != '\\' {
                typed.next();
                parsed.next_if_eq(&'\\');
            }
            if parsed.next() != Some(original) {
                return Err(Problem::at(
                    range.start + i..range.end,
                    "Capture would change the text.",
                ));
            }
        }
        if parsed.next().is_some() {
            return Err(Problem::at(
                range.end..range.end,
                "Capture would add text.",
            ));
        }
        Ok(())
    }

    fn compare_rows(
        &self,
        title: &str,
        bullets: &[AuthoredSubBullet],
    ) -> Result<(), Problem> {
        self.compare(0, title)?;
        if bullets.len() + 1 != self.rows.len() {
            return Err(Problem::stop(
                "Capture would change the number of bullets.",
            ));
        }
        for (i, bullet) in bullets.iter().enumerate() {
            let index = i + 1;
            let row = &self.rows[index];
            if bullet.depth.indent_units() != row.depth
                || bullet.req.is_some() != (row.role == Role::Req)
                || bullet.drawer.is_some() != (row.role == Role::Drawer)
                || bullet.drawer.as_ref().is_some_and(|d| !d.exact)
                || bullet.row_id.is_some()
                || bullet.task_id.is_some()
                || bullet.move_task.is_some()
                || bullet.move_choice.is_some()
                || bullet.relationships.is_some()
                || bullet.clip.is_some()
                || bullet.slot
            {
                return Err(Problem::at(
                    self.bodies[index].clone(),
                    "Capture would change this bullet's role or nesting.",
                ));
            }
            let body = if row.role == Role::Req {
                bullet.body.strip_prefix("[ ] ").ok_or_else(|| {
                    Problem::stop("Capture would change a requirement.")
                })?
            } else {
                &bullet.body
            };
            self.compare(index, body)?;
        }
        Ok(())
    }

    fn check(
        &self,
        policies: &EditorPolicies,
        settings: &NoteTaskSettings,
    ) -> Result<(), Problem> {
        let editor =
            language::parse_for_editor_with(&self.text, &policies.options());
        let spans = editor
            .spans
            .iter()
            .chain(editor.items.iter().flat_map(|item| &item.spans));
        let markers = spans
            .filter(|span| {
                use SpanKind::*;
                match span.kind {
                    WikilinkDelimiter | WikilinkTarget | WikilinkHeading
                    | WikilinkBlockId | WikilinkAlias => false,
                    ReqMarker => {
                        self.rows[self.index(span.start)].role != Role::Req
                    }
                    DrawerBullet | DrawerMarker => {
                        self.rows[self.index(span.start)].role != Role::Drawer
                    }
                    _ => true,
                }
            })
            .map(|s| {
                Problem::at(
                    s.start..s.end,
                    match s.kind {
                        SpanKind::PomodoroClose => {
                            "Would close a Pomodoro.".to_owned()
                        }
                        SpanKind::RefUrl => {
                            "Would save a reference.".to_owned()
                        }
                        _ => format!(
                            "Capture reads this as {}.",
                            s.kind.label().replace('_', " ")
                        ),
                    },
                )
            });
        let errors = editor
            .diagnostics
            .iter()
            .chain(editor.items.iter().flat_map(|item| &item.diagnostics))
            .filter(|d| d.severity == Severity::Error)
            .map(|d| Problem {
                range: d.range.map(|(start, end)| start..end),
                reason: d.message.clone(),
            });
        if let Some(problem) = markers
            .chain(errors)
            .min_by_key(|p| p.range.as_ref().map_or(usize::MAX, |r| r.start))
        {
            return Err(problem);
        }
        let [item] = editor.items.as_slice() else {
            return Err(Problem::stop("Capture needs exactly one task."));
        };
        if editor.global_destination.is_some()
            || item.mode != EditorMode::Task
            || item.has_local_destination
            || item.route.is_some()
            || item.section.is_some()
            || item.block_id.is_some()
            || item.list.is_some()
            || item.has_clip
            || !item.needs.is_empty()
            || !editor.needs.is_empty()
            || !item.sase_block.is_no_edit()
        {
            return Err(Problem::stop("Capture needs one complete task without actions or a destination."));
        }
        self.compare_rows(&item.body, &item.sub_bullets)?;
        let draft = language::parse_capture_draft_with_options_coded(
            &self.text,
            None,
            None,
            &policies.capture_options(),
        )
        .map_err(|error| Problem {
            range: error.span.map(|(start, end)| start..end),
            reason: error.message,
        })?;
        let [item] = draft.items.as_slice() else {
            return Err(Problem::stop("Capture would create multiple items."));
        };
        let p = &item.parsed;
        if draft.global.is_some()
            || draft.template.is_some()
            || item.list.is_some()
            || !matches!(p.kind, CaptureKind::Task)
            || p.route.is_some()
            || p.has_clip_site()
            || p.scheduled_offset.is_some()
            || p.priority_level.is_some()
            || p.fresh.is_some()
            || !p.task_tags.is_empty()
            || p.snooze.is_some()
            || !p.dependencies.is_empty()
            || !p.blocked_tasks.is_empty()
            || !p.relations.is_empty()
            || p.dependency_target.is_some()
            || p.type_marker.is_some()
            || p.merge_in.is_some()
            || !p.sase_block.is_no_edit()
        {
            return Err(Problem::stop(
                "Capture would apply another action or task setting.",
            ));
        }
        let bodies = std::iter::once(&p.body)
            .chain(p.sub_bullets.iter().map(|b| &b.body));
        let tagged = bodies
            .clone()
            .position(|b| !agent_tags::line_tags(b).is_empty());
        if capture::tags_agent(item) || tagged.is_some() {
            let at = self.bodies[tagged.unwrap_or(0)].end;
            return Err(Problem::at(at..at, "Capture would request an agent."));
        }
        if let Some(index) = bodies
            .enumerate()
            .find_map(|(i, b)| (!find_gmail_urls(b).is_empty()).then_some(i))
        {
            let at = self.bodies[index].end;
            return Err(Problem::at(
                at..at,
                "Capture could rewrite a Gmail URL.",
            ));
        }
        self.compare_rows(&p.body, &p.sub_bullets)?;
        self.check_layout(p, settings)
    }

    fn check_layout(
        &self,
        p: &language::ParsedCaptureText,
        settings: &NoteTaskSettings,
    ) -> Result<(), Problem> {
        let mut block =
            capture::format_task_line(&p.body, "2000-01-01", None, None, None);
        for child in capture::draft_child_rows(p)
            .map_err(|_| Problem::stop("Cannot lay out these bullets."))?
        {
            block.push('\n');
            block.push_str(&child);
        }
        let final_block =
            task_block_layout::canonicalize_new_task_block(&block, settings)
                .map_or(block, |v| v.updated);
        // Removing a stamp or an ID can turn prose into a managed row
        // even when the capture parsers both saw an ordinary bullet.
        let anatomy = task_anatomy(
            &final_block,
            &settings.global_filter,
            &settings.gmail_folder,
        );
        let mut roles = anatomy.iter();
        let mut lines = final_block.lines().skip(1);
        let mut expected = Vec::new();
        let mut loose = Vec::new();
        let mut notes = Vec::new();
        let mut drawers = Vec::new();
        let mut group = &mut expected;
        for (i, row) in self.rows.iter().enumerate().skip(1) {
            if row.depth == 1 {
                group = match row.role {
                    Role::Req => &mut expected,
                    Role::Drawer
                        if row.body.eq_ignore_ascii_case("**Notes**") =>
                    {
                        &mut notes
                    }
                    Role::Drawer => &mut drawers,
                    _ => &mut loose,
                };
            }
            group.push((i, row.depth));
        }
        // New tasks file loose note subtrees after existing Notes entries.
        let file = !expected.is_empty() && !loose.is_empty();
        if file {
            if notes.is_empty() {
                notes.push((0, 1));
            }
            for (_, depth) in &mut loose {
                *depth += 1;
            }
        } else {
            expected.append(&mut loose);
        }
        expected.extend(notes);
        expected.extend(loose);
        expected.extend(drawers);
        for (i, depth) in expected {
            let row = &self.rows[i];
            let line = lines.next().unwrap_or_default();
            let role = match row.role {
                Role::Title | Role::Drawer => AnatomyRole::Drawer,
                Role::Req => AnatomyRole::Req,
                Role::Note => AnatomyRole::Note,
            };
            if !roles.next().is_some_and(|a| {
                a.role == role && a.depth == depth && a.owner_line == 0
            }) {
                let end = self.bodies[i].end;
                return Err(Problem::at(
                    end..end,
                    "Capture would change this bullet's role.",
                ));
            }
            if i == 0 && line == "\t- **Notes**" {
                continue;
            }
            let prefix = format!(
                "{}- {}",
                "\t".repeat(depth),
                if row.role == Role::Req { "[ ] " } else { "" }
            );
            let Some(body) = line.strip_prefix(&prefix).filter(|_| i != 0)
            else {
                let end = self.bodies[i].end;
                return Err(Problem::at(
                    end..end,
                    "Capture would change the task layout.",
                ));
            };
            self.compare(i, body)?;
        }
        if lines.next().is_some() {
            return Err(Problem::stop("Capture would add bullets."));
        }
        Ok(())
    }
}

pub(super) fn verify(
    rows: &[Row],
    vault: &Path,
    settings: &NoteTaskSettings,
) -> Result<String, Refusal> {
    let mut candidate = Candidate::new(rows);
    let policies = EditorPolicies::load(vault, &candidate.text);
    for attempt in 0..=64 {
        match candidate.check(&policies, settings) {
            Ok(()) => return Ok(candidate.text),
            Err(problem) => {
                let mut index = 0;
                if let Some(range) = problem.range {
                    index = candidate.index(range.start);
                    if attempt < 64 && candidate.escape(&range) {
                        continue;
                    }
                }
                return Err(Refusal::unsafe_row(
                    rows[index].line,
                    problem.reason,
                ));
            }
        }
    }
    unreachable!()
}
