//! Keep note → Markdown rendering (pure).
//!
//! One Keep note becomes one top-level Obsidian task. Keep text is data:
//! it is never markup and never capture grammar, so everything from the
//! note is normalized and escaped before it reaches the vault. See the
//! epic plan's Rendering section for the full contract.

use std::ops::Range;

use chrono::Timelike;
use regex::Regex;

use super::model::{Attachment, AttachmentKind, KeepNote};
use crate::native::task_text_escape::{escape_child_text, escape_tag_hashes};
use crate::native::{
    agent_tags::{self, AGENT_TAG},
    capture, env as bob_env, task_text_escape,
};

/// One rendered Keep note as a vault task block.
///
/// `markdown` holds the task line and its children joined with `\n` and
/// has no trailing newline; the caller (`pull`) joins blocks.
pub(super) struct RenderedBlock {
    pub(super) markdown: String,
    /// The note's own words on the task line, ahead of its 💡 link.
    title: Range<usize>,
}

impl RenderedBlock {
    /// The block as a task an agent may start: a live `#agent` after the
    /// title, and `block_id` closing the task line.
    pub(super) fn armed(mut self, block_id: &str) -> Self {
        let line_end = self.markdown.find('\n').unwrap_or(self.markdown.len());
        let tagged = |at: usize| {
            let line = &self.markdown[..line_end];
            let (before, after) = line.split_at(at);
            if at == self.title.start {
                format!("{before}{AGENT_TAG} {after} ^{block_id}")
            } else {
                format!("{before} {AGENT_TAG}{after} ^{block_id}")
            }
        };
        // Markup that a title opens and never closes can swallow a tag that
        // follows it. Nothing comes before a tag at the title's start.
        let line = Some(tagged(self.title.end))
            .filter(|line| agent_tags::request_mode(line).is_some())
            .unwrap_or_else(|| tagged(self.title.start));
        self.markdown.replace_range(..line_end, &line);
        self
    }

    /// The block with `rows` directly under its task line, ahead of every
    /// child that came from the note.
    pub(super) fn with_lead_rows(self, rows: &[String]) -> String {
        let mut lines: Vec<&str> = self.markdown.split('\n').collect();
        lines.splice(1..1, rows.iter().map(String::as_str));
        lines.join("\n")
    }
}

/// How one attachment appears in the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AttachmentView {
    /// Copied into the vault: the embed that links the copy.
    Copied(String),
    /// A picture bob can't copy, now or later, and why.
    Refused { kind: String, message: String },
    /// Left in Keep: audio, other files, and anything not fetched.
    Stays,
}

/// Render `note` as a vault task block.
///
/// `indent` is the target note's indent unit (one tab or two spaces) and
/// prefixes every child; grandchildren use it twice. When `revision` is
/// set the task description carries a `· revised` annotation. `views` pairs
/// with the note's attachments; one past its end stays in Keep.
pub(super) fn render_note(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    views: &[AttachmentView],
) -> RenderedBlock {
    render_note_in_day_zone(note, indent, revision, views, None)
}

/// Render `note` with one extra visible child (already escaped): the
/// permanent clip-failure fallback.
pub(super) fn render_note_with_fallback(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    fallback: &str,
) -> RenderedBlock {
    render_note_in_day_zone(note, indent, revision, &[], Some(fallback))
}

/// Render a repeat Keep share of an already-filed YouTube video with a
/// positive `?t=` / `&start=` offset as an ordinary task linking
/// `[[ref/videos/<stem>]]` and the timestamped URL (preserving Keep's
/// `💡` backlink), leaving the filed reference note untouched.
pub(super) fn render_repeat_video_note(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    ref_note_rel: &str,
    timestamped_url: &str,
    seconds: u32,
) -> RenderedBlock {
    match bob_env::configured_timezone() {
        Some(tz) => render_repeat_video_note_in(
            note,
            indent,
            revision,
            ref_note_rel,
            timestamped_url,
            seconds,
            &tz,
        ),
        None => render_repeat_video_note_in(
            note,
            indent,
            revision,
            ref_note_rel,
            timestamped_url,
            seconds,
            &chrono::Local,
        ),
    }
}

fn render_repeat_video_note_in<Tz: chrono::TimeZone>(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    ref_note_rel: &str,
    timestamped_url: &str,
    seconds: u32,
    tz: &Tz,
) -> RenderedBlock
where
    Tz::Offset: std::fmt::Display,
{
    let wikilink_target =
        ref_note_rel.strip_suffix(".md").unwrap_or(ref_note_rel);
    let wikilink = format!("[[{wikilink_target}]]");
    let stamp =
        crate::native::highlights_ref::youtube::format_timestamp(seconds);
    let moment_link = format!("[{stamp}]({timestamped_url})");
    let note_title = normalize_body(&note.content.title);
    let title = if !note_title.is_empty()
        && !crate::native::highlights_ref::target::looks_like_url(&note_title)
    {
        format!(
            "{} · {wikilink} · {moment_link}",
            escape_task_text(&note_title)
        )
    } else {
        format!("Watch {wikilink} ({moment_link})")
    };
    let (task_line, title) = task_line(note, title, revision, tz);

    let mut lines = vec![task_line, format!("{indent}- {timestamped_url}")];
    if let Some(labels) = label_child(note) {
        lines.push(format!("{indent}- {labels}"));
    }

    RenderedBlock {
        markdown: lines.join("\n"),
        title,
    }
}

/// The task line for `note`, and where its title sits in it. `title` is
/// already escaped.
fn task_line<Tz: chrono::TimeZone>(
    note: &KeepNote,
    mut title: String,
    revision: bool,
    tz: &Tz,
) -> (String, Range<usize>)
where
    Tz::Offset: std::fmt::Display,
{
    if revision {
        title.push_str(" · revised");
    }
    let link =
        note.url
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .map_or_else(String::new, |url| {
                format!(
                    " [💡]({} \"Open in Google Keep\")",
                    encode_source_url(url),
                )
            });
    let text = format!("{title}{link}");
    let (created, birth) = created_in(note, tz);
    let line = capture::format_task_line(&text, &created, birth, None, None);
    let start = line.find(&text).unwrap_or(0);
    (line, start..start + title.len())
}

/// Date Keep notes in Bob's day: the config `timezone`, else the host zone.
fn render_note_in_day_zone(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    views: &[AttachmentView],
    extra_last_child: Option<&str>,
) -> RenderedBlock {
    match bob_env::configured_timezone() {
        Some(tz) => {
            render_note_in(note, indent, revision, views, extra_last_child, &tz)
        }
        None => render_note_in(
            note,
            indent,
            revision,
            views,
            extra_last_child,
            &chrono::Local,
        ),
    }
}

fn render_note_in<Tz: chrono::TimeZone>(
    note: &KeepNote,
    indent: &str,
    revision: bool,
    views: &[AttachmentView],
    extra_last_child: Option<&str>,
    tz: &Tz,
) -> RenderedBlock
where
    Tz::Offset: std::fmt::Display,
{
    let (title_raw, consumed_first_line) = raw_title(note);
    let (task_line, title) =
        task_line(note, escape_task_text(&title_raw), revision, tz);

    let child_prefix = indent.to_string();
    let grandchild_prefix = format!("{indent}{indent}");
    let mut lines = vec![task_line];

    for child in text_children(note, consumed_first_line) {
        lines.push(format!("{child_prefix}- {child}"));
    }
    for (marker, body) in list_children(note) {
        let level = if marker {
            &grandchild_prefix
        } else {
            &child_prefix
        };
        lines.push(format!("{level}- {body}"));
    }
    for (nested, body) in attachment_children(note, views) {
        let level = if nested {
            &grandchild_prefix
        } else {
            &child_prefix
        };
        lines.push(format!("{level}- {body}"));
    }
    if let Some(labels) = label_child(note) {
        lines.push(format!("{child_prefix}- {labels}"));
    }
    if let Some(extra) = extra_last_child {
        lines.push(format!("{child_prefix}- {extra}"));
    }

    RenderedBlock {
        markdown: lines.join("\n"),
        title,
    }
}

/// The same title derivation as [`render_note`], unescaped, for tables.
pub(super) fn display_title(note: &KeepNote) -> String {
    raw_title(note).0
}

/// Escape free text for the task line (shared): it sits mid-line, so
/// only the token, comment, field, and block-id hazards apply.
pub(super) fn escape_task_text(text: &str) -> String {
    task_text_escape::escape_task_text(text)
}

/// Drop `\r`, turn tabs into a space, remove zero-width characters,
/// collapse inner whitespace runs, and trim.
fn normalize_body(text: &str) -> String {
    let staged = text.replace('\r', "");
    let staged = staged.replace('\t', " ");
    let staged: String = staged
        .chars()
        .filter(|character| {
            !matches!(character, '\u{200B}'..='\u{200D}' | '\u{FEFF}')
        })
        .collect();
    staged.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Split free text into normalized non-blank lines.
fn split_text_lines(text: &str) -> Vec<String> {
    text.replace('\r', "")
        .split('\n')
        .map(|line| {
            line.replace('\t', " ")
                .chars()
                .filter(|character| {
                    !matches!(character, '\u{200B}'..='\u{200D}' | '\u{FEFF}')
                })
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// Strip one leading `- `, `* `, or `• ` bullet marker, if present.
pub(super) fn strip_bullet_marker(line: &str) -> &str {
    let Some(first) = line.chars().next() else {
        return line;
    };
    if first == '-' || first == '*' || first == '•' {
        let rest = &line[first.len_utf8()..];
        if rest.starts_with([' ', '\t']) {
            return rest.trim_start_matches([' ', '\t']);
        }
    }
    line
}

/// Items with non-blank normalized text; empty items carry no content.
fn nonempty_item_text(text: &str) -> Option<String> {
    let normalized = normalize_body(text);
    (!normalized.is_empty()).then_some(normalized)
}

/// Derive the task title: the note title, else the first non-blank text
/// line (which the caller then drops from the children), else the first
/// list item, else a fallback. Returns the title and whether the first
/// text line was consumed.
fn raw_title(note: &KeepNote) -> (String, bool) {
    let title = normalize_body(&note.content.title);
    if !title.is_empty() {
        return (title, false);
    }
    let lines = split_text_lines(&note.content.text);
    if let Some(first) = lines.first() {
        return (strip_bullet_marker(first).to_string(), true);
    }
    for item in &note.content.items {
        if let Some(text) = nonempty_item_text(&item.text) {
            return (text, false);
        }
    }
    if !note.attachments.is_empty() {
        return ("Google Keep image note".to_string(), false);
    }
    let count = note.content.items.len();
    (
        format!(
            "Untitled Google Keep list ({count} {})",
            if count == 1 { "item" } else { "items" },
        ),
        false,
    )
}

/// Remaining text lines as escaped child bodies, in note order.
fn text_children(note: &KeepNote, consumed_first_line: bool) -> Vec<String> {
    let lines = split_text_lines(&note.content.text);
    lines
        .iter()
        .skip(usize::from(consumed_first_line))
        .map(|line| escape_child_text(strip_bullet_marker(line)))
        .collect()
}

/// Table counts for `list`: text lines beyond the title plus open and
/// checked list items, using the same normalization as the renderer.
pub(super) struct NoteCounts {
    pub(super) extra_lines: usize,
    pub(super) open_items: usize,
    pub(super) checked_items: usize,
}

/// Count a note's table hints: extra text lines, open/checked items.
pub(super) fn note_counts(note: &KeepNote) -> NoteCounts {
    let (_, consumed_first_line) = raw_title(note);
    let extra_lines = text_children(note, consumed_first_line).len();
    let mut open_items = 0;
    let mut checked_items = 0;
    for item in &note.content.items {
        if nonempty_item_text(&item.text).is_none() {
            continue;
        }
        if item.checked {
            checked_items += 1;
        } else {
            open_items += 1;
        }
    }
    NoteCounts {
        extra_lines,
        open_items,
        checked_items,
    }
}

/// List items as `(indented, "\\[ ] body")` in Keep display order.
/// Empty items are skipped; `indented` items render one level deeper.
fn list_children(note: &KeepNote) -> Vec<(bool, String)> {
    note.content
        .items
        .iter()
        .filter_map(|item| {
            let normalized = normalize_body(&item.text);
            if normalized.is_empty() {
                return None;
            }
            let checkbox = if item.checked { "[x]" } else { "[ ]" };
            let body = escape_child_text(&format!("{checkbox} {normalized}"));
            Some((item.indented, body))
        })
        .collect()
}

/// The `🏷 label, …` child body. Two labels can open and close one code span
/// between them, so request tags are escaped again once they share a line. A
/// label that starts with `#` is only its name, never a tag of the task.
fn label_child(note: &KeepNote) -> Option<String> {
    let labels = note
        .labels
        .iter()
        .map(|label| escape_task_text(&normalize_body(label)))
        .collect::<Vec<_>>()
        .join(", ");
    let labels = agent_tags::escape_request_tags(&labels);
    (!note.labels.is_empty())
        .then(|| format!("🏷 {}", escape_tag_hashes(&labels)))
}

/// Attachment rows as `(nested, body)`: pictures in Keep's order, then one
/// 📎 line for everything that stayed behind. The text Keep read out of a
/// picture nests under it only while the picture itself is still in Keep.
fn attachment_children(
    note: &KeepNote,
    views: &[AttachmentView],
) -> Vec<(bool, String)> {
    let mut rows = Vec::new();
    let mut staying: Vec<&Attachment> = Vec::new();
    for (index, attachment) in note.attachments.iter().enumerate() {
        match views.get(index).unwrap_or(&AttachmentView::Stays) {
            AttachmentView::Copied(embed) => rows.push((false, embed.clone())),
            AttachmentView::Refused { kind, message } => {
                let reason = escape_task_text(&normalize_body(&format!(
                    "({kind}): {message}"
                )));
                rows.push((
                    false,
                    format!("⚠️ {} {reason}", stays_in_keep(&[attachment])),
                ));
                rows.extend(ocr_children(attachment));
            }
            AttachmentView::Stays => staying.push(attachment),
        }
    }
    if !staying.is_empty() {
        rows.push((false, format!("📎 {}", stays_in_keep(&staying))));
        rows.extend(staying.into_iter().flat_map(ocr_children));
    }
    rows
}

/// `N image(s)/drawing(s)/audio clip(s)/file(s) stay(s) in Google Keep`.
fn stays_in_keep(attachments: &[&Attachment]) -> String {
    let parts = [
        (AttachmentKind::Image, "image", "images"),
        (AttachmentKind::Drawing, "drawing", "drawings"),
        (AttachmentKind::Audio, "audio clip", "audio clips"),
        (AttachmentKind::Other, "file", "files"),
    ]
    .into_iter()
    .filter_map(|(kind, singular, plural)| {
        let count = attachments
            .iter()
            .filter(|attachment| attachment.kind == kind)
            .count();
        (count > 0).then(|| {
            format!("{count} {}", if count == 1 { singular } else { plural })
        })
    })
    .collect::<Vec<_>>();
    let verb = if attachments.len() == 1 {
        "stays"
    } else {
        "stay"
    };
    format!("{} {verb} in Google Keep", parts.join(", "))
}

/// One attachment's non-empty OCR lines as escaped nested rows.
fn ocr_children(attachment: &Attachment) -> Vec<(bool, String)> {
    attachment
        .extracted_text
        .as_deref()
        .map(split_text_lines)
        .unwrap_or_default()
        .iter()
        .map(|line| (true, escape_child_text(line)))
        .collect()
}

/// Percent-encode Markdown delimiters and whitespace in a source URL,
/// so a crafted id inside the URL cannot plant a
/// parseable `%%gkeep:v1:…%%` marker before the real one.
///
/// Shared by the renderer and the source-identity lookup: emitted URLs
/// and parsed task links round-trip through this exact encoding,
/// including percent-encoded destinations.
pub(super) fn encode_source_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        if c == '%'
            || c == '('
            || c == ')'
            || c == '<'
            || c == '>'
            || c == '['
            || c == ']'
            || c == '"'
            || c == '\\'
            || c.is_whitespace()
        {
            for byte in c.encode_utf8(&mut [0; 4]).as_bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Extract the generated Keep source URL from a task description, when
/// it matches the exact emitted `[💡](<url> "Open in Google Keep")`
/// shape. Returns the raw (still percent-encoded) destination. Ordinary
/// user-authored links never match: only this tooltip shape counts, so
/// link recognition never creates import history.
pub(super) fn parse_source_url(description: &str) -> Option<String> {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"\[💡\]\(([^()\s"<>]+) "Open in Google Keep"\)"#)
            .expect("valid keep source-link regex")
    });
    RE.captures(description)
        .and_then(|captures| captures.get(1))
        .map(|group| group.as_str().to_string())
}

/// Whether normalized text is blank: empty after the renderer's
/// normalization (zero-width removal, trim). Used by the planner so a
/// note whose text is only zero-width characters counts as empty.
pub(super) fn is_normalized_blank(text: &str) -> bool {
    normalize_body(text).is_empty()
}

/// Keep's `created` instant in Bob's zone: the `YYYY-MM-DD` date for
/// `[created::]` and the local minute (seconds dropped) for its
/// `created_at` companion. Keep is the authoritative witness of its own
/// notes' births (docs/task-instants.md §Witness rule), so the minute is
/// Keep's, never the import run's. An instant that does not parse falls
/// back to today's date with no minute: that date is no witness.
fn created_in<Tz: chrono::TimeZone>(
    note: &KeepNote,
    tz: &Tz,
) -> (String, Option<chrono::NaiveDateTime>)
where
    Tz::Offset: std::fmt::Display,
{
    if let Ok(utc) = note.created.parse::<chrono::DateTime<chrono::Utc>>() {
        let local = utc.with_timezone(tz).naive_local();
        let minute = local
            .date()
            .and_hms_opt(local.hour(), local.minute(), 0)
            .expect("a wall-clock minute is a valid time");
        (local.format("%Y-%m-%d").to_string(), Some(minute))
    } else {
        let today = chrono::Utc::now()
            .with_timezone(tz)
            .format("%Y-%m-%d")
            .to_string();
        (today, None)
    }
}

#[cfg(test)]
mod tests {
    use super::super::ledger::parse_markers;
    use super::super::model::{
        Attachment, AttachmentKind, KeepContent, KeepItem, KeepNote,
        KeepNoteKind,
    };
    use super::*;

    fn test_note() -> KeepNote {
        KeepNote {
            id: "note-abc-1".to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: String::new(),
                text: String::new(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments: Vec::new(),
            links: Vec::new(),
            created: "2026-09-27T21:14:03Z".to_string(),
            edited: "2026-09-27T21:14:03Z".to_string(),
            updated: None,
            url: Some(
                "https://keep.google.com/u/0/#NOTE/note-abc-1".to_string(),
            ),
            marked: None,
        }
    }

    fn item(text: &str, checked: bool, indented: bool) -> KeepItem {
        KeepItem {
            text: text.to_string(),
            checked,
            indented,
        }
    }

    fn image(ocr: Option<&str>) -> Attachment {
        Attachment {
            kind: AttachmentKind::Image,
            extracted_text: ocr.map(str::to_string),
            ..Attachment::default()
        }
    }

    #[test]
    fn titled_note_renders_task_line_and_children() {
        let mut note = test_note();
        note.content.title = "Call dentist about crown".to_string();
        note.content.text = "They close at 5 on Fridays".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Call dentist about crown "));
        assert_eq!(
            block.markdown,
            "- [ ] #task Call dentist about crown [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- They close at 5 on Fridays",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn fallback_child_is_last_without_markers() {
        let mut note = test_note();
        note.content.text = "https://example.com/post".to_string();
        let fallback = "⚠️ Clip failed (blocked): wall · retry: bob ref create https://example.com/post";

        let block = render_note_with_fallback(&note, "\t", false, fallback);
        let lines: Vec<&str> = block.markdown.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("- [ ] #task https://example.com/post "));
        assert_eq!(lines[1], format!("\t- {fallback}"));
        assert!(!block.markdown.contains("%%gkeep:"));
        // Without a fallback the block is a single task line.
        let plain = render_note(&note, "\t", false, &[]);
        assert_eq!(plain.markdown.lines().count(), 1);
        assert!(!plain.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn untitled_multiline_note_takes_first_line_as_title() {
        let mut note = test_note();
        note.url = None;
        note.content.text =
            "Buy oat milk\n- end caps are on sale\n* limit two".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block.markdown.starts_with("- [ ] #task Buy oat milk "));
        assert_eq!(
            block.markdown,
            "- [ ] #task Buy oat milk [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- end caps are on sale\n\
             \t- limit two",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn unicode_text_passes_through() {
        let mut note = test_note();
        note.content.title = "Hardware store #8 × 1¼″ 🧰".to_string();
        note.content.text = "木材とネジ — café naïve".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Hardware store #8 × 1¼″ 🧰 "));
        assert_eq!(
            block.markdown,
            "- [ ] #task Hardware store #8 × 1¼″ 🧰 [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- 木材とネジ — café naïve",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn markdown_looking_text_is_neutralized_in_children() {
        let mut note = test_note();
        note.content.title = "Notes".to_string();
        note.content.text =
            "# heading\n> quote\n1. ordered\n| table |\n+ plus\n- dash\n* star"
                .to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Notes [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- \\# heading\n\
             \t- \\> quote\n\
             \t- \\1. ordered\n\
             \t- \\| table |\n\
             \t- \\+ plus\n\
             \t- dash\n\
             \t- star",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn capture_grammar_lookalikes_stay_literal() {
        let mut note = test_note();
        note.content.title = "Track =x and +5 and 50% and @x".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Track =x and +5 and 50% and @x "));
        assert!(block.markdown.contains("Track =x and +5 and 50% and @x"));
    }

    #[test]
    fn task_and_block_id_and_comment_and_field_hazards_escape() {
        let mut note = test_note();
        note.content.title = "Fix #task before Friday ^abc123".to_string();
        note.content.text =
            "See [due:: tomorrow] and (x:: y) plus 100%% sure".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Fix \\#task before Friday \\^abc123 "));
        assert_eq!(
            block.markdown,
            "- [ ] #task Fix \\#task before Friday \\^abc123 [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- See [due\\:\\: tomorrow] and (x\\:\\: y) plus 100%&#37; sure",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn list_with_checked_nested_and_empty_items() {
        let mut note = test_note();
        note.kind = KeepNoteKind::List;
        note.content.title = "Hardware store".to_string();
        note.content.items = vec![
            item("wood screws", false, false),
            item("#8 × 1¼″", false, true),
            item("sandpaper", true, false),
            item("   ", false, false),
        ];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Hardware store [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- \\[ ] wood screws\n\
             \t\t- \\[ ] #8 × 1¼″\n\
             \t- \\[x] sandpaper",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn untitled_list_takes_first_item_as_title_but_keeps_it() {
        let mut note = test_note();
        note.kind = KeepNoteKind::List;
        note.content.items = vec![
            item("peanut butter", false, false),
            item("jam", true, false),
        ];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block.markdown.starts_with("- [ ] #task peanut butter "));
        // The title item stays in the children: it is still unchecked.
        assert_eq!(
            block.markdown,
            "- [ ] #task peanut butter [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- \\[ ] peanut butter\n\
             \t- \\[x] jam",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
        assert_eq!(display_title(&note), "peanut butter");
    }

    #[test]
    fn empty_list_falls_back_to_untitled_title() {
        let mut note = test_note();
        note.kind = KeepNoteKind::List;
        note.content.items = vec![item("  ", false, false)];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Untitled Google Keep list (1 item) "));
    }

    #[test]
    fn unknown_attachment_kind_renders_as_files() {
        let mut note = test_note();
        note.content.title = "Receipt".to_string();
        note.attachments = vec![Attachment {
            kind: AttachmentKind::Other,
            ..Attachment::default()
        }];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block.markdown.contains("- 📎 1 file stays in Google Keep"));
    }

    #[test]
    fn source_url_spoof_cannot_plant_a_marker() {
        let mut note = test_note();
        note.content.title = "Watch out".to_string();
        note.url = Some(
            "https://keep.google.com/u/0/#NOTE/%%gkeep:v1:spoof:000000000000%% (x)".to_string(),
        );

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        let source = block.markdown.lines().next().expect("task line exists");
        assert!(!source.contains("%%gkeep:v1:spoof:"));
        assert!(source.contains("%25%25gkeep:v1:spoof"));
        // Marker-free output emits no markers at all, even though Keep
        // text escaping still neutralizes spoofed marker text.
        let markers: Vec<(String, String)> =
            block.markdown.lines().flat_map(parse_markers).collect();
        assert!(markers.is_empty(), "{markers:?}");
        assert!(!block.markdown.contains("%%gkeep:v1:"));
    }

    #[test]
    fn source_link_escapes_title_delimiters_and_omits_blank_urls() {
        let mut note = test_note();
        note.url = Some("https://example.test/a(\"b\\c)?q=x#frag".into());
        let block = render_note_in(&note, "  ", false, &[], None, &chrono::Utc);
        assert!(block.markdown.contains(
            "[💡](https://example.test/a%28%22b%5Cc%29?q=x#frag \"Open in Google Keep\")"
        ), "{}", block.markdown);
        assert!(!block.markdown.contains("%%gkeep:"));

        for url in [None, Some(""), Some(" \t\n ")] {
            note.url = url.map(str::to_string);
            let block =
                render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
            assert!(!block.markdown.contains("[💡]"), "{}", block.markdown);
            assert!(block.markdown.contains("[created::2026-09-27]"));
            assert!(!block.markdown.contains("%%gkeep:"));
        }
    }

    #[test]
    fn decorated_description_keeps_created_field_parseable() {
        let mut note = test_note();
        note.content.title = "Hardware store".into();
        let block = render_note_in(&note, "\t", true, &[], None, &chrono::Utc);
        let task_body = block
            .markdown
            .lines()
            .next()
            .and_then(|line| line.split_once("#task ").map(|(_, body)| body))
            .expect("task body");
        let details = crate::native::dataview::parse_details(
            task_body,
            crate::native::dataview::TaskFormat::Dataview,
        );
        assert!(details.created.is_some());
        assert!(details.description.contains("[💡](https://keep.google.com"));
        assert!(details.description.contains("· revised"));
    }

    #[test]
    fn leading_markers_cover_headings_breaks_and_fences() {
        assert_eq!(escape_child_text("## heading"), "\\## heading");
        assert_eq!(escape_child_text("###### deep"), "\\###### deep");
        assert_eq!(escape_child_text("---"), "\\---");
        assert_eq!(escape_child_text("***"), "\\***");
        assert_eq!(escape_child_text("___"), "\\___");
        assert_eq!(escape_child_text("- - -"), "\\- - -");
        assert_eq!(escape_child_text("```rust"), "\\```rust");
        assert_eq!(escape_child_text("~~~"), "\\~~~");
        assert_eq!(escape_child_text("^abc"), "\\^abc");
        assert_eq!(escape_child_text("\u{a0}^abc"), "\u{a0}\\^abc");
        assert_eq!(escape_child_text("[ ] item"), "\\[ ] item");
        assert_eq!(escape_child_text("[x] done"), "\\[x] done");
        assert_eq!(
            task_text_escape::escape_task_text("a ::: b"),
            "a \\:\\:\\: b"
        );
        assert_eq!(
            task_text_escape::escape_task_text("a :::: b"),
            "a \\:\\:\\:\\: b"
        );
    }

    #[test]
    fn bare_list_markers_escape() {
        assert_eq!(escape_child_text("-"), "\\-");
        assert_eq!(escape_child_text("*"), "\\*");
        assert_eq!(escape_child_text("+"), "\\+");
    }

    #[test]
    fn labels_join_the_source_line() {
        let mut note = test_note();
        note.content.title = "Pick up parcel".to_string();
        note.labels = vec!["errands".to_string(), "weekend".to_string()];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Pick up parcel [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- 🏷 errands, weekend",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn a_label_that_looks_like_a_tag_is_only_text() {
        let mut note = test_note();
        note.labels = ["#grill", "to do", "#plan", "#", "#agent", "a#b"]
            .map(str::to_string)
            .to_vec();
        assert_eq!(
            label_child(&note).as_deref(),
            Some("🏷 \\#grill, to do, \\#plan, \\#, \\#agent, a#b")
        );
    }

    #[test]
    fn image_with_ocr_renders_attachment_line_and_grandchildren() {
        let mut note = test_note();
        note.content.title = "Hardware store".to_string();
        note.content.items = vec![item("wood screws", false, false)];
        note.attachments = vec![image(Some("RECEIPT\nTOTAL 12.99"))];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Hardware store [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- \\[ ] wood screws\n\
             \t- 📎 1 image stays in Google Keep\n\
             \t\t- RECEIPT\n\
             \t\t- TOTAL 12.99",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn mixed_attachments_pluralize() {
        let mut note = test_note();
        note.attachments = vec![
            image(None),
            Attachment {
                kind: AttachmentKind::Drawing,
                ..Attachment::default()
            },
            Attachment {
                kind: AttachmentKind::Audio,
                ..Attachment::default()
            },
        ];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block
            .markdown
            .starts_with("- [ ] #task Google Keep image note "));
        assert!(block.markdown.contains(
            "- 📎 1 image, 1 drawing, 1 audio clip stay in Google Keep"
        ));
    }

    /// The child rows of `note` rendered with `views`.
    fn children(note: &KeepNote, views: &[AttachmentView]) -> String {
        let block =
            render_note_in(note, "\t", false, views, None, &chrono::Utc);
        let (_, rest) = block.markdown.split_once('\n').unwrap_or_default();
        rest.to_string()
    }

    fn copied(name: &str) -> AttachmentView {
        AttachmentView::Copied(format!("![[img/{name}|400]]"))
    }

    fn drawing(ocr: Option<&str>) -> Attachment {
        Attachment {
            kind: AttachmentKind::Drawing,
            ..image(ocr)
        }
    }

    #[test]
    fn copied_pictures_are_one_bullet_each_without_ocr() {
        let mut note = test_note();
        note.content.title = "Receipt".to_string();
        note.content.text = "Keep this".to_string();
        note.attachments =
            vec![image(Some("TOTAL 12.99")), drawing(Some("scribble"))];
        note.labels = vec!["errands".to_string()];
        assert_eq!(
            children(&note, &[copied("a.jpg"), copied("b.png")]),
            "\t- Keep this\n\
             \t- ![[img/a.jpg|400]]\n\
             \t- ![[img/b.png|400]]\n\
             \t- 🏷 errands",
        );
    }

    #[test]
    fn picture_only_note_keeps_its_fallback_title() {
        let mut note = test_note();
        note.attachments = vec![image(None)];
        let block = render_note_in(
            &note,
            "  ",
            false,
            &[copied("a.jpg")],
            None,
            &chrono::Utc,
        );
        assert!(block
            .markdown
            .starts_with("- [ ] #task Google Keep image note "));
        assert!(block.markdown.ends_with("\n  - ![[img/a.jpg|400]]"));
    }

    #[test]
    fn paperclip_line_counts_only_what_stayed() {
        let mut note = test_note();
        note.attachments = vec![
            image(Some("COPIED TEXT")),
            Attachment {
                kind: AttachmentKind::Audio,
                ..Attachment::default()
            },
            image(Some("STAYED TEXT")),
        ];
        assert_eq!(
            children(
                &note,
                &[
                    copied("a.jpg"),
                    AttachmentView::Stays,
                    AttachmentView::Stays
                ]
            ),
            "\t- ![[img/a.jpg|400]]\n\
             \t- 📎 1 image, 1 audio clip stay in Google Keep\n\
             \t\t- STAYED TEXT",
        );
    }

    #[test]
    fn refused_picture_warns_in_place_and_keeps_its_ocr() {
        let mut note = test_note();
        note.attachments =
            vec![image(Some("# TOTAL")), image(Some("COPIED TEXT"))];
        let refused = AttachmentView::Refused {
            kind: "not_synced".to_string(),
            message: "ignored by  %%rule%%\n#task ^id".to_string(),
        };
        // Adapter and Git text is data too: it can't plant markup.
        assert_eq!(
            children(&note, &[refused.clone(), copied("b.jpg")]),
            "\t- ⚠️ 1 image stays in Google Keep (not_synced): \
             ignored by %&#37;rule%&#37; \\#task \\^id\n\
             \t\t- \\# TOTAL\n\
             \t- ![[img/b.jpg|400]]",
        );
        note.attachments = vec![drawing(None)];
        assert!(children(&note, &[refused]).starts_with(
            "\t- ⚠️ 1 drawing stays in Google Keep (not_synced): "
        ));
    }

    #[test]
    fn revision_annotates_task_description() {
        let mut note = test_note();
        note.content.title = "Call dentist".to_string();

        let block = render_note_in(&note, "\t", true, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Call dentist · revised [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn birth_minute_is_keeps_instant_in_bobs_zone() {
        // 02:30:45 UTC on the 28th is 22:30 on the 27th in New York: the
        // date and the minute both follow Bob's zone, seconds dropped.
        let mut note = test_note();
        note.content.title = "Call dentist".to_string();
        note.url = None;
        note.created = "2026-09-28T02:30:45.123Z".to_string();

        let block = render_note_in(
            &note,
            "\t",
            false,
            &[],
            None,
            &chrono_tz::America::New_York,
        );
        assert_eq!(
            block.markdown,
            "- [ ] #task Call dentist [created_at:: 2026-09-27T22:30] [created::2026-09-27]",
        );
        let utc = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert_eq!(
            utc.markdown,
            "- [ ] #task Call dentist [created_at:: 2026-09-28T02:30] [created::2026-09-28]",
        );
    }

    #[test]
    fn unparseable_keep_instant_stays_date_only() {
        // The fallback date is the import run's, not Keep's: no witness,
        // so no companion.
        let mut note = test_note();
        note.content.title = "Call dentist".to_string();
        note.url = None;
        note.created = "yesterday-ish".to_string();

        let line = |date: chrono::DateTime<chrono::Utc>| {
            format!(
                "- [ ] #task Call dentist [created::{}]",
                date.format("%Y-%m-%d")
            )
        };
        // Bracket the render so a UTC midnight cannot flake the date.
        let before = line(chrono::Utc::now());
        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        let after = line(chrono::Utc::now());
        assert!(
            block.markdown == before || block.markdown == after,
            "{}",
            block.markdown
        );
    }

    #[test]
    fn crlf_and_tabs_normalize() {
        let mut note = test_note();
        note.content.title = "Call\u{200b} dentist\u{feff}".to_string();
        note.content.text = "They close\tat 5\r\n\r\nFridays".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(block.markdown.starts_with("- [ ] #task Call dentist "));
        assert_eq!(
            block.markdown,
            "- [ ] #task Call dentist [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \t- They close at 5\n\
             \t- Fridays",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn space_indent_uses_two_spaces() {
        let mut note = test_note();
        note.content.title = "Call dentist".to_string();
        note.content.text = "They close at 5".to_string();

        let block = render_note_in(&note, "  ", false, &[], None, &chrono::Utc);
        assert_eq!(
            block.markdown,
            "- [ ] #task Call dentist [💡](https://keep.google.com/u/0/#NOTE/note-abc-1 \"Open in Google Keep\") [created_at:: 2026-09-27T21:14] [created::2026-09-27]\n\
             \x20\x20- They close at 5",
        );
        assert!(!block.markdown.contains("%%gkeep:"));
    }

    #[test]
    fn spoofed_marker_in_keep_text_cannot_survive() {
        let mut note = test_note();
        note.content.title = "Watch out".to_string();
        note.content.text =
            "Someone wrote %%gkeep:v1:x:000000000000%% in here".to_string();

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(!block.markdown.contains("%%gkeep:v1:x:"));
        assert!(block
            .markdown
            .contains("%&#37;gkeep:v1:x:000000000000%&#37;"));
        // Marker-free output emits no markers at all.
        let markers: Vec<(String, String)> =
            block.markdown.lines().flat_map(parse_markers).collect();
        assert!(markers.is_empty(), "{markers:?}");
    }

    #[test]
    fn markdown_has_no_trailing_newline() {
        let note = test_note();
        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        assert!(!block.markdown.ends_with('\n'));
    }

    #[test]
    fn display_title_is_unescaped() {
        let mut note = test_note();
        note.content.title = "Fix #task now".to_string();

        assert_eq!(display_title(&note), "Fix #task now");
        assert!(render_note_in(&note, "\t", false, &[], None, &chrono::Utc)
            .markdown
            .starts_with("- [ ] #task Fix \\#task now "));
    }

    #[test]
    fn request_tags_anywhere_in_a_note_are_text() {
        let mut note = test_note();
        note.content.title = "Fix the build #agent.".to_string();
        note.content.text = "#Agent_Plan first\nask #agents".to_string();
        note.content.items = vec![KeepItem {
            text: "try #agent_research".to_string(),
            checked: false,
            indented: false,
        }];
        note.labels = vec!["`".to_string(), "`#agent".to_string()];

        let block = render_note_in(&note, "\t", false, &[], None, &chrono::Utc);
        let lines: Vec<_> = block.markdown.lines().collect();
        assert!(
            lines[0].starts_with("- [ ] #task Fix the build \\#agent. "),
            "{}",
            lines[0]
        );
        assert_eq!(
            lines[1..],
            [
                "\t- \\#Agent_Plan first",
                "\t- ask #agents",
                "\t- \\[ ] try \\#agent_research",
                "\t- 🏷 `, `\\#agent",
            ]
        );
        for line in lines {
            assert!(agent_tags::line_tags(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn escape_task_text_leaves_intended_markup_alone() {
        assert_eq!(
            escape_task_text("see [[link]] and https://x.test and #tag"),
            "see [[link]] and https://x.test and #tag",
        );
        assert_eq!(escape_task_text("#tasks"), "#tasks");
        assert_eq!(escape_task_text("(#task)"), "(#task)");
        assert_eq!(escape_task_text("a^b"), "a^b");
        assert_eq!(escape_task_text("trailing ^"), "trailing ^");
    }

    #[test]
    fn an_armed_task_is_live_whatever_its_title_opens() {
        let live = |title: &str, url: Option<&str>| {
            let mut note = test_note();
            note.content.title = title.to_string();
            note.content.text = "A child".to_string();
            note.url = url.map(str::to_string);
            let block =
                render_note_in(&note, "\t", false, &[], None, &chrono::Utc)
                    .armed("go");
            let (line, children) =
                block.markdown.split_once('\n').expect("children");
            assert_eq!(agent_tags::request_mode(line), Some("agent"), "{line}");
            assert!(line.starts_with("- [ ] #task "), "{line}");
            assert!(line.ends_with(" ^go"), "{line}");
            assert_eq!(line.matches(AGENT_TAG).count(), 1, "{line}");
            assert_eq!(children, "\t- A child");
            line.to_string()
        };
        let url = Some("https://keep.google.com/u/0/#NOTE/note-abc-1");
        assert!(live("Call the dentist", url)
            .starts_with("- [ ] #task Call the dentist #agent [💡]("));
        assert!(live("Call the dentist", None)
            .starts_with("- [ ] #task Call the dentist #agent [created_at"));
        for title in [
            "Read [the notes",
            "Read [[the notes",
            "Read `the notes",
            "Read ``the notes",
            "Read <!-- the notes",
            "Read %% the notes",
            "Read $the notes",
            "Read the notes \\",
            "Read the notes]",
            "Lies die Notizen über 💡",
        ] {
            live(title, url);
            live(title, None);
        }
    }

    #[test]
    fn escape_child_text_covers_both_tables() {
        assert_eq!(escape_child_text("[ ] item"), "\\[ ] item");
        assert_eq!(escape_child_text("[x] done"), "\\[x] done");
        assert_eq!(escape_child_text("#task list"), "\\#task list");
        assert_eq!(escape_child_text("> quoted"), "\\> quoted");
        assert_eq!(escape_child_text("2) second"), "\\2) second");
        assert_eq!(escape_child_text("| cell |"), "\\| cell |");
        assert_eq!(escape_child_text("+ plus"), "\\+ plus");
        // Mid-line hazards are untouched by the leading rule.
        assert_eq!(escape_child_text("a > b"), "a > b");
        assert_eq!(escape_child_text("use 1. sugar"), "use 1. sugar");
    }

    #[test]
    fn created_date_follows_the_configured_day_timezone() {
        let dir = tempfile::tempdir().expect("config dir");
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "timezone: Pacific/Kiritimati\n")
            .expect("config");
        let _guard = bob_env::TestEnvGuard::set(&[(
            "BOB_CONFIG_FILE",
            Some(config.as_os_str()),
        )]);
        let mut note = test_note();
        note.content.title = "Evening note".to_string();
        // UTC+14 is ahead of every host zone, so only the config can
        // date this 11:00 UTC note on the 25th.
        note.created = "2026-10-24T11:00:00Z".to_string();

        let block = render_note(&note, "\t", false, &[]);
        assert!(
            block.markdown.contains("[created::2026-10-25]"),
            "{}",
            block.markdown
        );
    }
}
