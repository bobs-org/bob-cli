//! `bob prose diff`: word-level comparison grouped by section.
//!
//! Section identity uses heading words, so bob's own numbering is never a
//! change. A moved section stays one section. Human output marks inserts and
//! deletes with markup as well as color.

use std::{
    io::{self, Read, Write},
    path::Path,
};

use serde::Serialize;
use similar::{ChangeTag, TextDiff};

use super::{
    marker, scan,
    sections::{self, heading_words, PlannedHeading},
    snapshots::{self, SnapshotHistory, SnapshotVersion, TextState},
    vault,
};
use crate::native::style::Styler;

const COMMAND: &str = "bob prose diff";
const RENAME_THRESHOLD: f64 = 0.5;
const SPLIT_THRESHOLD: f64 = 0.55;

pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    pub(super) from: Option<&'a str>,
    pub(super) to: Option<&'a str>,
    pub(super) stdin: bool,
    pub(super) json: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u8,
    command: &'static str,
    capabilities: [&'static str; 1],
    note: String,
    from: Side,
    to: Side,
    sections: Vec<SectionDiff>,
    unchanged: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Side {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ordinal: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SectionState {
    Unchanged,
    Changed,
    Added,
    Deleted,
    Moved,
    Renamed,
    Split,
}

/// One section of a word-level comparison.
#[derive(Debug, Serialize)]
pub(crate) struct SectionDiff {
    pub(crate) state: SectionState,
    pub(crate) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_title: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    to_titles: Vec<String>,
    pub(crate) words: WordCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to_index: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct WordCounts {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) inserted: usize,
    pub(crate) deleted: usize,
    pub(crate) equal: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Run {
    pub(crate) tag: &'static str,
    pub(crate) text: String,
}

#[derive(Debug, Clone)]
struct Section {
    identity: String,
    title: String,
    text: String,
    words: usize,
}

struct Failure {
    refusal: super::plan::Refusal,
}

fn refuse(code: &str, message: impl Into<String>) -> Failure {
    Failure {
        refusal: super::plan::Refusal {
            code: code.to_string(),
            message: message.into(),
        },
    }
}

pub(super) fn run(request: &Request<'_>) -> i32 {
    match compare(request) {
        Ok(report) => {
            if request.json {
                match serde_json::to_string(&report) {
                    Ok(json) => {
                        let _ = writeln!(io::stdout(), "{json}");
                    }
                    Err(error) => {
                        eprintln!("{COMMAND}: encode report: {error}");
                        return 2;
                    }
                }
            } else {
                print_human(&report, &Styler::detect());
            }
            0
        }
        Err(failure) => {
            if request.json {
                let payload = serde_json::json!({
                    "schema_version": 1,
                    "command": "prose.diff",
                    "capabilities": ["prose_diff_v1"],
                    "error": failure.refusal,
                });
                let _ = writeln!(io::stdout(), "{payload}");
            } else {
                eprintln!("{COMMAND}: {}", failure.refusal.message);
            }
            2
        }
    }
}

fn compare(request: &Request<'_>) -> Result<Report, Failure> {
    let path = vault::resolve_note(request.bob_dir, request.note)
        .map_err(|message| refuse("note-not-found", message))?;
    let shown = path.to_string_lossy().replace('\\', "/");
    let live = read_note(request.bob_dir, &path)?;
    if !super::is_prose_note(&path, &live) {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or(&shown);
        return Err(refuse(
            "not-prose",
            format!(
                "{shown} is not a prose note; run `bob prose adopt {stem}` first"
            ),
        ));
    }
    let history = snapshots::history_for_note(request.bob_dir, &path, &live)
        .map_err(|message| refuse("history-unreadable", message))?;
    let from = resolve_from(&history, request.from)?;
    let to = resolve_to(request, &history, &live)?;
    let sections = diff_documents(&from.text, &to.text);
    let unchanged = unchanged_titles(&sections);
    Ok(Report {
        schema_version: 1,
        command: "prose.diff",
        capabilities: ["prose_diff_v1"],
        note: shown,
        from: from.side,
        to: to.side,
        sections,
        unchanged,
    })
}

struct Loaded {
    side: Side,
    text: String,
}

fn resolve_from(
    history: &SnapshotHistory,
    selector: Option<&str>,
) -> Result<Loaded, Failure> {
    let selector = selector.unwrap_or("latest");
    let version = select_kept(history, selector)?;
    Ok(Loaded {
        side: Side {
            kind: "version",
            id: Some(version.id.clone()),
            ordinal: Some(version.ordinal),
        },
        text: version_text(version)?,
    })
}

fn resolve_to(
    request: &Request<'_>,
    history: &SnapshotHistory,
    live: &str,
) -> Result<Loaded, Failure> {
    if request.stdin {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map_err(|error| {
            refuse("unreadable", format!("read stdin: {error}"))
        })?;
        return Ok(Loaded {
            side: Side {
                kind: "stdin",
                id: None,
                ordinal: None,
            },
            text,
        });
    }
    let Some(selector) = request.to else {
        return Ok(Loaded {
            side: Side {
                kind: "live",
                id: None,
                ordinal: None,
            },
            text: live.to_string(),
        });
    };
    let version = select_kept(history, selector)?;
    Ok(Loaded {
        side: Side {
            kind: "version",
            id: Some(version.id.clone()),
            ordinal: Some(version.ordinal),
        },
        text: version_text(version)?,
    })
}

fn select_kept<'a>(
    history: &'a SnapshotHistory,
    selector: &str,
) -> Result<&'a SnapshotVersion, Failure> {
    let version = if selector == "latest" {
        history.versions.iter().rev().find(|version| {
            version.is_snapshot && version.text == TextState::Kept
        })
    } else {
        history.versions.iter().find(|version| {
            selector == version.id
                || selector == format!("v{}", version.ordinal)
        })
    };
    let Some(version) = version else {
        return Err(refuse(
            "version-not-found",
            format!("{selector:?} does not select a kept version"),
        ));
    };
    if version.text != TextState::Kept {
        let state = match version.text {
            TextState::Damaged => "damaged",
            TextState::NotKept => "text not kept",
            TextState::Kept => "text kept",
        };
        return Err(refuse(
            "text-unavailable",
            format!("{} cannot be compared ({state})", version.id),
        ));
    }
    Ok(version)
}

fn version_text(version: &SnapshotVersion) -> Result<String, Failure> {
    let Some(bytes) = &version.bytes else {
        return Err(refuse(
            "text-unavailable",
            format!("{} has no readable saved text", version.id),
        ));
    };
    String::from_utf8(bytes.clone()).map_err(|error| {
        refuse(
            "unreadable",
            format!("{} is not UTF-8: {error}", version.id),
        )
    })
}

fn read_note(bob_dir: &Path, path: &Path) -> Result<String, Failure> {
    crate::native::saved_note::read_to_string(&bob_dir.join(path)).map_err(
        |error| {
            refuse("unreadable", format!("read {}: {error}", path.display()))
        },
    )
}

/// Compare two prose texts by section, numbering headings the way the
/// prose note's own options do.
pub(crate) fn diff_documents(from: &str, to: &str) -> Vec<SectionDiff> {
    align(&parse_sections(from), &parse_sections(to))
}

/// Compare two texts of any note by section. Headings keep their written
/// titles (nothing is numbered), and the frontmatter is its own
/// `Properties` section, so a changed field is a change.
pub(crate) fn diff_note_documents(from: &str, to: &str) -> Vec<SectionDiff> {
    align(&parse_note_sections(from), &parse_note_sections(to))
}

/// The titles of the sections a comparison left unchanged, in order.
pub(crate) fn unchanged_titles(sections: &[SectionDiff]) -> Vec<String> {
    sections
        .iter()
        .filter(|section| section.state == SectionState::Unchanged)
        .map(|section| section.title.clone())
        .collect()
}

fn parse_sections(text: &str) -> Vec<Section> {
    let options = marker::parse_options(text);
    sections_of(text, options.numbering, false)
}

fn parse_note_sections(text: &str) -> Vec<Section> {
    sections_of(text, false, true)
}

/// The title of the frontmatter section in [`diff_note_documents`].
const PROPERTIES: &str = "Properties";

fn sections_of(text: &str, numbering: bool, properties: bool) -> Vec<Section> {
    let document = scan::classify(text);
    let numbering = sections::plan_headings(&document.lines, numbering);
    let mut sections = Vec::new();
    if properties && let Some(section) = properties_section(&document) {
        sections.push(section);
    }
    let first = numbering
        .headings
        .first()
        .map_or(document.lines.len(), |heading| heading.line);
    if let Some(preamble) = preamble_section(&document, first) {
        sections.push(preamble);
    }
    for (index, heading) in numbering.headings.iter().enumerate() {
        let end = numbering
            .headings
            .get(index + 1)
            .map_or(document.lines.len(), |next| next.line);
        let body_start = heading_body_start(heading, end);
        sections.push(Section {
            identity: heading_words(&heading.title),
            title: display_title(heading),
            text: section_text(&heading.title, &document, body_start, end),
            words: outline_words(&document, body_start, end)
                + heading.title.split_whitespace().count(),
        });
    }
    sections
}

/// The frontmatter's fields as one section, without its `---` fences.
fn properties_section(document: &scan::Document<'_>) -> Option<Section> {
    let mut text = String::new();
    for line in document
        .lines
        .iter()
        .take_while(|line| line.region == scan::Region::Frontmatter)
    {
        if line.content.trim_end() == "---" {
            continue;
        }
        text.push_str(line.content);
        text.push('\n');
    }
    let words = text.split_whitespace().count();
    (words > 0).then(|| Section {
        // Heading identities never start with a NUL, so the properties
        // never pair with a heading titled "Properties".
        identity: "\u{0}properties".to_string(),
        title: PROPERTIES.to_string(),
        text,
        words,
    })
}

fn preamble_section(
    document: &scan::Document<'_>,
    first_heading: usize,
) -> Option<Section> {
    let start = document
        .lines
        .iter()
        .position(|line| line.region != scan::Region::Frontmatter)
        .unwrap_or(first_heading);
    if start >= first_heading {
        return None;
    }
    let text = join_lines(document, start, first_heading);
    text.split_whitespace().next()?;
    Some(Section {
        identity: String::new(),
        title: "Opening".to_string(),
        text,
        words: outline_words(document, start, first_heading),
    })
}

fn heading_body_start(heading: &PlannedHeading, end: usize) -> usize {
    let after_title = heading.line.saturating_add(1);
    if heading.setext {
        heading
            .underline
            .map_or(after_title, |underline| underline.saturating_add(1))
            .min(end)
    } else {
        after_title.min(end)
    }
}

fn display_title(heading: &PlannedHeading) -> String {
    match heading.number.as_deref() {
        Some(number) if heading.title.is_empty() => number.to_string(),
        Some(number) => format!("{number} {}", heading.title.trim()),
        None => heading.title.trim().to_string(),
    }
}

fn section_text(
    title: &str,
    document: &scan::Document<'_>,
    start: usize,
    end: usize,
) -> String {
    let mut text = title.trim().to_string();
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&join_lines(document, start, end));
    text
}

fn join_lines(
    document: &scan::Document<'_>,
    start: usize,
    end: usize,
) -> String {
    let mut out = String::new();
    for line in document.lines.iter().take(end).skip(start) {
        if line.region == scan::Region::Frontmatter
            || line.region == scan::Region::SetextUnderline
        {
            continue;
        }
        out.push_str(line.content);
        out.push('\n');
    }
    out
}

fn outline_words(
    document: &scan::Document<'_>,
    start: usize,
    end: usize,
) -> usize {
    document
        .lines
        .iter()
        .take(end)
        .skip(start)
        .filter(|line| {
            !matches!(
                line.region,
                scan::Region::Frontmatter
                    | scan::Region::Fence
                    | scan::Region::UnclosedFence
                    | scan::Region::Math
                    | scan::Region::PercentComment
                    | scan::Region::HtmlComment
                    | scan::Region::HtmlBlock
                    | scan::Region::SetextUnderline
            )
        })
        .map(|line| line.content.split_whitespace().count())
        .sum()
}

#[derive(Clone, Copy)]
enum Pair {
    Match {
        from: usize,
        to: usize,
        renamed: bool,
    },
    Split {
        from: usize,
        to: usize,
        count: usize,
    },
    Deleted(usize),
    Added(usize),
}

fn align(from: &[Section], to: &[Section]) -> Vec<SectionDiff> {
    let mut from_used = vec![false; from.len()];
    let mut to_used = vec![false; to.len()];
    let mut pairs = Vec::new();

    match_unique_identities(from, to, &mut from_used, &mut to_used, &mut pairs);
    match_duplicate_identities(
        from,
        to,
        &mut from_used,
        &mut to_used,
        &mut pairs,
    );
    match_splits(from, to, &mut from_used, &mut to_used, &mut pairs);
    match_renames(from, to, &mut from_used, &mut to_used, &mut pairs);

    for (index, used) in from_used.iter().enumerate() {
        if !used {
            pairs.push(Pair::Deleted(index));
        }
    }
    for (index, used) in to_used.iter().enumerate() {
        if !used {
            pairs.push(Pair::Added(index));
        }
    }
    pairs.sort_by_key(|pair| match *pair {
        Pair::Match { to, .. } | Pair::Split { to, .. } | Pair::Added(to) => {
            (0, to)
        }
        Pair::Deleted(from) => (1, from),
    });

    pairs
        .into_iter()
        .map(|pair| pair_diff(from, to, pair))
        .collect()
}

fn match_unique_identities(
    from: &[Section],
    to: &[Section],
    from_used: &mut [bool],
    to_used: &mut [bool],
    pairs: &mut Vec<Pair>,
) {
    for (from_index, left) in from.iter().enumerate() {
        if from_used[from_index] || left.identity.is_empty() {
            continue;
        }
        let from_hits: Vec<usize> = from
            .iter()
            .enumerate()
            .filter(|(index, section)| {
                !from_used[*index] && section.identity == left.identity
            })
            .map(|(index, _)| index)
            .collect();
        let to_hits: Vec<usize> = to
            .iter()
            .enumerate()
            .filter(|(index, section)| {
                !to_used[*index] && section.identity == left.identity
            })
            .map(|(index, _)| index)
            .collect();
        if from_hits.len() == 1 && to_hits.len() == 1 {
            from_used[from_hits[0]] = true;
            to_used[to_hits[0]] = true;
            pairs.push(Pair::Match {
                from: from_hits[0],
                to: to_hits[0],
                renamed: false,
            });
        }
    }
    if !from.is_empty()
        && !to.is_empty()
        && from[0].identity.is_empty()
        && to[0].identity.is_empty()
        && !from_used[0]
        && !to_used[0]
    {
        from_used[0] = true;
        to_used[0] = true;
        pairs.push(Pair::Match {
            from: 0,
            to: 0,
            renamed: false,
        });
    }
}

fn match_duplicate_identities(
    from: &[Section],
    to: &[Section],
    from_used: &mut [bool],
    to_used: &mut [bool],
    pairs: &mut Vec<Pair>,
) {
    for (from_index, left) in from.iter().enumerate() {
        if from_used[from_index] || left.identity.is_empty() {
            continue;
        }
        let Some(to_index) =
            to.iter().enumerate().position(|(index, section)| {
                !to_used[index] && section.identity == left.identity
            })
        else {
            continue;
        };
        from_used[from_index] = true;
        to_used[to_index] = true;
        pairs.push(Pair::Match {
            from: from_index,
            to: to_index,
            renamed: false,
        });
    }
}

fn match_splits(
    from: &[Section],
    to: &[Section],
    from_used: &mut [bool],
    to_used: &mut [bool],
    pairs: &mut Vec<Pair>,
) {
    for from_index in 0..from.len() {
        if from_used[from_index] {
            continue;
        }
        let unused: Vec<usize> =
            (0..to.len()).filter(|&index| !to_used[index]).collect();
        for pair in unused.windows(2) {
            let first = pair[0];
            let second = pair[1];
            if second != first + 1 {
                continue;
            }
            let combined = format!("{}\n{}", to[first].text, to[second].text);
            if similarity(&from[from_index].text, &combined) < SPLIT_THRESHOLD {
                continue;
            }
            from_used[from_index] = true;
            to_used[first] = true;
            to_used[second] = true;
            pairs.push(Pair::Split {
                from: from_index,
                to: first,
                count: 2,
            });
            break;
        }
    }
}

fn match_renames(
    from: &[Section],
    to: &[Section],
    from_used: &mut [bool],
    to_used: &mut [bool],
    pairs: &mut Vec<Pair>,
) {
    let mut candidates = Vec::new();
    for (from_index, left) in from.iter().enumerate() {
        if from_used[from_index] {
            continue;
        }
        for (to_index, right) in to.iter().enumerate() {
            if to_used[to_index] {
                continue;
            }
            let score = similarity(&left.text, &right.text);
            if score >= RENAME_THRESHOLD {
                candidates.push((score, from_index, to_index));
            }
        }
    }
    candidates.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    for (_, from_index, to_index) in candidates {
        if from_used[from_index] || to_used[to_index] {
            continue;
        }
        from_used[from_index] = true;
        to_used[to_index] = true;
        pairs.push(Pair::Match {
            from: from_index,
            to: to_index,
            renamed: true,
        });
    }
}

fn pair_diff(from: &[Section], to: &[Section], pair: Pair) -> SectionDiff {
    match pair {
        Pair::Match {
            from: from_index,
            to: to_index,
            renamed,
        } => {
            let left = &from[from_index];
            let right = &to[to_index];
            let runs = word_runs(&left.text, &right.text);
            let words = count_runs(left.words, right.words, &runs);
            let unchanged = words.inserted == 0 && words.deleted == 0;
            let moved = from_index != to_index;
            let state = if renamed {
                SectionState::Renamed
            } else if moved {
                SectionState::Moved
            } else if unchanged {
                SectionState::Unchanged
            } else {
                SectionState::Changed
            };
            SectionDiff {
                state,
                title: right.title.clone(),
                from_title: (renamed || left.title != right.title)
                    .then(|| left.title.clone()),
                to_titles: Vec::new(),
                words,
                from_index: Some(from_index),
                to_index: Some(to_index),
                runs: if state == SectionState::Unchanged {
                    Vec::new()
                } else {
                    runs
                },
            }
        }
        Pair::Split {
            from: from_index,
            to: to_index,
            count,
        } => {
            let left = &from[from_index];
            let parts: Vec<&Section> =
                (0..count).map(|offset| &to[to_index + offset]).collect();
            let combined = parts
                .iter()
                .map(|section| section.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let to_words = parts.iter().map(|section| section.words).sum();
            let runs = word_runs(&left.text, &combined);
            SectionDiff {
                state: SectionState::Split,
                title: parts[0].title.clone(),
                from_title: Some(left.title.clone()),
                to_titles: parts
                    .iter()
                    .map(|section| section.title.clone())
                    .collect(),
                words: count_runs(left.words, to_words, &runs),
                from_index: Some(from_index),
                to_index: Some(to_index),
                runs,
            }
        }
        Pair::Deleted(from_index) => {
            let left = &from[from_index];
            SectionDiff {
                state: SectionState::Deleted,
                title: left.title.clone(),
                from_title: None,
                to_titles: Vec::new(),
                words: WordCounts {
                    from: left.words,
                    to: 0,
                    inserted: 0,
                    deleted: left.words,
                    equal: 0,
                },
                from_index: Some(from_index),
                to_index: None,
                runs: vec![Run {
                    tag: "delete",
                    text: left.text.clone(),
                }],
            }
        }
        Pair::Added(to_index) => {
            let right = &to[to_index];
            SectionDiff {
                state: SectionState::Added,
                title: right.title.clone(),
                from_title: None,
                to_titles: Vec::new(),
                words: WordCounts {
                    from: 0,
                    to: right.words,
                    inserted: right.words,
                    deleted: 0,
                    equal: 0,
                },
                from_index: None,
                to_index: Some(to_index),
                runs: vec![Run {
                    tag: "insert",
                    text: right.text.clone(),
                }],
            }
        }
    }
}

fn word_runs(from: &str, to: &str) -> Vec<Run> {
    let diff = TextDiff::from_words(from, to);
    let mut runs: Vec<Run> = Vec::new();
    for change in diff.iter_all_changes() {
        let tag = match change.tag() {
            ChangeTag::Equal => "equal",
            ChangeTag::Delete => "delete",
            ChangeTag::Insert => "insert",
        };
        if let Some(last) = runs.last_mut()
            && last.tag == tag
        {
            last.text.push_str(change.value());
        } else {
            runs.push(Run {
                tag,
                text: change.value().to_string(),
            });
        }
    }
    runs
}

fn count_runs(from_words: usize, to_words: usize, runs: &[Run]) -> WordCounts {
    let mut inserted = 0;
    let mut deleted = 0;
    let mut equal = 0;
    for run in runs {
        let words = run.text.split_whitespace().count();
        match run.tag {
            "insert" => inserted += words,
            "delete" => deleted += words,
            _ => equal += words,
        }
    }
    WordCounts {
        from: from_words,
        to: to_words,
        inserted,
        deleted,
        equal,
    }
}

fn similarity(left: &str, right: &str) -> f64 {
    let runs = word_runs(left, right);
    let mut equal = 0;
    let mut total = 0;
    for run in &runs {
        let words = run.text.split_whitespace().count();
        total += words;
        if run.tag == "equal" {
            equal += words;
        }
    }
    if total == 0 {
        1.0
    } else {
        equal as f64 / total as f64
    }
}

fn print_human(report: &Report, styler: &Styler) {
    let from = side_label(&report.from);
    let to = side_label(&report.to);
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{} {from} → {to}", styler.bold(&report.note));
    write_sections(&mut out, &report.sections, &report.unchanged, styler);
}

/// Print every changed section, then the unchanged titles (or `No
/// changes.`), exactly as `bob prose diff` prints them under its header.
pub(crate) fn write_sections(
    out: &mut dyn Write,
    sections: &[SectionDiff],
    unchanged: &[String],
    styler: &Styler,
) {
    for section in sections
        .iter()
        .filter(|section| section.state != SectionState::Unchanged)
    {
        print_section(out, section, styler);
    }
    if !unchanged.is_empty() {
        let _ = writeln!(out, "\nUnchanged: {}", unchanged.join(" · "));
    } else if sections
        .iter()
        .all(|section| section.state == SectionState::Unchanged)
    {
        let _ = writeln!(out, "No changes.");
    }
}

fn side_label(side: &Side) -> String {
    match (side.kind, side.ordinal) {
        ("version", Some(ordinal)) => format!("v{ordinal}"),
        ("live", _) => "live".to_string(),
        ("stdin", _) => "stdin".to_string(),
        (kind, _) => kind.to_string(),
    }
}

fn print_section(out: &mut dyn Write, section: &SectionDiff, styler: &Styler) {
    let delta =
        format!("+{}  −{}", section.words.inserted, section.words.deleted);
    let extra = section.state_note();
    let heading = if section.title.is_empty() {
        section.state_label().to_string()
    } else {
        format!("## {}", section.title)
    };
    let _ = writeln!(
        out,
        "\n{}{extra}  {}",
        styler.bold(&heading),
        styler.dim(&delta)
    );
    if matches!(section.state, SectionState::Added | SectionState::Deleted) {
        return;
    }
    let rendered = render_runs(&section.runs, styler);
    if !rendered.trim().is_empty() {
        let _ = writeln!(out, "{rendered}");
    }
}

impl SectionDiff {
    /// What happened to the section beyond its words, for a heading line:
    /// `  (moved from 2)`, `  (was Memory)`, `  (added)`, or nothing.
    pub(crate) fn state_note(&self) -> String {
        match self.state {
            SectionState::Moved => self
                .from_index
                .map(|index| format!("  (moved from {})", index + 1))
                .unwrap_or_default(),
            SectionState::Renamed => self
                .from_title
                .as_deref()
                .map(|title| format!("  (was {title})"))
                .unwrap_or_default(),
            SectionState::Split => {
                if self.to_titles.len() > 1 {
                    format!("  (split into {})", self.to_titles.join(" · "))
                } else {
                    "  (split)".to_string()
                }
            }
            SectionState::Added => "  (added)".to_string(),
            SectionState::Deleted => "  (deleted)".to_string(),
            _ => String::new(),
        }
    }

    pub(crate) fn state_label(&self) -> &'static str {
        match self.state {
            SectionState::Unchanged => "unchanged",
            SectionState::Changed => "changed",
            SectionState::Added => "added",
            SectionState::Deleted => "deleted",
            SectionState::Moved => "moved",
            SectionState::Renamed => "renamed",
            SectionState::Split => "split",
        }
    }
}

/// Word runs as marked-up text: deletions `~~struck~~` in red, insertions
/// `**bold**` in green, so the change reads without color too.
pub(crate) fn render_runs(runs: &[Run], styler: &Styler) -> String {
    let mut out = String::new();
    for run in runs {
        match run.tag {
            "delete" => {
                let marked = format!("~~{}~~", collapse_ws(&run.text));
                out.push_str(&styler.red(&marked));
            }
            "insert" => {
                let marked = format!("**{}**", collapse_ws(&run.text));
                out.push_str(&styler.green(&marked));
            }
            _ => out.push_str(&run.text),
        }
    }
    collapse_blank_lines(&out)
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blank = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
            }
            blank = true;
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
            blank = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{diff_documents, SectionState};

    fn note(body: &str) -> String {
        format!("---\ntype: \"[[prose]]\"\n---\n\n{body}")
    }

    fn states(from: &str, to: &str) -> Vec<(SectionState, String)> {
        diff_documents(&note(from), &note(to))
            .into_iter()
            .map(|section| (section.state, section.title))
            .collect()
    }

    #[test]
    fn renumbering_is_not_a_change() {
        let from = "# Alpha\n\nSame words.\n\n# Beta\n\nStill here.\n";
        let to = "# 1. Alpha\n\nSame words.\n\n# 2. Beta\n\nStill here.\n";
        let diff = diff_documents(&note(from), &note(to));
        assert!(
            diff.iter()
                .all(|section| section.state == SectionState::Unchanged),
            "{diff:?}"
        );
    }

    #[test]
    fn renamed_section_keeps_its_body() {
        let from = "# Memory\n\nSASE agents share a glossary they can query.\n";
        let to = "# Glossary\n\nSASE agents share a glossary they can query.\n";
        let diff = diff_documents(&note(from), &note(to));
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].state, SectionState::Renamed);
        assert_eq!(diff[0].from_title.as_deref(), Some("1. Memory"));
        assert!(diff[0].title.contains("Glossary"));
    }

    #[test]
    fn moved_section_is_moved_not_deleted_and_added() {
        let from =
            "# Alpha\n\nFirst body stays.\n\n# Beta\n\nSecond body stays.\n";
        let to =
            "# Beta\n\nSecond body stays.\n\n# Alpha\n\nFirst body stays.\n";
        let diff = states(from, to);
        assert!(
            diff.iter().any(|(state, _)| *state == SectionState::Moved),
            "{diff:?}"
        );
        assert!(
            diff.iter().all(|(state, _)| *state != SectionState::Added
                && *state != SectionState::Deleted),
            "{diff:?}"
        );
    }

    #[test]
    fn split_section_is_one_split() {
        let from = "# Whole\n\nAlpha paragraph lives here.\n\nBeta paragraph lives here too.\n";
        let to = "# Alpha\n\nAlpha paragraph lives here.\n\n# Beta\n\nBeta paragraph lives here too.\n";
        let diff = diff_documents(&note(from), &note(to));
        assert!(
            diff.iter()
                .any(|section| section.state == SectionState::Split),
            "{diff:?}"
        );
        assert_eq!(
            diff.iter()
                .filter(|section| section.state == SectionState::Split)
                .count(),
            1
        );
    }

    #[test]
    fn deleted_section_is_deleted() {
        let from = "# Keep\n\nStays.\n\n# Drop\n\nGoes away forever.\n";
        let to = "# Keep\n\nStays.\n";
        let diff = states(from, to);
        assert!(
            diff.iter()
                .any(|(state, title)| *state == SectionState::Deleted
                    && title.contains("Drop")),
            "{diff:?}"
        );
    }

    #[test]
    fn code_block_and_footnote_edits_count() {
        let from =
            "# Body\n\nHello.\n\n```\nold\n```\n\nSee [^1].\n\n[^1]: first\n";
        let to =
            "# Body\n\nHello.\n\n```\nnew\n```\n\nSee [^1].\n\n[^1]: second\n";
        let diff = diff_documents(&note(from), &note(to));
        let changed = diff
            .iter()
            .find(|section| section.state == SectionState::Changed)
            .expect("code and footnote edits change the section");
        let joined = changed
            .runs
            .iter()
            .map(|run| format!("{}:{}", run.tag, run.text))
            .collect::<Vec<_>>()
            .join("|");
        assert!(joined.contains("old"), "{joined}");
        assert!(joined.contains("new"), "{joined}");
        assert!(joined.contains("first"), "{joined}");
        assert!(joined.contains("second"), "{joined}");
    }

    #[test]
    fn emoji_and_combining_characters_round_trip() {
        let from = "# Café\n\nA 🧠 note about café.\n";
        let to = "# Café\n\nA 🧠 note about café and more.\n";
        let diff = diff_documents(&note(from), &note(to));
        let changed = diff
            .iter()
            .find(|section| section.state == SectionState::Changed)
            .expect("added word is a change");
        assert!(changed.words.inserted >= 1);
        assert!(
            changed.runs.iter().any(|run| run.tag == "equal"
                && (run.text.contains('🧠') || run.text.contains("café"))),
            "{:?}",
            changed.runs
        );
    }
}
