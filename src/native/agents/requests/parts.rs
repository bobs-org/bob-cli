//! Source-ordered inline parts. Collect byte spans first so Markdown,
//! Obsidian, and bare URLs can never reorder one another's attachments.

use std::{ops::Range, path::Path, sync::LazyLock};

use pulldown_cmark::{Event, LinkType, Parser, Tag};
use regex::Regex;
use serde::Serialize;

use super::{
    agent_tags, attachments::Attachments, is_tag_token, line_links,
    mask_code_spans, targets::Target, task_status_hooks, NoteView, Vault,
};
use crate::native::{clock_tags, task_fields, task_tags};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub(super) enum Part {
    Text {
        text: String,
    },
    Link {
        display: String,
        target: Box<Target>,
    },
    Url {
        display: String,
        url: String,
    },
    Embed {
        attachment: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    r#type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scheduled: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<String>,
    tags: Vec<String>,
}

impl Metadata {
    fn field(&mut self, key: &str, value: String) {
        if value.is_empty() {
            return;
        }
        let slot = match key {
            "type" | "theme" => &mut self.r#type,
            "priority" => &mut self.priority,
            "created" => &mut self.created,
            "scheduled" => &mut self.scheduled,
            "start" => &mut self.start,
            "due" => &mut self.due,
            _ => return,
        };
        slot.get_or_insert(value);
    }

    fn tag(&mut self, tag: &str, filter: &str) {
        if tag != filter
            && !agent_tags::AGENT_REQUEST_TAGS
                .iter()
                .any(|t| t.tag.eq_ignore_ascii_case(tag))
            && task_tags::bob_owned_tag(tag.trim_start_matches('#')).is_none()
        {
            self.tags.push(tag.to_owned());
        }
    }
}

enum Token {
    Literal,
    Field(String, String),
    Tag,
    Link {
        raw: String,
        label: String,
        embed: bool,
    },
}

static BARE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(?:[a-z][a-z0-9+.-]*://|mailto:|obsidian:|file:)[^\s<>"`]+"#,
    )
    .expect("bare URL pattern")
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z][a-zA-Z0-9.+-]*:").expect("URI scheme")
});

fn tokens(line: &str) -> Vec<(Range<usize>, Token)> {
    let mut spans = Vec::new();
    for (event, range) in Parser::new(line).into_offset_iter() {
        let (raw, embed) = match event {
            Event::Code(_) => {
                spans.push((range, Token::Literal));
                continue;
            }
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            }) => {
                let url = if link_type == LinkType::Email {
                    format!("mailto:{dest_url}")
                } else {
                    dest_url.into_string()
                };
                (url, false)
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                (dest_url.into_string(), true)
            }
            _ => continue,
        };
        let source = &line[range.clone()];
        let label = source
            .strip_prefix('!')
            .unwrap_or(source)
            .strip_prefix('[')
            .and_then(|label| label.split_once("]("))
            .map_or("", |(label, _)| label)
            .to_owned();
        spans.push((range, Token::Link { raw, label, embed }));
    }
    for link in line_links(line) {
        let start = link.start - usize::from(link.embed);
        let raw = link.destination(line).to_owned();
        spans.push((
            start..link.end,
            Token::Link {
                raw,
                label: link.alias.unwrap_or_default(),
                embed: link.embed,
            },
        ));
    }
    let masked = mask_code_spans(line);
    for found in BARE_URL.find_iter(&masked) {
        let url = found
            .as_str()
            .trim_end_matches(['.', ',', ';', '!', '?', ']', '}']);
        let url = if url.matches(')').count() > url.matches('(').count() {
            url.strip_suffix(')').unwrap_or(url)
        } else {
            url
        };
        spans.push((
            found.start()..found.start() + url.len(),
            Token::Link {
                raw: url.to_owned(),
                label: String::new(),
                embed: false,
            },
        ));
    }
    for field in task_fields::all_inline_fields(&masked) {
        spans.push((
            field.start..field.end,
            Token::Field(field.key, field.value),
        ));
    }
    for (start, end) in clock_tags::live_hash_tokens(line) {
        let tag = line[start..end]
            .trim_end_matches(clock_tags::is_tag_right_boundary);
        if is_tag_token(tag) {
            spans.push((start..start + tag.len(), Token::Tag));
        }
    }
    spans.sort_by_key(|(range, _)| range.start);
    spans
}

/// Whether a line of prose links anything.
pub(super) fn has_link(line: &str) -> bool {
    tokens(line)
        .iter()
        .any(|(_, token)| matches!(token, Token::Link { .. }))
}

/// An embed's label without the `400` or `400x300` that sizes it.
fn embed_label(label: &str) -> &str {
    let (text, size) = label.rsplit_once('|').unwrap_or(("", label));
    let sized = size.split('x').all(|side| {
        !side.is_empty() && side.bytes().all(|b| b.is_ascii_digit())
    });
    if sized {
        text
    } else {
        label
    }
}

impl Vault<'_> {
    /// Prose that is not a task's own: only links turn into parts. Tags, inline
    /// fields, and code keep their spelling, so no word goes missing, and an
    /// embed is a plain link.
    pub(super) fn link_parts(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        line: &str,
    ) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut offset = 0;
        for (range, token) in tokens(line) {
            if range.start < offset
                || matches!(token, Token::Field(..) | Token::Tag)
            {
                continue;
            }
            text.push_str(&line[offset..range.start]);
            offset = range.end;
            let Token::Link { raw, label, embed } = token else {
                text.push_str(&line[range]);
                continue;
            };
            let display = if embed {
                embed_label(&label).to_owned()
            } else {
                label
            };
            flush_text(&mut parts, &mut text);
            parts.push(if SCHEME.is_match(&raw) {
                Part::Url { display, url: raw }
            } else {
                let (display, target) =
                    self.any_target(relative, note, &raw, display);
                Part::Link {
                    display,
                    target: Box::new(target),
                }
            });
        }
        text.push_str(&line[offset..]);
        flush_text(&mut parts, &mut text);
        parts
    }

    pub(super) fn parts(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        line: &str,
        owner: &str,
        attachments: &mut Attachments,
        mut metadata: Option<&mut Metadata>,
    ) -> Vec<Part> {
        let line = line.trim();
        let line = task_status_hooks::trailing_block_id(line)
            .map_or(line, |id| line[..line.len() - id.len() - 1].trim_end());
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut offset = 0;
        for (range, token) in tokens(line) {
            // The outermost span owns its entire source, including code,
            // tags and URLs inside a link or field.
            if range.start < offset {
                continue;
            }
            text.push_str(&line[offset..range.start]);
            offset = range.end;
            let part = match token {
                Token::Literal => {
                    text.push_str(&line[range]);
                    continue;
                }
                Token::Field(key, value) => {
                    if let Some(meta) = &mut metadata {
                        meta.field(&key, value);
                    }
                    None
                }
                Token::Tag => {
                    if let Some(meta) = &mut metadata {
                        meta.tag(&line[range], &self.settings.global_filter);
                    }
                    None
                }
                Token::Link { raw, label, embed } => {
                    if !embed && SCHEME.is_match(&raw) {
                        Some(Part::Url {
                            display: label,
                            url: raw,
                        })
                    } else if let Some(attachment) =
                        attachments.register(self, relative, &raw, embed, owner)
                    {
                        Some(Part::Embed { attachment })
                    } else {
                        self.local_target(relative, note, &raw, label).map(
                            |(display, target)| Part::Link {
                                display,
                                target: Box::new(target),
                            },
                        )
                    }
                }
            };
            if let Some(part) = part {
                flush_text(&mut parts, &mut text);
                parts.push(part);
            } else if line[offset..].starts_with(char::is_whitespace)
                || offset == line.len()
            {
                text.truncate(text.trim_end().len());
            }
        }
        text.push_str(&line[offset..]);
        text.truncate(text.trim_end().len());
        flush_text(&mut parts, &mut text);
        parts
    }
}

fn flush_text(parts: &mut Vec<Part>, text: &mut String) {
    let value = if parts.is_empty() {
        text.trim_start()
    } else {
        text.as_str()
    };
    if !value.is_empty() {
        parts.push(Part::Text {
            text: value.to_owned(),
        });
    }
    text.clear();
}
