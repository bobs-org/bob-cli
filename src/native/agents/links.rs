//! Line-borne agent links: `[[<agents.folder>/<YYYY>/<stem>|🤖 <name>]]`.
//!
//! `bob agents bind` writes one such link on the bound task's own line.
//! The link is identity, not title: every derived title and copy (capture's
//! related titles, block-ID minting, `note_tasks::clean_title`, Pomodoro close
//! rows, split titles, and listed task text) strips agent links through
//! [`strip_agent_links`], so a title never reads `🤖 <name>`. Only the bound
//! line itself keeps the link.

use std::sync::OnceLock;

use crate::native::config;

/// The glyph that opens an agent link's alias. bob-plugins hides it behind a
/// monochrome mark in Live Preview; plugins-off Markdown shows it as is.
pub(crate) const AGENT_LINK_GLYPH: &str = "🤖";

/// The link `bind` writes for the note at `<folder>/<year>/<stem>.md`.
pub(crate) fn agent_link(
    folder: &str,
    year: i32,
    stem: &str,
    name: &str,
) -> String {
    format!("[[{folder}/{year:04}/{stem}|{AGENT_LINK_GLYPH} {name}]]")
}

/// One non-embed `[[<folder>/…]]` wikilink on a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentLinkSpan {
    /// Byte range of the whole `[[…]]`.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The link's note path, without alias or fragment (`agents/2026/x`).
    pub(crate) target: String,
    /// The alias with a leading robot glyph dropped, when present.
    pub(crate) name: Option<String>,
}

impl AgentLinkSpan {
    /// The linked note's stem (the last path segment, `.md` dropped).
    pub(crate) fn stem(&self) -> &str {
        let last = self.target.rsplit('/').next().unwrap_or(&self.target);
        last.strip_suffix(".md").unwrap_or(last)
    }

    /// The target without a `.md` suffix, for comparisons.
    pub(crate) fn note_path(&self) -> &str {
        self.target.strip_suffix(".md").unwrap_or(&self.target)
    }

    /// How a log line names the linked agent: its alias name, else the stem.
    pub(crate) fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or_else(|| self.stem())
    }
}

/// Every non-embed wikilink under `folder/` on `line`, in line order.
/// Inline code spans are ignored.
pub(crate) fn agent_link_spans(line: &str, folder: &str) -> Vec<AgentLinkSpan> {
    let prefix = format!("{}/", folder.trim_end_matches('/'));
    let masked = mask_code_spans(line);
    let mut spans = Vec::new();
    let mut offset = 0;
    while let Some(open) = masked[offset..].find("[[").map(|at| offset + at) {
        let Some(close) = masked[open + 2..].find("]]").map(|at| open + 2 + at)
        else {
            break;
        };
        let inner = &line[open + 2..close];
        let embed = open > 0 && line[..open].ends_with('!');
        let target = link_target(inner);
        if !embed && target.starts_with(&prefix) {
            let name = inner
                .split_once('|')
                .map(|(_, alias)| alias.trim())
                .map(|alias| {
                    alias
                        .strip_prefix(AGENT_LINK_GLYPH)
                        .unwrap_or(alias)
                        .trim()
                        .to_owned()
                })
                .filter(|name| !name.is_empty());
            spans.push(AgentLinkSpan {
                start: open,
                end: close + 2,
                target: target.to_owned(),
                name,
            });
        }
        offset = close + 2;
    }
    spans
}

/// `text` with every agent link under `folder/` removed, together with the
/// one space before it, so no derived title reads the robot alias.
pub(crate) fn strip_agent_links_in(text: &str, folder: &str) -> String {
    let spans = agent_link_spans(text, folder);
    if spans.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for span in spans {
        let mut start = span.start;
        if start > cursor && text[..start].ends_with(' ') {
            start -= 1;
        }
        out.push_str(&text[cursor..start]);
        cursor = span.end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// [`strip_agent_links_in`] for the configured `agents.folder`.
pub(crate) fn strip_agent_links(text: &str) -> String {
    if !text.contains("[[") {
        return text.to_owned();
    }
    strip_agent_links_in(text, configured_folder())
}

/// The configured `agents.folder`, read once per process. A configuration
/// error keeps the default so title readers never fail on it; the
/// `bob agents` commands report the error themselves.
pub(crate) fn configured_folder() -> &'static str {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER.get_or_init(resolved_folder)
}

#[cfg(not(test))]
fn resolved_folder() -> String {
    config::load_agents_config(&config::config_path())
        .map(|settings| settings.folder)
        .unwrap_or_else(|_| config::DEFAULT_AGENTS_FOLDER.to_owned())
}

#[cfg(test)]
fn resolved_folder() -> String {
    config::DEFAULT_AGENTS_FOLDER.to_owned()
}

/// The note and the block ID of an agent note's `task:` link,
/// `[[note#^block-id]]`.
pub(crate) fn parse_task_link(link: &str) -> Option<(&str, &str)> {
    let inner = link.trim().strip_prefix("[[")?.strip_suffix("]]")?;
    let (note, id) = inner.split('|').next()?.split_once("#^")?;
    let (note, id) = (note.trim(), id.trim());
    let note = note.strip_suffix(".md").unwrap_or(note);
    (!note.is_empty() && !id.is_empty()).then_some((note, id))
}

/// The note path of a wikilink's inner text: before any `|` alias and `#`
/// heading or block fragment.
fn link_target(inner: &str) -> &str {
    let before_alias = inner.split('|').next().unwrap_or(inner);
    before_alias
        .split('#')
        .next()
        .unwrap_or(before_alias)
        .trim()
}

/// `line` with every inline code span blanked (same byte length).
pub(crate) fn mask_code_spans(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(ch);
        } else if in_code {
            out.extend(std::iter::repeat_n(' ', ch.len_utf8()));
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_line_borne_link() {
        assert_eq!(
            agent_link("agents", 2026, "bob-cli-k3", "bob-cli-k3"),
            "[[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]"
        );
    }

    #[test]
    fn finds_agent_links_and_skips_embeds_code_and_other_folders() {
        let line = "- [/] #task Fix [[agents/2026/k3|🤖 k3]] \
                    ![[agents/2026/embed]] `[[agents/2026/code]]` \
                    [[agentsx/2026/no]] [[agents/2026/bare]] ^id";
        let spans = agent_link_spans(line, "agents");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].target, "agents/2026/k3");
        assert_eq!(spans[0].stem(), "k3");
        assert_eq!(spans[0].name.as_deref(), Some("k3"));
        assert_eq!(
            &line[spans[0].start..spans[0].end],
            "[[agents/2026/k3|🤖 k3]]"
        );
        assert_eq!(spans[1].stem(), "bare");
        assert_eq!(spans[1].display_name(), "bare");
    }

    #[test]
    fn strips_agent_links_with_one_leading_space() {
        assert_eq!(
            strip_agent_links(
                "Fix images [[agents/2026/k3|🤖 k3]] [due:: 2026-12-20]"
            ),
            "Fix images [due:: 2026-12-20]"
        );
        assert_eq!(
            strip_agent_links_in("[[bots/2026/k3|🤖 k3]] Fix", "bots"),
            " Fix"
        );
        assert_eq!(
            strip_agent_links("Read [[work#^a|the design]]"),
            "Read [[work#^a|the design]]"
        );
    }
}
