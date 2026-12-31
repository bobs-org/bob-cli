//! The Contributions callout of an agent note: what each other agent of the
//! run's swarm did.
//!
//! ```text
//! > [!abstract]- Contributions (2)
//! > **cdx** · gpt · 6m · Order by creation date
//! > - research:202612/demo/demo__cdx.md · [open ↗](https://github.com/…)
//! >
//! > **gem** · gemini · 9m · **failed** · no summary · 2 tries
//! ```
//!
//! Every line starts with `>`. A Bob that does not know the callout skips
//! such lines, but takes a bare `- ` line for evidence or an event.
//!
//! The stored lines are the record: a write that says nothing about
//! contributions puts them back as they are, and [`Contributions::entries`]
//! only reads them. For that, agent text must not look like a part of the
//! line that Bob wrote. Besides the inert boundary, [`header_text`] escapes
//! the separator and `*`, so neither can come from an agent.

use crate::native::{
    gmail::body::{inert_line_body, inert_single_line},
    yaml_spans::Line,
};

use super::note::{
    parse_evidence_item, EvidenceItem, EvidenceLink, ENTRY_SEPARATOR,
};

const HEAD: &str = "> [!abstract]- Contributions (";
const NO_SUMMARY: &str = "no summary";
const UNKNOWN_MODEL: &str = "unknown model";
const UNKNOWN_DURATION: &str = "unknown time";

/// How one agent's part ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContributionOutcome {
    Done,
    Failed,
    Stopped,
}

impl ContributionOutcome {
    pub(crate) const ALL: [Self; 3] = [Self::Done, Self::Failed, Self::Stopped];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
    }
}

/// What one agent did. The strings are raw in an update and inert in what
/// [`Contributions::entries`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Contribution {
    pub(crate) name: String,
    pub(crate) model: Option<String>,
    pub(crate) outcome: ContributionOutcome,
    /// Ready to show, such as `6m`.
    pub(crate) duration: Option<String>,
    /// At least 1.
    pub(crate) tries: u32,
    pub(crate) summary: Option<String>,
    pub(crate) refs: Vec<EvidenceItem>,
    /// How many refs the writer left out.
    pub(crate) more_refs: u32,
}

/// `--contributions-json`: the callout, the number of agents, or both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ContributionsInput {
    /// An empty list clears the callout; `None` leaves it alone.
    pub(crate) entries: Option<Vec<Contribution>>,
    /// Everyone in the swarm, with the agent of the note. Zero clears it.
    pub(crate) agent_count: u32,
    pub(crate) warnings: Vec<String>,
}

/// The callout as the managed region has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Contributions {
    lines: Vec<Line>,
}

impl Contributions {
    /// Render the callout; `None` for an empty list.
    pub(super) fn of(entries: &[Contribution]) -> Option<Self> {
        if entries.is_empty() {
            return None;
        }
        let mut lines = vec![format!("{HEAD}{})", entries.len())];
        for (index, entry) in entries.iter().enumerate() {
            if index > 0 {
                lines.push(">".to_owned());
            }
            lines.push(header_line(entry));
            lines.extend(entry.refs.iter().filter_map(ref_line));
            if entry.more_refs > 0 {
                lines.push(format!("> - +{} more", entry.more_refs));
            }
        }
        // The ending is the note's, which `lines` fills in.
        let lines = lines
            .into_iter()
            .map(|text| Line {
                text,
                ending: String::new(),
            })
            .collect();
        Some(Self { lines })
    }

    /// Read the callout that starts at the first of these lines, and say how
    /// many lines that took. `None` when none starts there.
    pub(super) fn read(lines: &[Line]) -> Option<(Self, usize)> {
        if !lines.first()?.text.starts_with(HEAD) {
            return None;
        }
        let taken = lines
            .iter()
            .take_while(|line| line.text.starts_with('>'))
            .count();
        let lines = lines[..taken].to_vec();
        Some((Self { lines }, taken))
    }

    /// The lines to write. Stored ones keep their own ending.
    pub(super) fn lines(&self, ending: &str) -> Vec<Line> {
        let mut lines = self.lines.clone();
        for line in &mut lines {
            if line.ending.is_empty() {
                ending.clone_into(&mut line.ending);
            }
        }
        lines
    }

    /// What the callout says, as far as Bob can read it.
    pub(crate) fn entries(&self) -> Vec<Contribution> {
        let mut entries: Vec<Contribution> = Vec::new();
        for line in &self.lines[1..] {
            let Some(body) = line.text.trim_end().strip_prefix("> ") else {
                continue;
            };
            if let Some(item) = body.strip_prefix("- ") {
                let Some(entry) = entries.last_mut() else {
                    continue;
                };
                match more_refs(item) {
                    Some(more) => entry.more_refs = more,
                    None => entry.refs.push(parse_evidence_item(item)),
                }
            } else {
                entries.extend(parse_header(body));
            }
        }
        entries
    }
}

/// `> **name** · model · duration[ · **failed**] · summary[ · N tries]`.
fn header_line(entry: &Contribution) -> String {
    let or = |value: &Option<String>, unknown: &str| {
        value
            .as_deref()
            .map(header_text)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| unknown.to_owned())
    };
    let mut parts = vec![
        format!("**{}**", header_text(&entry.name)),
        or(&entry.model, UNKNOWN_MODEL),
        or(&entry.duration, UNKNOWN_DURATION),
    ];
    if entry.outcome != ContributionOutcome::Done {
        parts.push(format!("**{}**", entry.outcome.as_str()));
    }
    parts.push(or(&entry.summary, NO_SUMMARY));
    if entry.tries > 1 {
        parts.push(format!("{} tries", entry.tries));
    }
    format!("> {}", parts.join(ENTRY_SEPARATOR))
}

/// Agent text for one part of a header line.
pub(super) fn header_text(raw: &str) -> String {
    inert_single_line(raw)
        .replace('·', "&middot;")
        .replace('*', "\\*")
}

/// A ref as evidence has it; `None` for one without text.
fn ref_line(item: &EvidenceItem) -> Option<String> {
    let text = inert_line_body(&item.text);
    if text.is_empty() {
        return None;
    }
    // Only Bob says how many are left out.
    let escape = if more_refs(&text).is_some() { "\\" } else { "" };
    let suffix = item
        .link
        .as_ref()
        .map_or_else(String::new, EvidenceLink::suffix);
    Some(format!("> - {escape}{text}{suffix}"))
}

fn more_refs(item: &str) -> Option<u32> {
    item.strip_prefix('+')?.strip_suffix(" more")?.parse().ok()
}

fn parse_header(body: &str) -> Option<Contribution> {
    let mut parts = body.split(ENTRY_SEPARATOR);
    let bold = |part: &str| {
        part.strip_prefix("**")?
            .strip_suffix("**")
            .map(str::to_owned)
    };
    let name = bold(parts.next()?)?;
    let known =
        |part: &str, unknown: &str| (part != unknown).then(|| part.to_owned());
    let model = known(parts.next()?, UNKNOWN_MODEL);
    let duration = known(parts.next()?, UNKNOWN_DURATION);
    let mut part = parts.next()?;
    let mut outcome = ContributionOutcome::Done;
    if let Some(word) = bold(part) {
        outcome = ContributionOutcome::parse(&word)?;
        part = parts.next()?;
    }
    let tries = parts
        .next()
        .and_then(|part| part.strip_suffix(" tries")?.parse().ok())
        .unwrap_or(1);
    Some(Contribution {
        name,
        model,
        outcome,
        duration,
        tries,
        summary: known(part, NO_SUMMARY),
        refs: Vec::new(),
        more_refs: 0,
    })
}
