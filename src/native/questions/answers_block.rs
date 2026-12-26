//! The Answers bullet of a record, and the answer's details beneath it. The
//! rules are `docs/questions.md` §The record. Everything here works on text;
//! the callers read and write the vault.

use std::{fmt::Write as _, iter, ops::Range};

use crate::native::{
    capture::list_item_body,
    markdown::{
        atx_heading, fence_marker, split_line_ending,
        strictly_closed_frontmatter_end, MarkdownIndex,
    },
    note_stamp::strip_note_stamp,
    task_answer::content::{inert_detail_text, AnswerDetail},
};

/// What a record's link back to its question starts with.
pub(super) const ANSWERS: &str = "Answers [[";

/// When some text was written, and which agent signed it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Lead {
    pub(super) stamp: Option<String>,
    pub(super) signer: Option<String>,
}

impl Lead {
    /// `*2026-12-22 19:30 · 🤖 athena.k3* — `. Text without a time gets
    /// `minute`.
    pub(super) fn text(&self, minute: &str) -> String {
        let stamp = self.stamp.as_deref().unwrap_or(minute);
        match &self.signer {
            Some(signer) => format!("*{stamp} · 🤖 {signer}* — "),
            None => format!("*{stamp}* — "),
        }
    }
}

/// One direct detail of an answer, with the rows beneath it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecordDetail {
    /// `*2026-12-22 19:30* — `.
    lead: String,
    /// The detail without its lead. Later lines are indented to sit below
    /// a `- `.
    text: String,
}

impl RecordDetail {
    /// `bullet` keeps the lead it starts with, or else takes `lead`.
    pub(super) fn new(bullet: &str, lead: &str) -> Self {
        let first = bullet.lines().next().unwrap_or_default();
        let own = first.len() - strip_note_stamp(first).len();
        Self {
            lead: match own {
                0 => lead.to_owned(),
                _ => bullet[..own].to_owned(),
            },
            text: bullet[own..].to_owned(),
        }
    }

    pub(super) fn first_line(&self) -> &str {
        self.text.lines().next().unwrap_or_default().trim()
    }

    /// The text of a first-level bullet, which always shows its lead.
    pub(super) fn with_lead(&self) -> String {
        format!("{}{}", self.lead, self.text)
    }

    /// The physical lines beneath a bullet whose lead is `parent`. The
    /// detail repeats no lead that its parent already shows.
    pub(super) fn rows(&self, parent: &str, indent: &str) -> Vec<String> {
        let lead = match self.lead == parent {
            true => "",
            false => &self.lead,
        };
        let mut lines = self.text.lines();
        let first = lines.next().unwrap_or_default();
        iter::once(format!("{indent}- {lead}{first}"))
            .chain(lines.map(|line| match line.trim().is_empty() {
                true => line.to_owned(),
                false => format!("{indent}{line}"),
            }))
            .collect()
    }
}

/// The text of one bullet per direct detail, with the rows beneath it. Lines
/// after the first are indented to sit below `- `.
pub(super) fn detail_bullets(details: &[AnswerDetail]) -> Vec<String> {
    let mut bullets: Vec<String> = Vec::new();
    for detail in details {
        let depth = match bullets.is_empty() {
            true => 1,
            false => detail.depth,
        };
        // Where the text of the row above starts.
        let indent = "  ".repeat(depth - 1);
        let mut lines = detail.text.lines();
        let first = lines.next().unwrap_or_default();
        let mut row = String::new();
        if fence_marker(first).is_some() {
            // The closing line shows how far the block was indented.
            let shift = detail.text.lines().last().map_or(0, indent_len);
            let indent = match depth {
                1 => {
                    // A fence cannot follow the lead on one line.
                    row.push_str("Code:\n");
                    "  "
                }
                _ => &indent,
            };
            let _ = write!(row, "{indent}{first}");
            for line in lines {
                let line = &line[indent_len(line).min(shift)..];
                let _ = match line.is_empty() {
                    true => write!(row, "\n"),
                    false => write!(row, "\n{indent}{line}"),
                };
            }
        } else {
            // A hand-typed row can still hold a live tag or block ID.
            let body = strip_note_stamp(first);
            if depth > 1 {
                let _ = write!(row, "{indent}- ");
            }
            row.push_str(&first[..first.len() - body.len()]);
            row.push_str(&inert_detail_text(body).unwrap_or_default());
            for line in lines {
                let _ = write!(row, "\n{indent}  {}", line.trim_start());
            }
        }
        match bullets.last_mut() {
            Some(bullet) if depth > 1 => {
                let _ = write!(bullet, "\n{row}");
            }
            _ => bullets.push(row),
        }
    }
    bullets
}

/// The answer on a task, for finding its details where an older Bob wrote
/// them: beside the Answers bullet, each with its own lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TaskDetails {
    /// The answer's own lead.
    pub(super) lead: Lead,
    /// From [`detail_bullets`].
    pub(super) bullets: Vec<String>,
}

/// The bullet that links a record back to its question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AnswersBullet<'a> {
    line: usize,
    /// The text between the link's brackets.
    link: &'a str,
    /// Its lead, or nothing when it has no valid one.
    lead: &'a str,
}

/// A record's text and its Markdown structure.
pub(super) struct RecordText<'a> {
    byte_order_mark: &'a str,
    /// Physical lines with their line ends.
    lines: Vec<&'a str>,
    /// The byte each line starts at.
    starts: Vec<usize>,
    index: MarkdownIndex,
}

impl<'a> RecordText<'a> {
    pub(super) fn parse(contents: &'a str) -> Self {
        let text = contents.strip_prefix('\u{feff}').unwrap_or(contents);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut end = 0;
        let starts = lines
            .iter()
            .map(|line| {
                end += line.len();
                end - line.len()
            })
            .collect();
        Self {
            byte_order_mark: &contents[..contents.len() - text.len()],
            lines,
            starts,
            index: MarkdownIndex::parse(text),
        }
    }

    /// Every link that is live text, never one in YAML, a quote, or a
    /// fence: its line, and the text between its brackets.
    pub(super) fn links(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.lines
            .iter()
            .zip(&self.index.lines)
            .filter(|(_, info)| info.live)
            .flat_map(|(line, _)| {
                line.split("[[")
                    .skip(1)
                    .filter_map(|rest| rest.split_once("]]"))
                    .map(|(link, _)| (*line, link))
            })
    }

    /// The first-level bullet under `## Notes` that says `Answers [[…]]`
    /// with a link that `accepts` takes. Two of them are none, because
    /// nobody can say which one counts.
    pub(super) fn answers(
        &self,
        accepts: impl Fn(&str) -> bool,
    ) -> Option<AnswersBullet<'a>> {
        let mut in_notes = false;
        let mut found = None;
        for (line, raw) in self.lines.iter().enumerate() {
            let info = &self.index.lines[line];
            if !info.live || info.parent.is_some() {
                continue;
            }
            let text = split_line_ending(raw).0;
            if let Some((level, title)) = atx_heading(text) {
                if level <= 2 {
                    in_notes = level == 2 && title == "Notes";
                }
                continue;
            }
            let Some(body) = list_item_body(text).filter(|_| in_notes) else {
                continue;
            };
            let answers = strip_note_stamp(body);
            let Some((link, _)) = answers
                .strip_prefix(ANSWERS)
                .and_then(|rest| rest.split_once("]]"))
                .filter(|(link, _)| accepts(link))
            else {
                continue;
            };
            let bullet = AnswersBullet {
                line,
                link,
                lead: &body[..body.len() - answers.len()],
            };
            if found.replace(bullet).is_some() {
                return None;
            }
        }
        found
    }

    /// The text with `details` after the last row beneath `bullet`. Every
    /// line that was there keeps its bytes.
    pub(super) fn with_details(
        &self,
        bullet: &AnswersBullet<'_>,
        details: &[RecordDetail],
    ) -> String {
        let end = self.end_of(bullet.line);
        let ending = [self.lines[bullet.line], self.lines[0]]
            .map(|line| split_line_ending(line).1)
            .into_iter()
            .find(|ending| !ending.is_empty())
            .unwrap_or("\n");
        let indent = self.child_indent(bullet.line);
        let mut text = self.byte_order_mark.to_owned();
        text.extend(self.lines[..end].iter().copied());
        if !details.is_empty() && !text.ends_with('\n') {
            text.push_str(ending);
        }
        for row in details
            .iter()
            .flat_map(|detail| detail.rows(bullet.lead, &indent))
        {
            text.push_str(&row);
            text.push_str(ending);
        }
        text.extend(self.lines[end..].iter().copied());
        text
    }

    /// The link of the record's one Answers bullet, when a stamped
    /// first-level bullet follows it that may be a flat detail.
    pub(super) fn flat_answer_link(&self) -> Option<&'a str> {
        let bullet = self.answers(|_| true)?;
        self.stamped_bullet(self.end_of(bullet.line))?;
        Some(bullet.link)
    }

    /// The text with the flat details of `answer` beneath the Answers
    /// bullet, and how many moved; `None` when none do. Only the unbroken
    /// run right below the bullet moves, and only bullets that are exactly
    /// what an older Bob wrote.
    pub(super) fn nest_details(
        &self,
        answer: &TaskDetails,
    ) -> Option<(String, usize)> {
        let bullet = self.answers(|_| true)?;
        let filed_at = bullet.lead.get(1..17);
        let lead = match (&answer.lead.stamp, filed_at) {
            (None, None) => String::new(),
            (_, minute) => answer.lead.text(minute.unwrap_or_default()),
        };
        let mut left: Vec<RecordDetail> = answer
            .bullets
            .iter()
            .map(|text| RecordDetail::new(text, &lead))
            .collect();
        self.drop_nested(&bullet, &mut left);

        let mut moved: Vec<(Range<usize>, RecordDetail)> = Vec::new();
        let mut next = self.end_of(bullet.line);
        while let Some(item) = self.stamped_bullet(next) {
            let text = self.text_of(item.clone());
            let Some(found) = left
                .iter()
                .position(|detail| text == format!("- {}", detail.with_lead()))
            else {
                break;
            };
            next = item.end;
            moved.push((item, left.remove(found)));
        }
        if moved.is_empty() {
            return None;
        }

        // The answer's lead moves up only when no time and no author is
        // lost: the filing time is in `created` too, and no other row would
        // seem to have this lead.
        let moves_lead = self.index.lines[bullet.line].child_count == 0
            && filed_at.is_some_and(|minute| {
                bullet.lead == Lead::default().text(minute)
                    && self.created_minute().as_deref() == Some(minute)
            })
            && moved.iter().all(|(_, detail)| detail.lead == lead);
        let mut lines: Vec<String> =
            self.lines.iter().map(|line| (*line).to_owned()).collect();
        if moves_lead {
            let answers = &mut lines[bullet.line];
            *answers = answers.replacen(bullet.lead, &lead, 1);
        }
        let parent = match moves_lead {
            true => lead.as_str(),
            false => "",
        };
        let indent = self.child_indent(bullet.line);
        for (item, detail) in &moved {
            for (line, row) in item.clone().zip(detail.rows(parent, &indent)) {
                let ending = split_line_ending(self.lines[line]).1;
                lines[line] = format!("{row}{ending}");
            }
        }
        let text = format!("{}{}", self.byte_order_mark, lines.concat());
        Some((text, moved.len()))
    }

    /// Take the details that `bullet` already holds out of `left`, one for
    /// each row. An edited row still stands for the detail it starts like.
    fn drop_nested(
        &self,
        bullet: &AnswersBullet<'_>,
        left: &mut Vec<RecordDetail>,
    ) {
        for child in self.child_bullets(bullet.line) {
            let raw = self.lines[child];
            let indent = &raw[..indent_len(raw)];
            let text = self.text_of(child..self.end_of(child));
            let first = list_item_body(raw).unwrap_or_default().trim();
            let first = strip_note_stamp(first);
            let found = left
                .iter()
                .position(|detail| {
                    [bullet.lead, ""].iter().any(|parent| {
                        detail.rows(parent, indent).join("\n") == text
                    })
                })
                .or_else(|| {
                    left.iter().position(|detail| detail.first_line() == first)
                });
            if let Some(found) = found {
                left.remove(found);
            }
        }
    }

    /// The lines of the next first-level bullet at or below `line`, when
    /// only blank lines come before it and it has a lead.
    fn stamped_bullet(&self, line: usize) -> Option<Range<usize>> {
        let line = (line..self.lines.len())
            .find(|line| !self.lines[*line].trim().is_empty())?;
        let info = &self.index.lines[line];
        let body = split_line_ending(self.lines[line]).0.strip_prefix("- ")?;
        let end = self.end_of(line);
        (info.live
            && info.parent.is_none()
            && strip_note_stamp(body).len() < body.len()
            && !self.is_prose(end))
        .then_some(line..end)
    }

    /// Unindented text right below a bullet, which Obsidian shows as more
    /// of that bullet.
    fn is_prose(&self, line: usize) -> bool {
        self.lines.get(line).is_some_and(|raw| {
            let text = split_line_ending(raw).0;
            !text.trim().is_empty()
                && list_item_body(text).is_none()
                && atx_heading(text).is_none()
        })
    }

    /// The line after the bullet at `line` and everything beneath it.
    fn end_of(&self, line: usize) -> usize {
        let end = self.index.lines[line].block_end;
        self.starts.partition_point(|start| *start < end)
    }

    /// `lines` without their line ends.
    fn text_of(&self, lines: Range<usize>) -> String {
        let lines: Vec<&str> = self.lines[lines]
            .iter()
            .map(|line| split_line_ending(line).0)
            .collect();
        lines.join("\n")
    }

    /// The bullets directly beneath the one at `line`.
    fn child_bullets(&self, line: usize) -> impl Iterator<Item = usize> + '_ {
        (line + 1..self.end_of(line)).filter(move |child| {
            self.index.is_child_of(*child, line)
                && list_item_body(self.lines[*child]).is_some()
        })
    }

    /// How far a row beneath the bullet at `line` is indented: like the
    /// first one there, or else two spaces deeper than the bullet.
    fn child_indent(&self, line: usize) -> String {
        let indent = |line: usize| {
            let raw = self.lines[line];
            &raw[..indent_len(raw)]
        };
        match self.child_bullets(line).next() {
            Some(child) => indent(child).to_owned(),
            None => format!("{}  ", indent(line)),
        }
    }

    /// The local minute in the record's `created` field, written like the
    /// one in a lead.
    fn created_minute(&self) -> Option<String> {
        let end = strictly_closed_frontmatter_end(&self.lines)?;
        let fields: serde_yaml::Value =
            serde_yaml::from_str(&self.lines[1..end].concat()).ok()?;
        let created = fields.get("created")?.as_str()?;
        Some(created.get(..16)?.replace('T', " "))
    }
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

#[cfg(test)]
mod tests;
