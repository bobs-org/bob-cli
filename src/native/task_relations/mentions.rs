//! Task-to-task block-link mentions (`docs/task-relations.md` §19).
//!
//! This is an occurrence scanner only. It derives candidate source/target
//! pairs from task text; relation and dependency precedence, writable-target
//! filtering, and mirror writes belong to the reconciliation pass.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use super::super::{
    collect_done::block_ids_in_markdown,
    task_dependencies::{
        block_link_spans, blocks::has_task_tag, inline_code_spans,
        is_managed_dependency_line, parse::parse_dependency_line,
        DependencyLine,
    },
    task_status_hooks::{
        after_list_marker, fenced_lines, leading_indentation_width,
        logical_lines, nearest_parent_list_item, FileScan, TaskLine,
    },
    vault_links::NoteIndex,
};
use super::parse::{is_subprojects_line, links_children_of};
use crate::native::task_relations::{is_relation_line, LinksLine};

/// One source task and target task pair with at least one qualifying link.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MentionPair {
    pub(crate) source_path: PathBuf,
    pub(crate) source_line: usize,
    pub(crate) source_block_id: Option<String>,
    pub(crate) target_path: PathBuf,
    pub(crate) target_block_id: String,
    pub(crate) occurrence_count: usize,
    /// Keep existing mirrors and do not add this pair when source evidence is
    /// incomplete (duplicate source id, malformed edge, or unclosed fence).
    pub(crate) source_uncertain: bool,
}

/// Scan result sorted by source and target identity for deterministic callers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MentionScan {
    pub(crate) pairs: Vec<MentionPair>,
}

/// Find task-owned block-link occurrences across an already parsed note set.
/// `files` may include active notes, the previous daily note, and `done/`
/// archives. The caller applies the existing writability and precedence rules.
///
/// Linear in total lines: comment spans, malformed Depends-On owners, and
/// per-note block-ID counts are derived once per file, not once per task
/// or per link.
pub(crate) fn scan_mentions<'a>(
    files: impl IntoIterator<Item = &'a FileScan>,
    note_index: &NoteIndex,
) -> MentionScan {
    let files: Vec<&FileScan> = files.into_iter().collect();
    scan_mentions_inner(&files, &files, note_index, None)
}

/// Source-restricted variant for capture mirror planning: only `sources`
/// are scanned as mention sources, while `targets` (sources plus
/// extra link targets) stay available for block-ID resolution. This avoids
/// scanning vault-wide extra targets as sources only to filter them out.
pub(crate) fn scan_mention_sources<'a>(
    sources: &[&'a FileScan],
    targets: &[&'a FileScan],
    note_index: &NoteIndex,
) -> MentionScan {
    scan_mentions_inner(sources, targets, note_index, None)
}

#[cfg(test)]
pub(crate) fn scan_mentions_counted<'a>(
    files: impl IntoIterator<Item = &'a FileScan>,
    note_index: &NoteIndex,
    work: &mut usize,
) -> MentionScan {
    let files: Vec<&FileScan> = files.into_iter().collect();
    scan_mentions_inner(&files, &files, note_index, Some(work))
}

#[cfg(test)]
pub(crate) fn scan_mention_sources_counted<'a>(
    sources: &[&'a FileScan],
    targets: &[&'a FileScan],
    note_index: &NoteIndex,
    work: &mut usize,
) -> MentionScan {
    scan_mentions_inner(sources, targets, note_index, Some(work))
}

fn scan_mentions_inner(
    sources: &[&FileScan],
    targets: &[&FileScan],
    note_index: &NoteIndex,
    mut work: Option<&mut usize>,
) -> MentionScan {
    let mut bump = |n: usize| {
        if let Some(counter) = work.as_mut() {
            **counter += n;
        }
    };
    // Per-note block-ID and task-ID counts, computed once per note.
    // Previously `id_counts_for` reran `block_ids_in_markdown` per link.
    let mut id_counts_by_path: BTreeMap<PathBuf, BTreeMap<String, usize>> =
        BTreeMap::new();
    let mut task_counts_by_path: BTreeMap<PathBuf, BTreeMap<String, usize>> =
        BTreeMap::new();
    let mut files_by_path: BTreeMap<PathBuf, &FileScan> = BTreeMap::new();
    for file in targets {
        files_by_path.insert(file.relative_path.clone(), *file);
    }
    for file in targets {
        if id_counts_by_path.contains_key(&file.relative_path) {
            continue;
        }
        let mut id_counts = BTreeMap::<String, usize>::new();
        for id in block_ids_in_markdown(&file.contents) {
            *id_counts.entry(id).or_default() += 1;
        }
        bump(file.contents.lines().count());
        let mut task_counts = BTreeMap::<String, usize>::new();
        for task in &file.tasks {
            if let Some(id) = task.block_id.as_ref() {
                *task_counts.entry(id.clone()).or_default() += 1;
            }
        }
        id_counts_by_path.insert(file.relative_path.clone(), id_counts);
        task_counts_by_path.insert(file.relative_path.clone(), task_counts);
    }
    // Sources may repeat a target path; ensure every source has counts.
    for file in sources {
        if id_counts_by_path.contains_key(&file.relative_path) {
            continue;
        }
        let mut id_counts = BTreeMap::<String, usize>::new();
        for id in block_ids_in_markdown(&file.contents) {
            *id_counts.entry(id).or_default() += 1;
        }
        bump(file.contents.lines().count());
        let mut task_counts = BTreeMap::<String, usize>::new();
        for task in &file.tasks {
            if let Some(id) = task.block_id.as_ref() {
                *task_counts.entry(id.clone()).or_default() += 1;
            }
        }
        files_by_path.insert(file.relative_path.clone(), *file);
        id_counts_by_path.insert(file.relative_path.clone(), id_counts);
        task_counts_by_path.insert(file.relative_path.clone(), task_counts);
    }

    let mut pairs: BTreeMap<(PathBuf, usize, PathBuf, String), MentionPair> =
        BTreeMap::new();

    for file in sources {
        if !file.contents.contains("#^") {
            continue;
        }
        let lines = logical_lines(&file.contents);
        let refs: Vec<&str> = lines.to_vec();
        let fenced = fenced_lines(&refs, 0..refs.len());
        let unclosed_fence = has_unclosed_fence(&refs);
        let empty_counts: BTreeMap<String, usize> = BTreeMap::new();
        let id_counts = id_counts_by_path
            .get(&file.relative_path)
            .unwrap_or(&empty_counts);
        let tasks_by_line: BTreeMap<usize, &TaskLine> = file
            .tasks
            .iter()
            .map(|task| (task.line_index, task))
            .collect();
        // Once per file: comment spans and malformed owners.
        let comment_per_line = comment_spans_for_file(&refs, &fenced);
        bump(refs.len());
        let malformed_owners = malformed_owners_for_file(&refs, &fenced);
        bump(refs.len());
        // Filter to tasks that can own mentions; the set is already
        // restricted to written notes by the caller when applicable.
        for task in &file.tasks {
            if task.line_index >= refs.len()
                || fenced.contains(&task.line_index)
            {
                continue;
            }
            let source_line = refs[task.line_index];
            if is_proxy_task(source_line, task) {
                continue;
            }
            let malformed_links =
                links_children_of(&refs, &fenced, task.line_index)
                    .iter()
                    .any(|child| matches!(child.parsed, LinksLine::Malformed));
            let malformed_dependencies =
                malformed_owners.contains(&task.line_index);
            let duplicate_source_id =
                task.block_id.as_ref().is_some_and(|id| {
                    id_counts.get(id).copied().unwrap_or_default() > 1
                });
            let source_uncertain = unclosed_fence
                || duplicate_source_id
                || malformed_links
                || malformed_dependencies;

            let source_indent = leading_indentation_width(source_line);
            for line_index in task.line_index..refs.len() {
                if line_index != task.line_index
                    && !refs[line_index].trim().is_empty()
                    && leading_indentation_width(refs[line_index])
                        <= source_indent
                {
                    break;
                }
                bump(1);
                if fenced.contains(&line_index)
                    || is_blockquote_line(refs[line_index])
                {
                    continue;
                }
                let (owner, under_edge) =
                    owner_and_edge_ancestry(&refs, line_index, &tasks_by_line);
                if owner != Some(task.line_index) || under_edge {
                    continue;
                }

                let ignored = ignored_spans(
                    refs[line_index],
                    comment_per_line
                        .get(line_index)
                        .cloned()
                        .unwrap_or_default(),
                    dataview_field_spans(refs[line_index]),
                );
                for span in block_link_spans(refs[line_index]) {
                    if ignored.iter().any(|range| {
                        span.token_start < range.end && span.end > range.start
                    }) {
                        continue;
                    }
                    let Some(target_path) = note_index
                        .resolve(Some(&file.relative_path), &span.target)
                    else {
                        continue;
                    };
                    if !files_by_path.contains_key(&target_path) {
                        continue;
                    }
                    let target_ids = id_counts_by_path
                        .get(&target_path)
                        .unwrap_or(&empty_counts);
                    let target_tasks = task_counts_by_path
                        .get(&target_path)
                        .unwrap_or(&empty_counts);
                    if target_ids.get(&span.block_id).copied().unwrap_or(0) != 1
                        || target_tasks
                            .get(&span.block_id)
                            .copied()
                            .unwrap_or(0)
                            != 1
                    {
                        continue;
                    }
                    if file.relative_path == target_path
                        && task.block_id.as_deref()
                            == Some(span.block_id.as_str())
                    {
                        continue;
                    }
                    let key = (
                        file.relative_path.clone(),
                        task.line_index,
                        target_path.clone(),
                        span.block_id.clone(),
                    );
                    pairs
                        .entry(key)
                        .and_modify(|pair| {
                            pair.occurrence_count += 1;
                            pair.source_uncertain |= source_uncertain;
                        })
                        .or_insert_with(|| MentionPair {
                            source_path: file.relative_path.clone(),
                            source_line: task.line_index,
                            source_block_id: task.block_id.clone(),
                            target_path,
                            target_block_id: span.block_id,
                            occurrence_count: 1,
                            source_uncertain,
                        });
                }
            }
        }
    }

    MentionScan {
        pairs: pairs.into_values().collect(),
    }
}

/// `%%` comment spans for every line in one forward pass.
///
/// Previously `comment_spans` rescanned `lines[0..=line_index]` for every
/// owned line, making the whole scan quadratic. This derives the same
/// per-line spans once per file.
fn comment_spans_for_file(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut per_line: Vec<Vec<std::ops::Range<usize>>> =
        vec![Vec::new(); lines.len()];
    let mut open = false;
    for (index, line) in lines.iter().enumerate() {
        if fenced.contains(&index) {
            if open {
                per_line[index].push(0..line.len());
            }
            continue;
        }
        let code = inline_code_spans(line);
        let mut cursor = 0;
        let mut start = open.then_some(0);
        while let Some(offset) = line[cursor..].find("%%") {
            let delimiter = cursor + offset;
            if code.iter().any(|range| {
                delimiter < range.end && delimiter + 2 > range.start
            }) {
                cursor = delimiter + 2;
                continue;
            }
            if open {
                let begin = start.unwrap_or(0);
                per_line[index].push(begin..delimiter + 2);
                open = false;
                start = None;
            } else {
                open = true;
                start = Some(delimiter);
            }
            cursor = delimiter + 2;
        }
        if open {
            per_line[index].push(start.unwrap_or(0)..line.len());
        }
    }
    per_line
}

/// Task lines owning a malformed Depends-On child, collected in one forward
/// pass with an indentation stack.
///
/// Previously `malformed_dependency_child` scanned to the end of the file
/// per task (`continue` on dedent instead of `break`), making the scan
/// quadratic. This visits each line once.
fn malformed_owners_for_file(
    lines: &[&str],
    fenced: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut owners = BTreeSet::new();
    // Indentation and list-item shape per line, computed once.
    let mut indents: Vec<usize> = Vec::with_capacity(lines.len());
    let mut is_item: Vec<bool> = Vec::with_capacity(lines.len());
    for line in lines {
        let indent = leading_indentation_width(line);
        indents.push(indent);
        let byte_indent = line
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        is_item.push(after_list_marker(line, byte_indent).is_some());
    }
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for index in 0..lines.len() {
        let indent = indents[index];
        while stack.last().is_some_and(|(_, top)| *top >= indent) {
            stack.pop();
        }
        let parent = stack.last().map(|(line, _)| *line);
        if !fenced.contains(&index)
            && !lines[index].trim().is_empty()
            && matches!(
                parse_dependency_line(lines[index]),
                DependencyLine::Malformed
            )
            && let Some(owner) = parent
            && let Some(owner_line) = lines.get(owner)
            && has_task_tag(owner_line)
        {
            owners.insert(owner);
        }
        if is_item[index] {
            stack.push((index, indent));
        }
    }
    owners
}

fn owner_and_edge_ancestry(
    lines: &[&str],
    line_index: usize,
    tasks_by_line: &BTreeMap<usize, &TaskLine>,
) -> (Option<usize>, bool) {
    let mut current = Some(line_index);
    let mut owner = None;
    let mut under_edge = false;
    while let Some(index) = current {
        let line = lines[index];
        under_edge |= is_edge_line(line);
        if tasks_by_line.contains_key(&index) {
            owner = Some(index);
            break;
        }
        current = nearest_parent_list_item(lines, index);
    }
    (owner, under_edge)
}

fn is_edge_line(line: &str) -> bool {
    is_managed_dependency_line(line)
        || is_relation_line(line)
        || is_subprojects_line(line)
}

fn is_proxy_task(line: &str, task: &TaskLine) -> bool {
    let indent = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let Some(marker_end) =
        super::super::task_status_hooks::after_list_marker(line, indent)
    else {
        return false;
    };
    let Some(close) = line[marker_end..].find(']') else {
        return false;
    };
    let body = line[marker_end + close + 1..].trim();
    let body = task
        .block_id
        .as_ref()
        .and_then(|id| body.strip_suffix(&format!("^{id}")))
        .unwrap_or(body)
        .trim();
    let body = strip_task_tags_and_fields(body);
    let spans = block_link_spans(&body);
    spans.len() == 1
        && spans[0].embedded
        && body[..spans[0].token_start].trim().is_empty()
        && body[spans[0].end..].trim().is_empty()
}

fn strip_task_tags_and_fields(text: &str) -> String {
    let mut ranges = dataview_field_spans(text);
    let mut index = 0;
    while index < text.len() {
        if text.as_bytes()[index] == b'#'
            && (index == 0
                || text[..index]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace))
        {
            let start = index;
            index += 1;
            while index < text.len()
                && !text[index..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace)
            {
                index += text[index..].chars().next().unwrap().len_utf8();
            }
            ranges.push(start..index);
            continue;
        }
        index += text[index..].chars().next().unwrap().len_utf8();
    }
    remove_ranges(text, ranges)
}

fn dataview_field_spans(line: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let open = bytes[index];
        if !matches!(open, b'[' | b'(')
            || (open == b'[' && index > 0 && bytes[index - 1] == b'[')
        {
            index += 1;
            continue;
        }
        let close = if open == b'[' { b']' } else { b')' };
        let Some(offset) =
            bytes[index + 1..].iter().position(|byte| *byte == close)
        else {
            index += 1;
            continue;
        };
        let end = index + 1 + offset + 1;
        if line[index + 1..end - 1].contains("::") {
            spans.push(index..end);
            index = end;
        } else {
            index += 1;
        }
    }
    spans
}

fn ignored_spans(
    _line: &str,
    comments: Vec<std::ops::Range<usize>>,
    fields: Vec<std::ops::Range<usize>>,
) -> Vec<std::ops::Range<usize>> {
    comments.into_iter().chain(fields).collect()
}

fn remove_ranges(
    text: &str,
    mut ranges: Vec<std::ops::Range<usize>>,
) -> String {
    ranges.sort_by_key(|range| range.start);
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for range in ranges {
        if range.start < cursor {
            continue;
        }
        output.push_str(&text[cursor..range.start]);
        cursor = range.end;
    }
    output.push_str(&text[cursor..]);
    output
}

fn is_blockquote_line(line: &str) -> bool {
    let mut rest = line.trim_start();
    loop {
        if rest.starts_with('>') {
            return true;
        }
        if rest.len() >= 2
            && matches!(rest.as_bytes()[0], b'-' | b'+' | b'*')
            && rest.as_bytes()[1].is_ascii_whitespace()
        {
            rest = rest[2..].trim_start();
            continue;
        }
        if rest.starts_with('[')
            && let Some(close) = rest.find(']')
            && rest[close + 1..].starts_with(char::is_whitespace)
        {
            rest = rest[close + 1..].trim_start();
            continue;
        }
        return false;
    }
}

pub(crate) fn has_unclosed_fence(lines: &[&str]) -> bool {
    let mut open = None;
    for line in lines {
        if let Some(marker) = open {
            if crate::native::markdown::closes_fence(line, marker) {
                open = None;
            }
        } else if let Some(marker) = crate::native::markdown::fence_marker(line)
        {
            open = Some(marker);
        }
    }
    open.is_some()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        path::PathBuf,
    };

    use serde_json::Value;

    use super::*;
    use crate::native::task_status_hooks::{
        parse_tasks, TaskStatusType, TasksSettings,
    };

    fn settings() -> TasksSettings {
        TasksSettings {
            global_filter: "#task".to_string(),
            gmail_folder: crate::native::gmail::config::DEFAULT_FOLDER
                .to_string(),
            done_statuses: BTreeSet::from(['x', 'X']),
            status_types: BTreeMap::from([
                (' ', TaskStatusType::Todo),
                ('x', TaskStatusType::Done),
            ]),
            status_definitions: Vec::new(),
            status_settings_error: None,
        }
    }

    fn fixture_files(notes: &Value) -> Vec<FileScan> {
        let settings = settings();
        notes
            .as_object()
            .expect("notes object")
            .iter()
            .map(|(path, contents)| {
                let contents = contents.as_str().expect("note contents");
                let relative_path = PathBuf::from(path);
                FileScan {
                    path: PathBuf::from("/vault").join(&relative_path),
                    relative_path,
                    contents: contents.to_string(),
                    tasks: parse_tasks(contents, &settings),
                }
            })
            .collect()
    }

    fn expected_source(source: &str, files: &[FileScan]) -> (PathBuf, usize) {
        if let Some((path, id)) = source.split_once("#^") {
            let path = PathBuf::from(path);
            let file = files
                .iter()
                .find(|file| file.relative_path == path)
                .expect("source note exists");
            let task = file
                .tasks
                .iter()
                .find(|task| task.block_id.as_deref() == Some(id))
                .expect("source task exists");
            (path, task.line_index)
        } else {
            let (path, line) = source.rsplit_once(':').expect("line source");
            (PathBuf::from(path), line.parse::<usize>().unwrap() - 1)
        }
    }

    static TASK_MENTION_VECTORS: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(|| {
            serde_json::from_str(include_str!(
                "../../../tests/fixtures/task_mentions/vectors.json"
            ))
            .expect("mention vectors parse")
        });

    #[test]
    fn mn_vectors_match_rust_occurrence_pairs() {
        for vector in TASK_MENTION_VECTORS["vectors"]
            .as_array()
            .expect("vectors array")
        {
            let files = fixture_files(&vector["notes"]);
            let index = NoteIndex::from_paths(
                files.iter().map(|file| file.relative_path.clone()),
            );
            let found = scan_mentions(&files, &index);
            let actual = found
                .pairs
                .iter()
                .map(|pair| {
                    (
                        pair.source_path.clone(),
                        pair.source_line,
                        pair.target_path.clone(),
                        pair.target_block_id.clone(),
                        pair.occurrence_count,
                    )
                })
                .collect::<BTreeSet<_>>();
            let expected = vector["occurrences"]
                .as_array()
                .expect("occurrences array")
                .iter()
                .map(|occurrence| {
                    let (source_path, source_line) = expected_source(
                        occurrence["source"].as_str().expect("source"),
                        &files,
                    );
                    let (target_path, target_id) = occurrence["target"]
                        .as_str()
                        .expect("target")
                        .split_once("#^")
                        .expect("target task identity");
                    (
                        source_path,
                        source_line,
                        PathBuf::from(target_path),
                        target_id.to_string(),
                        occurrence["count"].as_u64().unwrap() as usize,
                    )
                })
                .collect::<BTreeSet<_>>();
            assert_eq!(actual, expected, "{}", vector["id"]);
            for pair in &found.pairs {
                if vector["id"] == "MN23" {
                    assert!(pair.source_uncertain);
                }
            }
        }
    }

    fn scaling_files(task_count: usize) -> (Vec<FileScan>, NoteIndex) {
        let settings = settings();
        let mut contents = String::new();
        for i in 0..task_count {
            let next = (i + 1) % task_count;
            contents.push_str(&format!(
                "- [ ] #task Task {i} ^t{i}\n  - see [[#^t{next}]]\n  - %% note {i} %%\n"
            ));
        }
        let relative_path = PathBuf::from("note.md");
        let files = vec![FileScan {
            path: PathBuf::from("/vault/note.md"),
            relative_path: relative_path.clone(),
            contents: contents.clone(),
            tasks: parse_tasks(&contents, &settings),
        }];
        let index = NoteIndex::from_paths(
            files.iter().map(|f| f.relative_path.clone()),
        );
        (files, index)
    }

    #[test]
    fn mention_scan_scales_linearly_from_n_to_4n() {
        let (small_files, small_index) = scaling_files(20);
        let (large_files, large_index) = scaling_files(80);
        let mut small_work = 0;
        let small =
            scan_mentions_counted(&small_files, &small_index, &mut small_work);
        let mut large_work = 0;
        let large =
            scan_mentions_counted(&large_files, &large_index, &mut large_work);
        assert_eq!(small.pairs.len(), 20);
        assert_eq!(large.pairs.len(), 80);
        assert!(
            large_work < small_work * 6,
            "mention scan work must stay linear: small={small_work} large={large_work}"
        );
    }

    #[test]
    fn mention_label_is_not_an_authored_relation_label() {
        use crate::native::task_relations::{
            label::{normalize_relation_label, LabelError},
            parse::{parse_linked_from_line, parse_links_line},
            LinkedFromLine, LinksLine, RelationEntryKind, MENTION_LABEL,
        };

        let mention = "- 🪢 **LINKED FROM:** [[#^s]] (💬 mentions)";
        let LinkedFromLine::Accepted { entries, canonical } =
            parse_linked_from_line(mention)
        else {
            panic!("mention row should parse");
        };
        assert!(canonical);
        assert_eq!(entries[0].kind, RelationEntryKind::Mention);
        assert_eq!(entries[0].label, None);
        assert_eq!(entries[0].storage_label().as_deref(), Some(MENTION_LABEL));
        assert!(matches!(
            parse_linked_from_line(
                "- 🪢 **LINKED FROM:** [[#^s]] (💬 something else)"
            ),
            LinkedFromLine::Malformed
        ));
        assert!(matches!(
            parse_links_line("- 🪢 **LINKS:** 💬 mentions [[#^s]]"),
            LinksLine::Malformed
        ));
        assert_eq!(
            normalize_relation_label(" 💬   mentions:"),
            Err(LabelError::ReservedMention)
        );
    }
}
