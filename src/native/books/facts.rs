//! Chapter-derived reading state for book projects (phase `state`).
//!
//! A book is a `book_<id>.md` project note whose `^prj` carries `#ref`
//! with a first wikilink resolving to a `books` reference, plus `#chapter`
//! resident tasks chained chapter-to-chapter with Depends-On lines. This
//! module reads that shape once for every Rust reader that needs it: the
//! reference index (reading state and additive `book` JSON), `bob ref
//! today` (current-chapter targeting), and Highlights sync (frontmatter
//! `status:` convergence).
//!
//! Chain order follows each chapter's Depends-On `[[#^id]]` targets; the
//! caller passes the `chapters.json` story order as the fallback for
//! chapters the chain does not place (damaged edges are the `catalog`
//! phase's doctor work, not silent reorders here).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::native::note_tasks;
use crate::native::task_dependencies::parse as dep_parse;

use super::outline::BookOutline;
use super::store::read_chapters_store;

/// Everything one reader needs for a settled book: the chapter facts
/// plus the stored outline for locator fallback order and row locators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookBundle {
    pub facts: BookFacts,
    pub outline: Option<BookOutline>,
}

/// Load the bundle for a `books` reference: the project note must hold
/// the claiming `^prj`, or this is not a settled book (`None`). The
/// stored outline is best-effort: a missing or damaged `chapters.json`
/// still yields facts, with file order behind the Depends-On chain.
pub(crate) fn load_book_bundle(
    bob_dir: &Path,
    project_rel: &str,
    ref_stem: &str,
    chapters_pointer: Option<&str>,
) -> Option<BookBundle> {
    let outline = chapters_pointer.and_then(|pointer| {
        read_chapters_store(bob_dir, ref_stem, pointer).ok()
    });
    let order: Option<Vec<String>> = outline.as_ref().map(|outline| {
        outline
            .entries
            .iter()
            .filter_map(|entry| entry.block_id.clone())
            .collect()
    });
    let facts =
        load_book_facts(bob_dir, project_rel, ref_stem, order.as_deref())?;
    Some(BookBundle { facts, outline })
}

/// One `#chapter` task in chain order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChapterFact {
    /// Block id without the caret (`ch-01`, `ch-intro`).
    pub block_id: String,
    /// Display title: the task text before its tags.
    pub title: String,
    /// The checkbox mark on disk.
    pub mark: char,
    /// The vault display name from the note's task settings.
    pub status_name: String,
    /// Same-note prerequisite block ids from the Depends-On child.
    pub depends_on: Vec<String>,
}

/// A settled book project: its reading-task owner plus its chapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookFacts {
    /// Vault-relative project path (`book_<id>.md`).
    pub project: String,
    /// The `^prj` checkbox mark: the book's only reading task.
    pub prj_mark: char,
    /// Chapters in reading order (chain first, fallback order after).
    pub chapters: Vec<ChapterFact>,
}

/// Chapter-derived status: the effective reference status, its reading
/// state, and the evidence string (`book_chapters:<read>/<total>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookDerived {
    pub status: &'static str,
    pub reading_state: &'static str,
    pub source: String,
}

/// Load a book project: `None` when `project_rel` is not a book project
/// for `ref_stem` (no `^prj` carrying `#ref` whose first wikilink names
/// the reference, or the note cannot be read or scanned).
///
/// `fallback_order` is the `chapters.json` story order (block ids); it
/// places chapters the Depends-On chain does not reach.
pub(crate) fn load_book_facts(
    bob_dir: &Path,
    project_rel: &str,
    ref_stem: &str,
    fallback_order: Option<&[String]>,
) -> Option<BookFacts> {
    let contents = std::fs::read_to_string(bob_dir.join(project_rel)).ok()?;
    load_book_facts_from_contents(
        bob_dir,
        project_rel,
        &contents,
        ref_stem,
        fallback_order,
    )
}

/// Load a book project from in-memory contents (a planned postimage that
/// is not yet written): the same chain-order and owner-claim rules as
/// the file reader, so overwrite planning derives the status its write
/// would converge to.
pub(crate) fn load_book_facts_from_contents(
    bob_dir: &Path,
    project_rel: &str,
    contents: &str,
    ref_stem: &str,
    fallback_order: Option<&[String]>,
) -> Option<BookFacts> {
    let contents = contents.to_string();
    let settings = note_tasks::read_settings(bob_dir);
    let scan = note_tasks::scan(&contents, &settings);
    let lines: Vec<&str> = contents.lines().collect();
    let prj = scan.tasks().iter().find(|task| {
        task.block_id.as_deref() == Some("prj")
            && prj_claims_ref(&lines, task.line_index, ref_stem)
    })?;
    let prj_mark = prj.status_symbol;
    let mut chapters: Vec<ChapterFact> = scan
        .tasks()
        .iter()
        .filter(|task| {
            task.block_id.as_deref() != Some("prj")
                && task
                    .description
                    .split_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("#chapter"))
        })
        .filter_map(|task| {
            Some(ChapterFact {
                block_id: task.block_id.clone()?,
                title: chapter_title(&task.description),
                mark: task.status_symbol,
                status_name: task.status_name.clone(),
                depends_on: chapter_prereqs(&lines, task.line_index),
            })
        })
        .collect();
    order_chapters(&mut chapters, fallback_order);
    Some(BookFacts {
        project: project_rel.to_string(),
        prj_mark,
        chapters,
    })
}

/// Whether the `^prj` task line carries `#ref` with a first wikilink
/// naming `ref_stem` (the book invariant: the owner resolves to this
/// reference, so an area's own `^prj` never qualifies).
fn prj_claims_ref(lines: &[&str], line_index: usize, ref_stem: &str) -> bool {
    let line = lines.get(line_index).copied().unwrap_or("");
    if !line
        .split_whitespace()
        .any(|token| token == "#ref" || token.eq_ignore_ascii_case("#ref"))
    {
        return false;
    }
    first_wikilink_target(line)
        .is_some_and(|target| wikilink_names_stem(&target, ref_stem))
}

/// Whether a wikilink target names the reference stem: a bare stem as
/// births write it, or a vault path (`ref/books/<stem>`, with or without
/// `.md`) as a promoted classic reading task keeps it.
fn wikilink_names_stem(target: &str, ref_stem: &str) -> bool {
    let normalized = target.replace('\\', "/");
    let last = normalized.rsplit('/').next().unwrap_or(&normalized);
    let stem = last
        .strip_suffix(".md")
        .or_else(|| last.strip_suffix(".MD"))
        .unwrap_or(last);
    stem.eq_ignore_ascii_case(ref_stem)
}

/// The target stem of the first `[[link]]` on a line: before any `|`
/// alias and `#` anchor, trimmed.
fn first_wikilink_target(line: &str) -> Option<String> {
    let open = line.find("[[")?;
    let rest = &line[open + 2..];
    let close = rest.find("]]")?;
    let inside = rest[..close].split('|').next().unwrap_or("");
    let target = inside.split('#').next().unwrap_or("").trim();
    (!target.is_empty()).then(|| target.to_string())
}

/// Display title: the task text before its `#chapter` tag.
fn chapter_title(description: &str) -> String {
    let lowered = description.to_ascii_lowercase();
    if let Some(index) = lowered.find("#chapter") {
        let (head, _) = description.split_at(index);
        let trimmed = head.trim_end();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    description.to_string()
}

/// Same-note prerequisite block ids from the chapter's Depends-On child
/// lines. Only direct children parse; struck links are waived.
fn chapter_prereqs(lines: &[&str], task_line: usize) -> Vec<String> {
    let task_indent = indent_len(lines.get(task_line).copied().unwrap_or(""));
    let mut child_indent = None;
    let mut prereqs = Vec::new();
    for line in lines.iter().skip(task_line + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let indent = indent_len(line);
        if indent <= task_indent {
            break;
        }
        match child_indent {
            None => child_indent = Some(indent),
            Some(level) if indent != level => continue,
            _ => {}
        }
        if let dep_parse::DependencyLine::Accepted { links, .. } =
            dep_parse::parse_dependency_line(line)
        {
            for link in links {
                if link.target.is_empty()
                    && !link.struck
                    && !prereqs.contains(&link.block_id)
                {
                    prereqs.push(link.block_id);
                }
            }
        }
    }
    prereqs
}

fn indent_len(line: &str) -> usize {
    line.find(|character: char| !character.is_whitespace())
        .unwrap_or(line.len())
}

/// Chain order: walk from the head (no in-book prerequisites), then
/// place unreached chapters in fallback order, then file order. With no
/// in-book edges at all (every Depends-On line gone), the whole order is
/// the fallback, then file order.
fn order_chapters(
    chapters: &mut Vec<ChapterFact>,
    fallback_order: Option<&[String]>,
) {
    let ids: Vec<String> = chapters
        .iter()
        .map(|chapter| chapter.block_id.clone())
        .collect();
    let depends: Vec<Vec<String>> = chapters
        .iter()
        .map(|chapter| chapter.depends_on.clone())
        .collect();
    let ordered = chain_order_indices(&ids, &depends, fallback_order);
    let take: Vec<ChapterFact> = ordered
        .into_iter()
        .map(|index| chapters[index].clone())
        .collect();
    *chapters = take;
}

/// Shared chain-order helper for every book reader: walk from the head
/// (no in-book prerequisites), then place unreached chapters in fallback
/// order, then file order. With no in-book edges at all the whole order
/// is the fallback, then file order. Returns file indices in chain order.
pub(crate) fn chain_order_indices(
    block_ids: &[String],
    depends: &[Vec<String>],
    fallback_order: Option<&[String]>,
) -> Vec<usize> {
    let ids: BTreeSet<&str> = block_ids.iter().map(String::as_str).collect();
    let edged = depends.iter().any(|prereqs| {
        prereqs.iter().any(|prereq| ids.contains(prereq.as_str()))
    });
    if !edged {
        let mut indices: Vec<usize> = (0..block_ids.len()).collect();
        if let Some(order) = fallback_order {
            indices.sort_by_key(|index| {
                order
                    .iter()
                    .position(|id| id == &block_ids[*index])
                    .unwrap_or(usize::MAX)
            });
        }
        return indices;
    }
    let mut ordered: Vec<usize> = Vec::with_capacity(block_ids.len());
    let mut placed: BTreeSet<usize> = BTreeSet::new();
    // Heads in file order; a healthy chain has exactly one.
    let heads: Vec<usize> = block_ids
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            depends[*index]
                .iter()
                .all(|prereq| !ids.contains(prereq.as_str()))
        })
        .map(|(index, _)| index)
        .collect();
    for head in heads {
        let mut current = Some(head);
        while let Some(index) = current {
            if !placed.insert(index) {
                break;
            }
            ordered.push(index);
            let id = block_ids[index].as_str();
            current = block_ids
                .iter()
                .enumerate()
                .find(|(next, _)| {
                    !placed.contains(next)
                        && depends[*next].iter().any(|dep| dep == id)
                })
                .map(|(next, _)| next);
        }
    }
    // Unreached chapters (damaged edges): fallback order, then file order.
    let mut rest: Vec<usize> = (0..block_ids.len())
        .filter(|index| !placed.contains(index))
        .collect();
    if let Some(order) = fallback_order {
        rest.sort_by_key(|index| {
            order
                .iter()
                .position(|id| id == &block_ids[*index])
                .unwrap_or(usize::MAX)
        });
    }
    ordered.extend(rest);
    ordered
}

/// Whether a prerequisite counts as satisfied for chain reading: done
/// or canceled (a skipped chapter never returns, so the next chapter
/// stays readable). Missing prerequisites are damage: unsatisfied.
fn prereq_satisfied(marks: &BTreeMap<&str, char>, prereq: &str) -> bool {
    matches!(marks.get(prereq), Some('x' | 'X' | '-'))
}

/// The chapter `bob ref today` targets: In Progress or Next first, else
/// the first open unblocked chapter in chain order. A Blocked chapter
/// whose prerequisites are all satisfied counts: close recovery flips
/// it Ready, but a stale mark must never strand the only readable
/// chapter (capture drops the chain when it plans one). `None` when no
/// open chapter can proceed (all done, all skipped, or fully blocked).
pub(crate) fn current_chapter(facts: &BookFacts) -> Option<&ChapterFact> {
    let marks: BTreeMap<&str, char> = facts
        .chapters
        .iter()
        .map(|chapter| (chapter.block_id.as_str(), chapter.mark))
        .collect();
    if let Some(chapter) = facts
        .chapters
        .iter()
        .find(|chapter| matches!(chapter.mark, '/' | '*'))
    {
        return Some(chapter);
    }
    facts.chapters.iter().find(|chapter| {
        matches!(chapter.mark, ' ' | '?')
            && chapter
                .depends_on
                .iter()
                .all(|prereq| prereq_satisfied(&marks, prereq))
    })
}

/// The first unmet prerequisite blocking the book: the earliest open
/// chapter (in chain order) with an unsatisfied Depends-On target, and
/// that target's chapter when it exists. `None` when nothing blocks.
pub(crate) fn blocking_prereq(facts: &BookFacts) -> Option<&ChapterFact> {
    let marks: BTreeMap<&str, char> = facts
        .chapters
        .iter()
        .map(|chapter| (chapter.block_id.as_str(), chapter.mark))
        .collect();
    let by_id: BTreeMap<&str, &ChapterFact> = facts
        .chapters
        .iter()
        .map(|chapter| (chapter.block_id.as_str(), chapter))
        .collect();
    facts
        .chapters
        .iter()
        .filter(|chapter| matches!(chapter.mark, ' ' | '*' | '/' | '?'))
        .find_map(|chapter| {
            chapter
                .depends_on
                .iter()
                .find(|prereq| !prereq_satisfied(&marks, prereq))
                .map(|prereq| {
                    by_id.get(prereq.as_str()).copied().unwrap_or(chapter)
                })
        })
}

/// Derive the effective reference status from the book: explicit finish
/// wins (`^prj` done or canceled), then any chapter progress, then the
/// current chapter's lane, then the `^prj` lane. A Blocked `^prj` defers
/// (status-neutral overlay), a zero-chapter book with an open `^prj`
/// defers to the stored status, and a fully blocked book with an open
/// `^prj` defers too — there is no chapter signal to report.
pub(crate) fn derive_book_status(facts: &BookFacts) -> Option<BookDerived> {
    let total = facts.chapters.len();
    let read = facts
        .chapters
        .iter()
        .filter(|chapter| matches!(chapter.mark, 'x' | 'X'))
        .count();
    let source = format!("book_chapters:{read}/{total}");
    let derived = |status: &'static str, reading_state: &'static str| {
        Some(BookDerived {
            status,
            reading_state,
            source: source.clone(),
        })
    };
    if matches!(facts.prj_mark, 'x' | 'X') {
        return derived("read", "finished");
    }
    if facts.prj_mark == '-' {
        return derived("abandoned", "dropped");
    }
    if facts
        .chapters
        .iter()
        .any(|chapter| matches!(chapter.mark, 'x' | 'X' | '/'))
    {
        return derived("wip", "started");
    }
    if facts.prj_mark == '/' {
        return derived("wip", "started");
    }
    let current = current_chapter(facts);
    if current.is_some_and(|chapter| chapter.mark == '*')
        || facts.prj_mark == '*'
    {
        return derived("next", "queued");
    }
    if facts.prj_mark == '?' {
        return None;
    }
    if facts.prj_mark == ' ' && (current.is_some() || total == 0) {
        // A zero-chapter book with an open owner defers: nothing read
        // yet and no chapter to report.
        if total == 0 {
            return None;
        }
        return derived("ready", "queued");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const REF_STEM: &str = "ideas";

    fn vault(contents: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let temp = tempfile::tempdir().expect("book facts test vault");
        let vault = temp.path().join("vault");
        std::fs::create_dir_all(&vault).expect("vault dir");
        std::fs::write(vault.join("book_ideas.md"), contents)
            .expect("project note");
        (temp, vault)
    }

    fn project(mark: char, chapters: &[(&str, char, Option<&str>)]) -> String {
        let mut out = String::from(
            "---\nparent: \"[[obsidian]]\"\ntype: \"[[project]]\"\nstatus: wip\n---\n\n",
        );
        out.push_str(&format!(
            "- [{mark}] #task #prj #ref [[ideas]] ^prj\n\n## Tasks\n"
        ));
        for (id, chapter_mark, depends) in chapters {
            out.push_str(&format!(
                "\n- [{chapter_mark}] Chapter {id} #task #chapter ^{id}\n"
            ));
            if let Some(prev) = depends {
                out.push_str(&format!("\t- ⛓️ **DEPENDS ON:** [[#^{prev}]]\n"));
            }
        }
        out
    }

    fn load(vault: &std::path::Path, contents: &str) -> Option<BookFacts> {
        std::fs::write(vault.join("book_ideas.md"), contents)
            .expect("rewrite project");
        load_book_facts(vault, "book_ideas.md", REF_STEM, None)
    }

    #[test]
    fn chain_order_follows_depends_on() {
        let (_temp, vault) = vault(&project(
            ' ',
            &[
                ("ch-01", 'x', None),
                ("ch-02", ' ', Some("ch-01")),
                ("ch-03", '?', Some("ch-02")),
            ],
        ));
        let facts = load_book_facts(&vault, "book_ideas.md", REF_STEM, None)
            .expect("book facts");
        assert_eq!(facts.prj_mark, ' ');
        let ids: Vec<&str> = facts
            .chapters
            .iter()
            .map(|chapter| chapter.block_id.as_str())
            .collect();
        assert_eq!(ids, vec!["ch-01", "ch-02", "ch-03"]);
    }

    #[test]
    fn file_order_is_kept_without_edges_and_fallback_places_the_rest() {
        let (_temp, vault) = vault(&project(' ', &[]));
        let contents = concat!(
            "---\nparent: \"[[obsidian]]\"\n---\n\n",
            "- [ ] #task #prj #ref [[ideas]] ^prj\n\n## Tasks\n",
            "\n- [ ] Second #task #chapter ^ch-02\n",
            "\n- [ ] First #task #chapter ^ch-01\n",
        );
        let facts = load(&vault, contents).expect("book facts");
        let ids: Vec<&str> = facts
            .chapters
            .iter()
            .map(|chapter| chapter.block_id.as_str())
            .collect();
        assert_eq!(ids, vec!["ch-02", "ch-01"]);
        let order = vec![
            "ch-01".to_string(),
            "ch-02".to_string(),
            "ch-03".to_string(),
        ];
        let facts =
            load_book_facts(&vault, "book_ideas.md", REF_STEM, Some(&order))
                .expect("book facts");
        let ids: Vec<&str> = facts
            .chapters
            .iter()
            .map(|chapter| chapter.block_id.as_str())
            .collect();
        assert_eq!(ids, vec!["ch-01", "ch-02"]);
    }

    #[test]
    fn wrong_ref_link_is_not_a_book() {
        let (_temp, vault) = vault(&project(' ', &[("ch-01", ' ', None)]));
        let facts = load_book_facts(&vault, "book_ideas.md", "other", None);
        assert!(facts.is_none(), "another ref's project is not this book");
    }

    #[test]
    fn promoted_path_link_still_claims_the_book() {
        // `-f overwrite` promotion keeps the classic reading task's
        // vault-path link (`[[ref/books/<stem>|Title]]`) on the `^prj`.
        let classic = project(' ', &[("ch-01", ' ', None)])
            .replace("[[ideas]]", "Read [[ref/books/ideas|Ideas]]!");
        let (_temp, vault) = vault(&classic);
        let facts = load_book_facts(&vault, "book_ideas.md", REF_STEM, None)
            .expect("a promoted ^prj with a path link is still the book");
        assert_eq!(facts.chapters.len(), 1);
        let suffixed =
            classic.replace("ref/books/ideas|", "ref/books/ideas.md|");
        assert!(
            load(&vault, &suffixed).is_some(),
            ".md suffix names the stem"
        );
        let other = classic.replace("ref/books/ideas|", "ref/books/ideas_2|");
        assert!(
            load(&vault, &other).is_none(),
            "a sibling stem is another book"
        );
    }

    #[test]
    fn missing_prj_is_not_a_book() {
        let (_temp, vault) = vault(&project(' ', &[("ch-01", ' ', None)]));
        let contents = concat!(
            "---\nparent: \"[[obsidian]]\"\n---\n\n",
            "- [ ] Chapter ch-01 #task #chapter ^ch-01\n",
        );
        assert!(load(&vault, contents).is_none());
    }

    #[test]
    fn current_prefers_in_progress_then_next_then_first_open() {
        let (_temp, vault) = vault(&project(' ', &[]));
        let contents = project(
            ' ',
            &[
                ("ch-01", 'x', None),
                ("ch-02", '?', Some("ch-01")),
                ("ch-03", '?', Some("ch-02")),
            ],
        );
        // ch-02 is Blocked by mark but its prerequisite is done: readable.
        let facts = load(&vault, &contents).expect("book facts");
        assert_eq!(
            current_chapter(&facts).map(|chapter| chapter.block_id.as_str()),
            Some("ch-02")
        );
        let contents = project(
            ' ',
            &[
                ("ch-01", 'x', None),
                ("ch-02", '*', Some("ch-01")),
                ("ch-03", '/', Some("ch-02")),
            ],
        );
        let facts = load(&vault, &contents).expect("book facts");
        assert_eq!(
            current_chapter(&facts).map(|chapter| chapter.block_id.as_str()),
            Some("ch-02"),
            "first in chain order wins among In Progress and Next"
        );
    }

    #[test]
    fn canceled_prerequisite_unblocks_the_next_chapter() {
        let (_temp, vault) = vault(&project(' ', &[]));
        let contents = project(
            ' ',
            &[("ch-01", '-', None), ("ch-02", '?', Some("ch-01"))],
        );
        let facts = load(&vault, &contents).expect("book facts");
        assert_eq!(
            current_chapter(&facts).map(|chapter| chapter.block_id.as_str()),
            Some("ch-02")
        );
    }

    #[test]
    fn fully_blocked_names_the_blocker() {
        let (_temp, vault) = vault(&project(' ', &[]));
        // ch-02 depends on a chapter that is not in the project: damage.
        let contents = concat!(
            "---\nparent: \"[[obsidian]]\"\n---\n\n",
            "- [ ] #task #prj #ref [[ideas]] ^prj\n\n## Tasks\n",
            "\n- [ ] Gone #task #chapter ^ch-09\n",
            "\t- ⛓️ **DEPENDS ON:** [[#^ch-00]]\n",
        );
        let facts = load(&vault, contents).expect("book facts");
        assert!(current_chapter(&facts).is_none());
        let blocker = blocking_prereq(&facts).expect("blocker");
        assert_eq!(blocker.block_id, "ch-09");
    }

    #[test]
    fn derivation_covers_every_branch() {
        let (_temp, vault) = vault(&project(' ', &[]));
        let derive = |contents: &str| {
            let facts = load(&vault, contents).expect("book facts");
            derive_book_status(&facts).map(|derived| {
                (derived.status, derived.reading_state, derived.source)
            })
        };
        let done = project(
            'x',
            &[("ch-01", 'x', None), ("ch-02", ' ', Some("ch-01"))],
        );
        assert_eq!(
            derive(&done),
            Some(("read", "finished", "book_chapters:1/2".to_string()))
        );
        let canceled = project('-', &[("ch-01", ' ', None)]);
        assert_eq!(
            derive(&canceled),
            Some(("abandoned", "dropped", "book_chapters:0/1".to_string()))
        );
        let wip = project(
            ' ',
            &[("ch-01", 'x', None), ("ch-02", ' ', Some("ch-01"))],
        );
        assert_eq!(
            derive(&wip),
            Some(("wip", "started", "book_chapters:1/2".to_string()))
        );
        let next = project(
            '*',
            &[("ch-01", ' ', None), ("ch-02", '?', Some("ch-01"))],
        );
        assert_eq!(
            derive(&next),
            Some(("next", "queued", "book_chapters:0/2".to_string()))
        );
        let fresh_next_chapter = project(
            ' ',
            &[("ch-01", '*', None), ("ch-02", '?', Some("ch-01"))],
        );
        assert_eq!(
            derive(&fresh_next_chapter),
            Some(("next", "queued", "book_chapters:0/2".to_string()))
        );
        let ready = project(
            ' ',
            &[("ch-01", ' ', None), ("ch-02", '?', Some("ch-01"))],
        );
        assert_eq!(
            derive(&ready),
            Some(("ready", "queued", "book_chapters:0/2".to_string()))
        );
        let blocked_owner = project(
            '?',
            &[("ch-01", '?', None), ("ch-02", '?', Some("ch-01"))],
        );
        assert_eq!(derive(&blocked_owner), None, "Blocked owner defers");
    }

    #[test]
    fn empty_book_defers_and_finished_book_reads() {
        let (_temp, vault) = vault(&project(' ', &[]));
        let facts = load(&vault, &project(' ', &[])).expect("book facts");
        assert!(facts.chapters.is_empty());
        assert_eq!(derive_book_status(&facts), None);
        let done = project('x', &[]);
        let facts = load(&vault, &done).expect("book facts");
        assert_eq!(
            derive_book_status(&facts).map(|derived| derived.status),
            Some("read")
        );
    }
}
