//! Batch-level clip provenance for block-diff rows.
//!
//! Every `%c` site of an item writes its clipboard rows into some note.
//! After each item, [`ClipLineTracker`] records the note lines that item
//! inserted for each site (keyed by absolute note path and 0-based line),
//! then forwards every recorded line through later same-note edits exactly
//! as merge `origin` is forwarded (Myers `Equal` runs plus deterministic
//! `Replace` pairing). The task, Pomodoro, and section block trackers
//! attach the surviving marks to their rows by final line index, so
//! `lines[].clip` names the `{item, site}` that wrote each row.
//!
//! Recording reads only lines the item itself inserted, never lines that
//! were already in the note. Each site claims a run of inserted lines whose
//! text equals its planned rows after one constant indentation shift
//! (writers re-indent a planned block as a whole under its parent, and
//! new-task canonicalization can file a clip into a `Notes` drawer), or,
//! as a last resort, whose content does (a Work Log slot stamps each
//! clipboard line as its own entry). When several runs match, the run
//! filed under a line that names the site's anchor wins, then placement
//! order decides: an item-line clip follows every child, a child line's
//! clip comes first. Equal clipboard bytes at two sites therefore still
//! land on the right site. Batches without `%c` never snapshot or diff
//! anything.

use super::*;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

/// Staged text of every loaded note at one point of the batch.
type NoteSnapshot = BTreeMap<PathBuf, Option<String>>;

/// Batch-scoped clip provenance by absolute note path and 0-based line.
#[derive(Debug, Default)]
pub(super) struct ClipLineTracker {
    marks: HashMap<PathBuf, BTreeMap<usize, BlockLineClipJson>>,
    /// Every loaded note when `marks` were last current. Held only while
    /// there are marks to forward or an item that may clip is planning,
    /// so batches without `%c` never snapshot anything.
    seen: Option<NoteSnapshot>,
}

/// How a site's planned rows are compared with a run of inserted lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowMatch {
    /// Equal text after one constant indentation shift: writers re-indent
    /// a planned block as a whole under its parent.
    Shifted,
    /// Equal content only: a Work Log slot stamps each clipboard line as
    /// its own entry.
    Content,
}

impl RowMatch {
    /// Whether `written` matches `planned` row by row.
    fn matches(self, written: &[&str], planned: &[String]) -> bool {
        match self {
            Self::Shifted => {
                let shift = |written: &str, planned: &str| {
                    indent_width(written) as isize
                        - indent_width(planned) as isize
                };
                let first = shift(written[0], &planned[0]);
                written.iter().zip(planned).all(|(written, planned)| {
                    written.trim() == planned.trim()
                        && (written.trim().is_empty()
                            || shift(written, planned) == first)
                })
            }
            Self::Content => {
                written.iter().zip(planned).all(|(written, planned)| {
                    let content = row_content(planned);
                    !content.is_empty() && written.trim_end().ends_with(content)
                })
            }
        }
    }
}

/// How strongly a candidate run's parent line points at the site's anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    /// The parent's text is the anchor's, or starts or ends with it.
    Named,
    /// The parent's text contains the anchor's.
    Mentioned,
    /// Placement order alone: an item-line clip follows every child of
    /// its anchor, so it takes the last run; a child line's takes the
    /// first.
    Position,
}

/// A row's text without indentation, list marker, or bold wrapper.
fn row_content(row: &str) -> &str {
    let trimmed = row.trim();
    let body = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed)
        .trim();
    body.strip_prefix("**")
        .and_then(|body| body.strip_suffix("**"))
        .unwrap_or(body)
}

impl ClipLineTracker {
    /// Call before planning each item: forward marks through every edit
    /// since they were last current, then snapshot the notes when the item
    /// may write clip rows or marks must keep forwarding.
    pub(super) fn begin_item(
        &mut self,
        planner: &CaptureBatchPlanner,
        item_may_clip: bool,
    ) {
        if let Some(seen) = self.seen.take() {
            self.forward_from(planner, &seen);
        }
        self.seen = (item_may_clip || !self.marks.is_empty())
            .then(|| planner.staged_snapshot());
    }

    /// Call after an item finished every edit: forward older marks, then
    /// record the lines this item inserted for each of its clip sites.
    /// `item` is the item's 0-based batch index.
    pub(super) fn track_item(
        &mut self,
        planner: &CaptureBatchPlanner,
        item: usize,
        clips: &[ClipSiteJson],
    ) {
        let Some(pre) = self.seen.take() else {
            return;
        };
        self.forward_from(planner, &pre);
        if clips.iter().any(|site| !site.clip.lines.is_empty()) {
            self.record(planner, &pre, item, clips);
        }
        self.seen = (!self.marks.is_empty()).then(|| planner.staged_snapshot());
    }

    /// Bring marks up to the planner's current text, for a batch pass that
    /// edits notes outside any item (and before the trackers finish).
    pub(super) fn catch_up(&mut self, planner: &CaptureBatchPlanner) {
        self.begin_item(planner, false);
    }

    /// Marks for one note, by 0-based final line.
    pub(super) fn marks_for(
        &self,
        target: &Path,
    ) -> Option<&BTreeMap<usize, BlockLineClipJson>> {
        self.marks.get(target)
    }

    /// Remap one note's marks through the final settle pass's exact line
    /// map; unmapped lines drop their mark. Call [`catch_up`](Self::catch_up)
    /// before the settle pass and again after it, so the settle edit is
    /// mapped once, by its own map.
    pub(super) fn remap_settled_note(
        &mut self,
        target: &Path,
        line_map: &BTreeMap<usize, usize>,
    ) {
        let Some(marks) = self.marks.remove(target) else {
            return;
        };
        let remapped = marks
            .into_iter()
            .filter_map(|(line, mark)| {
                line_map.get(&line).map(|mapped| (*mapped, mark))
            })
            .collect::<BTreeMap<_, _>>();
        if !remapped.is_empty() {
            self.marks.insert(target.to_path_buf(), remapped);
        }
    }

    /// Mark the current staged text as the point marks are current at,
    /// after a pass that already remapped them exactly.
    pub(super) fn resync(&mut self, planner: &CaptureBatchPlanner) {
        self.seen = (!self.marks.is_empty()).then(|| planner.staged_snapshot());
    }

    /// Forward every mark through the note edits since `pre`.
    fn forward_from(
        &mut self,
        planner: &CaptureBatchPlanner,
        pre: &NoteSnapshot,
    ) {
        if self.marks.is_empty() {
            return;
        }
        let mut forwarded = HashMap::with_capacity(self.marks.len());
        for (target, marks) in std::mem::take(&mut self.marks) {
            let pre_text = pre.get(&target).cloned().flatten();
            let post_text = planner.peek_text(&target);
            let marks = match (pre_text, post_text) {
                (Some(pre_text), Some(post_text)) => {
                    forward_line_marks(&pre_text, &post_text, marks)
                }
                // The note was deleted: its rows no longer exist.
                (Some(_), None) => BTreeMap::new(),
                // A marked note is always loaded; keep positions rather
                // than guess.
                (None, _) => marks,
            };
            if !marks.is_empty() {
                forwarded.insert(target, marks);
            }
        }
        self.marks = forwarded;
    }

    /// Record the lines one item inserted for each of its sites.
    fn record(
        &mut self,
        planner: &CaptureBatchPlanner,
        pre: &NoteSnapshot,
        item: usize,
        clips: &[ClipSiteJson],
    ) {
        for file in &planner.files {
            if !file.present {
                continue;
            }
            let pre_text = match pre.get(&file.path) {
                Some(Some(text)) => text.as_str(),
                Some(None) => "",
                // First loaded during this item: its original is the
                // pre-item text.
                None if file.existed => file.original.as_str(),
                None => "",
            };
            if pre_text == file.current {
                continue;
            }
            let recorded = record_site_lines(pre_text, &file.current, clips);
            if recorded.is_empty() {
                continue;
            }
            let marks = self.marks.entry(file.path.clone()).or_default();
            for (line, site) in recorded {
                marks.insert(line, BlockLineClipJson { item, site });
            }
        }
    }
}

/// Lines of `post` that this edit inserted (not in a Myers `Equal` run).
fn inserted_lines(pre: &[&str], post: &[&str]) -> BTreeSet<usize> {
    let (_, new_to_old) = line_maps(pre, post);
    (0..post.len())
        .filter(|index| !new_to_old.contains_key(index))
        .collect()
}

/// Every run of unclaimed inserted lines matching `rows` under `mode`, in
/// note order.
fn candidate_runs(
    post: &[&str],
    inserted: &BTreeSet<usize>,
    claimed: &BTreeSet<usize>,
    rows: &[String],
    mode: RowMatch,
) -> Vec<usize> {
    let len = rows.len();
    if len == 0 || len > post.len() {
        return Vec::new();
    }
    inserted
        .iter()
        .copied()
        .filter(|start| {
            start + len <= post.len()
                && (*start..start + len).all(|line| {
                    inserted.contains(&line) && !claimed.contains(&line)
                })
                && mode.matches(&post[*start..start + len], rows)
        })
        .collect()
}

/// Leading whitespace width; a tab counts as one unit, like a space.
fn indent_width(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The nearest line above `start` that is shallower than it: the line the
/// run was filed under.
fn parent_line<'a>(post: &[&'a str], start: usize) -> Option<&'a str> {
    let width = indent_width(post.get(start)?);
    post[..start]
        .iter()
        .rev()
        .find(|line| !line.trim().is_empty() && indent_width(line) < width)
        .copied()
}

/// Whether the run at `start` was filed under a line that names `anchor`
/// as strongly as `evidence` requires.
fn parent_names_anchor(
    post: &[&str],
    start: usize,
    anchor: &str,
    evidence: Evidence,
) -> bool {
    if anchor.is_empty() {
        return false;
    }
    let Some(parent) = parent_line(post, start) else {
        return false;
    };
    let body = row_content(parent);
    match evidence {
        Evidence::Named => {
            body == anchor
                || body.starts_with(&format!("{anchor} "))
                || body.ends_with(&format!(" {anchor}"))
        }
        Evidence::Mentioned => body.contains(anchor),
        Evidence::Position => false,
    }
}

/// Map inserted lines of one note edit to the site that wrote them.
fn record_site_lines(
    pre_text: &str,
    post_text: &str,
    clips: &[ClipSiteJson],
) -> Vec<(usize, usize)> {
    let pre: Vec<&str> = pre_text.lines().collect();
    let post: Vec<&str> = post_text.lines().collect();
    let inserted = inserted_lines(&pre, &post);
    if inserted.is_empty() {
        return Vec::new();
    }
    let mut claimed = BTreeSet::new();
    let mut recorded = Vec::new();
    let mut claim =
        |start: usize, site: &ClipSiteJson, claimed: &mut BTreeSet<usize>| {
            for offset in 0..site.clip.lines.len() {
                claimed.insert(start + offset);
                recorded.push((start + offset, site.site));
            }
        };
    // First claim: one run per site. Stronger evidence wins across every
    // site before weaker evidence is consulted, so identical clipboard
    // bytes at two sites still land on the site whose anchor they sit
    // under. Content-only runs are a last resort.
    let mut placed: Vec<Option<RowMatch>> = vec![None; clips.len()];
    for (evidence, mode) in [
        (Evidence::Named, RowMatch::Shifted),
        (Evidence::Mentioned, RowMatch::Shifted),
        (Evidence::Position, RowMatch::Shifted),
        (Evidence::Position, RowMatch::Content),
    ] {
        for (index, site) in clips.iter().enumerate() {
            if placed[index].is_some() || site.clip.lines.is_empty() {
                continue;
            }
            let runs = candidate_runs(
                &post,
                &inserted,
                &claimed,
                &site.clip.lines,
                mode,
            );
            let anchor = row_content(&site.anchor.text);
            let pick = match evidence {
                Evidence::Position if site.site == 0 => runs.last(),
                Evidence::Position => runs.first(),
                _ => runs.iter().find(|start| {
                    parent_names_anchor(&post, **start, anchor, evidence)
                }),
            };
            if let Some(start) = pick.copied() {
                claim(start, site, &mut claimed);
                placed[index] = Some(mode);
            }
        }
    }
    // Further copies of a placed site (a `*` Work Log entry nests the same
    // clip under every worked task's copy) claim the remaining runs that
    // match the way its first copy did.
    for (index, site) in clips.iter().enumerate() {
        let Some(mode) = placed[index] else {
            continue;
        };
        while let Some(start) =
            candidate_runs(&post, &inserted, &claimed, &site.clip.lines, mode)
                .first()
                .copied()
        {
            claim(start, site, &mut claimed);
        }
    }
    recorded.sort_unstable();
    recorded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(ordinal: usize, anchor: &str, lines: &[&str]) -> ClipSiteJson {
        ClipSiteJson {
            site: ordinal,
            anchor: capture_language::ClipAnchor {
                line: ordinal + 1,
                kind: capture_language::ClipAnchorKind::Note,
                text: anchor.to_string(),
            },
            target: String::new(),
            clip: capture_clip::ClipOutput {
                status: capture_clip::ClipStatus::Read,
                count: None,
                mode: capture_clip::ClipMode::Lines,
                lines: lines.iter().map(|line| line.to_string()).collect(),
                attachments: Vec::new(),
                snippet: None,
                snippet_preview: None,
                entries: Vec::new(),
                history: None,
                pinned: None,
            },
        }
    }

    #[test]
    fn records_only_inserted_lines_of_each_site() {
        let pre = "- [ ] #task T ^t\n\t- hello\n";
        let post = "- [ ] #task T ^t\n\t- hello\n\t- a\n\t\t- hello\n";
        // Planned relative to the note block; written one level deeper.
        let recorded =
            record_site_lines(pre, post, &[site(1, "a", &["\t- hello"])]);
        assert_eq!(recorded, vec![(3, 1)]);
    }

    #[test]
    fn equal_clip_text_follows_each_sites_anchor() {
        // The requirement zone files `Req` above the note `a`, so file
        // order differs from draft order; the anchor decides.
        let pre = "- [ ] #task T ^t\n";
        let post = concat!(
            "- [ ] #task T ^t\n",
            "\t- [ ] Req\n",
            "\t\t- hello\n",
            "\t- a\n",
            "\t\t- hello\n",
        );
        let recorded = record_site_lines(
            pre,
            post,
            &[
                site(1, "a", &["\t- hello"]),
                site(2, "[ ] Req", &["\t- hello"]),
            ],
        );
        assert_eq!(recorded, vec![(2, 2), (4, 1)]);
    }

    #[test]
    fn an_item_line_clip_takes_the_run_after_every_child() {
        // `@t %c` / `- %c`: the slot sits in place, the header's clip
        // follows the authored notes; both have no anchor text.
        let pre = "- [ ] #task T ^t\n";
        let post = concat!(
            "- [ ] #task T ^t\n",
            "\t- hello\n",
            "\t- note\n",
            "\t- hello\n",
        );
        let recorded = record_site_lines(
            pre,
            post,
            &[site(0, "", &["- hello"]), site(1, "", &["- hello"])],
        );
        assert_eq!(recorded, vec![(1, 1), (3, 0)]);
    }

    #[test]
    fn multi_line_rows_keep_their_relative_shape() {
        let pre = "- [ ] #task T ^t\n";
        let post = concat!(
            "- [ ] #task T ^t\n",
            "\t- **Notes**\n",
            "\t\t- first\n",
            "\t\t\t- nested\n",
        );
        let recorded = record_site_lines(
            pre,
            post,
            &[site(0, "T", &["\t- first", "\t\t- nested"])],
        );
        assert_eq!(recorded, vec![(2, 0), (3, 0)]);
        // A run whose rows shift by different amounts loses to the run
        // that keeps the planned shape.
        let skewed = concat!(
            "- [ ] #task T ^t\n",
            "\t- first\n",
            "\t- nested\n",
            "\t- **Notes**\n",
            "\t\t- first\n",
            "\t\t\t- nested\n",
        );
        assert_eq!(
            record_site_lines(
                pre,
                skewed,
                &[site(0, "T", &["\t- first", "\t\t- nested"])],
            ),
            vec![(4, 0), (5, 0)]
        );
    }

    #[test]
    fn stamped_work_log_entries_match_by_content() {
        let pre = "- [ ] #task T ^t\n";
        let post = "- [ ] #task T ^t\n\t- 09:37 world\n";
        let recorded =
            record_site_lines(pre, post, &[site(0, "", &["- world"])]);
        assert_eq!(recorded, vec![(1, 0)]);
    }

    #[test]
    fn repeated_copies_of_one_site_are_all_claimed() {
        let pre = "- a\n- b\n";
        let post = "- a\n\t- hello\n- b\n\t- hello\n";
        let recorded =
            record_site_lines(pre, post, &[site(1, "x", &["\t- hello"])]);
        assert_eq!(recorded, vec![(1, 1), (3, 1)]);
    }

    #[test]
    fn marks_forward_through_a_later_insert_above() {
        let mut tracker = ClipLineTracker::default();
        let path = PathBuf::from("/vault/bob.md");
        tracker.marks.insert(
            path.clone(),
            BTreeMap::from([(2, BlockLineClipJson { item: 0, site: 1 })]),
        );
        tracker.remap_settled_note(&path, &BTreeMap::from([(2, 5)]));
        assert_eq!(
            tracker.marks_for(&path),
            Some(&BTreeMap::from([(
                5,
                BlockLineClipJson { item: 0, site: 1 }
            )]))
        );
        let forwarded = forward_line_marks(
            "a\nb\nc\nd\ne\nclip\n",
            "new\na\nb\nc\nd\ne\nclip\n",
            tracker.marks.remove(&path).unwrap(),
        );
        assert_eq!(
            forwarded,
            BTreeMap::from([(6, BlockLineClipJson { item: 0, site: 1 })])
        );
    }
}
