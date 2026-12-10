//! Upkeep and integrity checks for settled book chapter projections.

use super::{
    facts::chain_order_indices,
    outline::{BookOutline, ChapterRole, OutlineEntry},
    plan,
};
use crate::native::{markdown, task_dependencies};

/// Refresh the bob-owned Chapters catalog from its immutable source outline.
/// Authored text outside the owned catalog span is preserved byte for byte.
pub(crate) fn project_chapters_catalog(
    body: &str,
    book_stem: &str,
    outline: &BookOutline,
) -> String {
    let rendered = plan::render_book_chapters_region(book_stem, outline);
    let lines = body.lines().collect::<Vec<_>>();
    let ranges = line_ranges(body);
    let line_ending = if body.contains("\r\n") { "\r\n" } else { "\n" };

    if let Some((start, end)) = plan::book_chapters_span(body)
        && let (Some((start_offset, _, _)), Some((_, _, full_end))) =
            (ranges.get(start), ranges.get(end))
    {
        let rendered = rendered.replace('\n', line_ending);
        let mut projected = String::with_capacity(
            body.len() + rendered.len().saturating_sub(full_end - start_offset),
        );
        projected.push_str(&body[..*start_offset]);
        projected.push_str(&rendered);
        projected.push_str(&body[*full_end..]);
        return projected;
    }

    // A missing or damaged owned region is restored before Highlights.
    // Same-name authored headings without Bob's callout signature remain
    // untouched because `book_chapters_span` does not claim them.
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let highlights = lines.iter().enumerate().find_map(|(index, line)| {
        if fenced.contains(&index) {
            return None;
        }
        matches!(markdown::atx_heading(line), Some((2, title)) if title.eq_ignore_ascii_case("highlights"))
            .then(|| ranges.get(index).map(|range| range.0))
            .flatten()
    });
    let insertion = highlights.unwrap_or(body.len());
    let rendered = rendered.replace('\n', line_ending);
    let mut projected = String::with_capacity(body.len() + rendered.len() + 4);
    projected.push_str(&body[..insertion]);
    if !projected.is_empty()
        && !projected.ends_with("\n\n")
        && !projected.ends_with("\r\n\r\n")
    {
        if projected.ends_with('\n') {
            projected.push_str(line_ending);
        } else {
            projected.push_str(line_ending);
            projected.push_str(line_ending);
        }
    }
    projected.push_str(&rendered);
    if insertion < body.len() {
        projected.push_str(line_ending);
        projected.push_str(&body[insertion..]);
    }
    projected
}

/// Project only chapter tasks that survived reconciliation. Source metadata
/// (part, length, and locator) applies only when both identity and title still
/// match; edited or source-absent tasks remain linked by their live IDs and
/// titles without importing stale source labels.
pub(crate) fn catalog_outline_for_project(
    source: &BookOutline,
    project: &str,
) -> BookOutline {
    let tasks = read_chapter_tasks(project);
    let fallback: Vec<String> = source
        .entries
        .iter()
        .filter(|entry| entry.role == ChapterRole::Chapter)
        .filter_map(|entry| entry.block_id.clone())
        .collect();
    let ordered = order_maintenance_tasks(tasks, Some(&fallback));
    let entries = ordered
        .into_iter()
        .filter_map(|task| {
            let block_id = task.block_id?;
            source
                .entries
                .iter()
                .find(|entry| {
                    entry.role == ChapterRole::Chapter
                        && entry.block_id.as_deref() == Some(block_id.as_str())
                        && chapter_task_title(entry) == task.title.as_str()
                })
                .cloned()
                .or_else(|| {
                    Some(OutlineEntry {
                        block_id: Some(block_id),
                        title: task.title.clone(),
                        display_title: task.title,
                        role: ChapterRole::Chapter,
                        level: 1,
                        part: None,
                        locator: None,
                        length: None,
                    })
                })
        })
        .collect();
    BookOutline {
        source: source.source,
        entries,
        confident: source.confident,
    }
}

fn chapter_task_title(entry: &OutlineEntry) -> String {
    let mut title = entry.display_title.clone();
    if let Some(length) = &entry.length {
        title
            .push_str(&format!(" · {}", super::outline::format_length(length)));
    }
    title
}

/// Describe chapter tasks that no longer match the stored outline or its
/// chapter-to-chapter Depends-On chain. Reading status is deliberately not
/// checked: skipped and completed chapters remain valid chain residents.
pub(crate) fn chapter_chain_issues(
    project: &str,
    outline: &BookOutline,
) -> Vec<String> {
    let expected = outline
        .entries
        .iter()
        .filter(|entry| entry.role == ChapterRole::Chapter)
        .filter_map(|entry| entry.block_id.as_deref())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let chapters = read_chapter_tasks(project);
    let mut issues = Vec::new();

    let mut actual_ids = Vec::with_capacity(chapters.len());
    for chapter in &chapters {
        match &chapter.block_id {
            Some(id) => actual_ids.push(id.clone()),
            None => issues.push(format!(
                "chapter task on line {} has no block ID",
                chapter.line + 1
            )),
        }
    }

    for id in &expected {
        let count = actual_ids.iter().filter(|actual| *actual == id).count();
        if count == 0 {
            issues.push(format!("missing chapter task ^{id}"));
        } else if count > 1 {
            issues.push(format!("chapter task ^{id} appears {count} times"));
        }
    }
    for id in &actual_ids {
        if !expected.contains(id) {
            issues.push(format!("unexpected chapter task ^{id}"));
        }
    }
    // A status-group move alone must not trigger "out of outline order":
    // compare chain order (Depends-On links from the head, then stored
    // chapters.json order, then file order), not file order.
    let chained_ids = chain_ordered_ids(&chapters, Some(&expected));
    if chained_ids.len() == expected.len() && chained_ids != expected {
        issues.push("chapter tasks are out of outline order".to_string());
    }

    let mut first_by_id = std::collections::BTreeMap::new();
    for chapter in &chapters {
        if let Some(id) = &chapter.block_id {
            first_by_id.entry(id.clone()).or_insert(chapter);
        }
    }
    for (index, id) in expected.iter().enumerate() {
        let Some(chapter) = first_by_id.get(id).copied() else {
            continue;
        };
        let want = index
            .checked_sub(1)
            .map(|previous| expected[previous].as_str());
        let got = &chapter.dependencies;
        let valid = match want {
            None => got.is_empty(),
            Some(previous) => {
                got.len() == 1 && got[0].as_deref() == Some(previous)
            }
        };
        if !valid {
            let expected_text = want.map_or_else(
                || "no prerequisite".to_string(),
                |previous| format!("Depends-On ^{previous}"),
            );
            issues.push(format!(
                "chapter ^{id} has a damaged Depends-On edge (expected {expected_text})"
            ));
        }
    }
    issues
}

#[derive(Debug, Clone)]
struct ChapterTask {
    line: usize,
    block_id: Option<String>,
    title: String,
    dependencies: Vec<Option<String>>,
}

/// Order maintenance tasks in Depends-On chain order (then stored
/// chapters.json order, then file order) via the shared helper, so the
/// catalog and doctor share one copy of the rule with `facts`.
fn order_maintenance_tasks(
    tasks: Vec<ChapterTask>,
    fallback: Option<&[String]>,
) -> Vec<ChapterTask> {
    // Tasks without ids are damage already reported; keep them in file
    // order at the end so they never disturb chain order.
    let mut with_ids: Vec<(usize, String, Vec<String>, ChapterTask)> =
        Vec::new();
    let mut without: Vec<ChapterTask> = Vec::new();
    for task in tasks {
        match &task.block_id {
            Some(id) => {
                let deps: Vec<String> = task
                    .dependencies
                    .iter()
                    .filter_map(|dep| dep.clone())
                    .collect();
                with_ids.push((0, id.clone(), deps, task));
            }
            None => without.push(task),
        }
    }
    for (position, entry) in with_ids.iter_mut().enumerate() {
        entry.0 = position;
    }
    let ids: Vec<String> =
        with_ids.iter().map(|(_, id, _, _)| id.clone()).collect();
    let depends: Vec<Vec<String>> = with_ids
        .iter()
        .map(|(_, _, deps, _)| deps.clone())
        .collect();
    let ordered = chain_order_indices(&ids, &depends, fallback);
    let mut out: Vec<ChapterTask> = ordered
        .into_iter()
        .filter_map(|index| {
            with_ids.get(index).map(|(_, _, _, task)| task.clone())
        })
        .collect();
    out.extend(without);
    out
}

/// Chain-ordered block ids for doctor comparison: file-order ids walked
/// through the Depends-On chain, with unreached chapters in stored order.
fn chain_ordered_ids(
    tasks: &[ChapterTask],
    fallback: Option<&[String]>,
) -> Vec<String> {
    let ids: Vec<String> = tasks
        .iter()
        .filter_map(|task| task.block_id.clone())
        .collect();
    // Map back to file positions for tasks that have ids; tasks without
    // ids are damage already reported and do not participate in ordering.
    let file_positions: Vec<usize> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| task.block_id.is_some())
        .map(|(index, _)| index)
        .collect();
    let depends: Vec<Vec<String>> = tasks
        .iter()
        .filter(|task| task.block_id.is_some())
        .map(|task| {
            task.dependencies
                .iter()
                .filter_map(|dep| dep.clone())
                .collect()
        })
        .collect();
    let ordered = chain_order_indices(&ids, &depends, fallback);
    ordered
        .into_iter()
        .filter_map(|position| {
            file_positions
                .get(position)
                .and_then(|file| tasks.get(*file))
                .and_then(|task| task.block_id.clone())
        })
        .collect()
}

fn read_chapter_tasks(project: &str) -> Vec<ChapterTask> {
    let lines = project.lines().collect::<Vec<_>>();
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let mut tasks = Vec::<ChapterTask>::new();
    let mut active_chapter = None;
    for (index, line) in lines.iter().enumerate() {
        if fenced.contains(&index) {
            continue;
        }
        if let Some((block_id, is_chapter)) = top_level_task(line) {
            if is_chapter {
                tasks.push(ChapterTask {
                    line: index,
                    block_id,
                    title: chapter_task_title_from_line(line),
                    dependencies: Vec::new(),
                });
                active_chapter = Some(tasks.len() - 1);
            } else {
                active_chapter = None;
            }
            continue;
        }
        if leading_columns(line) == 0 {
            active_chapter = None;
            continue;
        }
        let Some(owner) = active_chapter.and_then(|owner| tasks.get_mut(owner))
        else {
            continue;
        };
        let indentation = line
            .chars()
            .take_while(|character| matches!(character, ' ' | '\t'))
            .collect::<String>();
        if indentation != "\t" && indentation != "    " {
            continue;
        }
        if let task_dependencies::DependencyLine::Accepted { links, .. } =
            task_dependencies::parse::parse_dependency_line(line)
        {
            owner.dependencies.extend(links.into_iter().map(|link| {
                (link.target.trim().is_empty()).then_some(link.block_id)
            }));
        } else if task_dependencies::is_dependency_line(line) {
            owner.dependencies.push(None);
        }
    }
    tasks
}

fn chapter_task_title_from_line(line: &str) -> String {
    let stripped = crate::native::ref_tasks::strip_blockquote_prefix(line);
    let trimmed = stripped.trim_start();
    let title = trimmed
        .split_once("] ")
        .map(|(_, body)| body)
        .unwrap_or(trimmed);
    let mut end = title.len();
    for marker in [" #task", " #chapter", " #hide", " [", " ^", " #prj"] {
        if let Some(position) = title.find(marker) {
            end = end.min(position);
        }
    }
    title[..end].trim_end().to_string()
}

fn top_level_task(line: &str) -> Option<(Option<String>, bool)> {
    if leading_columns(line) != 0 {
        return None;
    }
    let rest = line
        .strip_prefix("- [")
        .or_else(|| line.strip_prefix("* ["))
        .or_else(|| line.strip_prefix("+ ["))?;
    let (mark, body) = rest.split_once("] ")?;
    if mark.chars().count() != 1 {
        return None;
    }
    let is_chapter = body.split_whitespace().any(|token| token == "#chapter");
    if !is_chapter {
        return Some((None, false));
    }
    let block_id = body
        .split_whitespace()
        .next_back()
        .and_then(|token| token.strip_prefix('^'))
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        .map(str::to_string);
    Some((block_id, true))
}

fn leading_columns(line: &str) -> usize {
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .count()
}

/// `(line start, content end, full end)` offsets, preserving each line's
/// exact CRLF/LF ending for projection edits.
fn line_ranges(text: &str) -> Vec<(usize, usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for segment in text.split_inclusive('\n') {
        let full_end = start + segment.len();
        let content_end = if segment.ends_with("\r\n") {
            full_end - 2
        } else if segment.ends_with('\n') {
            full_end - 1
        } else {
            full_end
        };
        ranges.push((start, content_end, full_end));
        start = full_end;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::{
        BookOutline, ChapterRole, OutlineEntry, OutlineSource,
    };

    fn outline(ids: &[&str]) -> BookOutline {
        BookOutline::new(
            OutlineSource::Authored,
            ids.iter()
                .enumerate()
                .map(|(index, id)| OutlineEntry {
                    block_id: Some((*id).to_string()),
                    title: format!("Chapter {}", index + 1),
                    display_title: format!("Chapter {}", index + 1),
                    role: ChapterRole::Chapter,
                    level: 1,
                    part: None,
                    locator: None,
                    length: None,
                })
                .collect(),
        )
    }

    #[test]
    fn catalog_projection_repairs_and_preserves_authored_prose() {
        let outline = outline(&["ch-01", "ch-02"]);
        let body = "# Book\n\n![[book_book#^prj]]\n\n## Chapters\n\n> [!chapters]+ Chapters\n> old catalog\n\nMy prose.\n\n## Highlights\n\n<!-- highlights:begin -->\n<!-- highlights:end -->\n";
        let projected = project_chapters_catalog(body, "book", &outline);
        assert!(projected.contains("> - [[book#^ch-01|Chapter 1]]"));
        assert!(projected.contains("> - [[book#^ch-02|Chapter 2]]"));
        assert!(projected.contains("My prose."));
        assert_eq!(
            project_chapters_catalog(&projected, "book", &outline),
            projected
        );
    }

    #[test]
    fn protected_catalog_keeps_surviving_tasks_and_matching_metadata() {
        let mut source = outline(&["ch-01", "ch-02", "ch-03"]);
        source.entries[1].length =
            Some(super::super::outline::Length::Minutes { value: 20 });
        let project = concat!(
            "- [x] My Custom Title #task #chapter ^ch-01\n",
            "- [ ] Chapter 2 · 20 min #task #chapter ^ch-02\n",
        );

        let catalog = catalog_outline_for_project(&source, project);
        assert_eq!(catalog.entries.len(), 2);
        assert_eq!(catalog.entries[0].block_id.as_deref(), Some("ch-01"));
        assert_eq!(catalog.entries[0].display_title, "My Custom Title");
        assert_eq!(catalog.entries[0].length, None);
        assert_eq!(catalog.entries[1].block_id.as_deref(), Some("ch-02"));
        assert_eq!(catalog.entries[1].display_title, "Chapter 2");
        assert_eq!(
            catalog.entries[1].length,
            Some(super::super::outline::Length::Minutes { value: 20 })
        );

        let region = plan::render_book_chapters_region("book", &catalog);
        assert!(region.contains("[[book#^ch-01|My Custom Title]]"));
        assert!(region.contains("[[book#^ch-02|Chapter 2 · 20 min]]"));
        assert!(!region.contains("ch-03"));
    }

    #[test]
    fn catalog_projection_inserts_missing_region_before_highlights() {
        let outline = outline(&["ch-01"]);
        let body = "# Book\n\n![[book_book#^prj]]\n\n## Highlights\n";
        let projected = project_chapters_catalog(body, "book", &outline);
        assert!(
            projected.find("## Chapters").unwrap()
                < projected.find("## Highlights").unwrap()
        );
        assert!(
            projected.contains("> - [[book#^ch-01|Chapter 1]]\n\n## Highlights\n"),
            "catalog projection should leave one blank line before Highlights:\n{projected}"
        );
        assert_eq!(
            project_chapters_catalog(&projected, "book", &outline),
            projected
        );
    }

    #[test]
    fn doctor_finds_missing_and_damaged_chain_edges() {
        let outline = outline(&["ch-01", "ch-02"]);
        let project = "- [/] #task #prj #ref [[book]] ^prj\n\n## Tasks\n\n- [x] Chapter 1 #task #chapter ^ch-01\n- [ ] Chapter 2 #task #chapter ^ch-02\n\t- ⛓️ **DEPENDS ON:** [[#^ch-wrong]]\n";
        let issues = chapter_chain_issues(project, &outline);
        assert!(issues.iter().any(|issue| issue.contains("^ch-02")));
    }

    #[test]
    fn doctor_accepts_completed_and_skipped_chapters_in_a_valid_chain() {
        let outline = outline(&["ch-01", "ch-02"]);
        let project = "- [/] #task #prj #ref [[book]] ^prj\n\n## Tasks\n\n- [x] Chapter 1 #task #chapter ^ch-01\n\t- 🧱 **BLOCKS:** [[#^ch-02]]\n- [-] Chapter 2 #task #chapter ^ch-02\n\t- ⛓️ **DEPENDS ON:** [[#^ch-01]]\n";
        assert!(chapter_chain_issues(project, &outline).is_empty());
    }

    #[test]
    fn catalog_and_doctor_use_chain_order_not_file_order() {
        let outline = outline(&["ch-01", "ch-02", "ch-03"]);
        // File order has the closed chapter last (status-group move), but
        // the Depends-On chain keeps outline order.
        let project = concat!(
            "- [ ] #task #prj #ref [[book]] ^prj\n\n## Tasks\n\n",
            "- [ ] Chapter 2 #task #chapter ^ch-02\n",
            "\t- ⛓️ **DEPENDS ON:** [[#^ch-01]]\n",
            "- [?] Chapter 3 #task #chapter ^ch-03\n",
            "\t- ⛓️ **DEPENDS ON:** [[#^ch-02]]\n",
            "### Done & Canceled\n\n",
            "- [x] Chapter 1 #task #chapter ^ch-01\n",
        );
        let catalog = catalog_outline_for_project(&outline, project);
        let ids: Vec<&str> = catalog
            .entries
            .iter()
            .filter_map(|entry| entry.block_id.as_deref())
            .collect();
        assert_eq!(ids, vec!["ch-01", "ch-02", "ch-03"]);
        assert!(chapter_chain_issues(project, &outline).is_empty());
    }
}
