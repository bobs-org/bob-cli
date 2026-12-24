//! Shared block-diff helpers for batch-level block previews.
//!
//! Both [`PomodoroBlockTracker`](super::PomodoroBlockTracker) and
//! [`TaskBlockTracker`](super::TaskBlockTracker) diff a before-block
//! against its final block with the same line schema, depths, and Myers
//! pairing, so this module owns those pieces. Serialized JSON stays
//! identical for existing consumers.
use super::*;
use crate::native::task_todos::display::{TodoMark, TodoPill};

/// One verbatim line of a block: `text` never carries a terminator, and
/// `before` holds the old text only on `changed` rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct BlockLineJson {
    pub(super) text: String,
    pub(super) depth: usize,
    pub(super) change: BlockLineChange,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) before: Option<String>,
    /// Successor-link marker (`docs/task-dependencies.md` §12.5):
    /// `"unblocked"` on added lines that equal a surviving successor
    /// bullet. Always `None` on task blocks and on non-successor lines,
    /// so unrelated output stays byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) reason: Option<&'static str>,
    /// Merge provenance: `"<relative_path>#^<block_id>"` matching
    /// `merges[].source` on rows a merge in this capture landed.
    /// Omitted everywhere else. Additive and byte-identical when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) origin: Option<String>,
    /// Clip provenance: the batch item and `%c` site whose clipboard rows
    /// this capture wrote on this line. Omitted everywhere else, so
    /// unrelated output stays byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) clip: Option<BlockLineClipJson>,
    /// Requirement annotation from the recognizer: `depth` (1 is a
    /// direct child of the owner) and `state`
    /// ([`EffectiveReqState::as_str`](crate::native::task_reqs::EffectiveReqState::as_str)).
    /// Present only on requirement head lines, so unrelated output stays
    /// byte-identical. Clients draw the diamond from this object and
    /// never infer it from `[ ]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) req: Option<crate::native::task_reqs::ReqLineJson>,
    /// Drawer annotation from the recognizer: the resolved drawer's title,
    /// key, header marker, and whether the header holds no notes. Present
    /// only on drawer header lines, so unrelated output stays
    /// byte-identical. Clients draw the container from this object and
    /// never infer it from `**`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) drawer: Option<DrawerLineJson>,
    /// Answer annotation from the recognizer
    /// ([`task_answer`](crate::native::task_answer)). Present only on a
    /// task's answer bullet, so unrelated output stays byte-identical.
    /// Clients draw the A mark from this object and never infer it from the
    /// emoji.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) answer: Option<AnswerLineJson>,
    /// Unfinished TODOs on this line, as byte ranges in `text`. Filled only
    /// on the final lines of a task block ([`super::todo_rows`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) todo_marks: Vec<TodoMark>,
    /// The whole task's TODO count, on a task's own line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) todo: Option<TodoPill>,
}

/// Which `%c` site wrote one block row: `item` is the 0-based batch item
/// (the index into `captures[]`; item `0` is also the top-level result)
/// and `site` matches that item's `clips[].site`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct BlockLineClipJson {
    pub(super) item: usize,
    pub(super) site: usize,
}

/// One drawer header line in a task preview: the resolved drawer plus its
/// marker provenance and emptiness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DrawerLineJson {
    pub(super) title: String,
    pub(super) key: String,
    pub(super) marker: crate::native::capture_drawers::DrawerMarker,
    pub(super) empty: bool,
}

/// One answer bullet in a task preview: what the row says beside the mark
/// that replaces its list marker and emoji.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct AnswerLineJson {
    pub(super) text: String,
}

impl BlockLineJson {
    pub(super) fn new(
        text: String,
        depth: usize,
        change: BlockLineChange,
        before: Option<String>,
    ) -> Self {
        Self {
            text,
            depth,
            change,
            before,
            reason: None,
            origin: None,
            clip: None,
            req: None,
            drawer: None,
            answer: None,
            todo_marks: Vec::new(),
            todo: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum BlockLineChange {
    Unchanged,
    Added,
    Removed,
    Changed,
}

/// Bidirectional line maps between two snapshots, built from the `Equal`
/// runs of a Myers line diff. A headline a ref does not describe as
/// changed stays byte-identical, so mapped lines resolve refs.
pub(super) fn line_maps(
    pre: &[&str],
    post: &[&str],
) -> (BTreeMap<usize, usize>, BTreeMap<usize, usize>) {
    let mut old_to_new = BTreeMap::new();
    let mut new_to_old = BTreeMap::new();
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, pre, post)
    {
        if let similar::DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for offset in 0..len {
                old_to_new.insert(old_index + offset, new_index + offset);
                new_to_old.insert(new_index + offset, old_index + offset);
            }
        }
    }
    (old_to_new, new_to_old)
}

/// Old-to-new line map for forwarding per-line provenance through one
/// same-note edit: Myers `Equal` runs, plus deterministic pairing of the
/// first `min(old, new)` lines of each `Replace` run, so a rewritten line
/// keeps its mark. Inserted lines gain no mark; deleted lines drop theirs.
pub(super) fn provenance_line_map(
    pre: &[&str],
    post: &[&str],
) -> BTreeMap<usize, usize> {
    let mut old_to_new = BTreeMap::new();
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, pre, post)
    {
        match op {
            similar::DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for offset in 0..len {
                    old_to_new.insert(old_index + offset, new_index + offset);
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for offset in 0..old_len.min(new_len) {
                    old_to_new.insert(old_index + offset, new_index + offset);
                }
            }
            similar::DiffOp::Delete { .. } | similar::DiffOp::Insert { .. } => {
            }
        }
    }
    old_to_new
}

/// Forward per-line marks keyed by 0-based line through one same-note
/// edit with [`provenance_line_map`]. Unchanged text keeps every mark.
pub(super) fn forward_line_marks<T>(
    pre_text: &str,
    post_text: &str,
    marks: BTreeMap<usize, T>,
) -> BTreeMap<usize, T> {
    if pre_text == post_text {
        return marks;
    }
    let pre_lines: Vec<&str> = pre_text.lines().collect();
    let post_lines: Vec<&str> = post_text.lines().collect();
    let old_to_new = provenance_line_map(&pre_lines, &post_lines);
    let mut kept = BTreeMap::new();
    for (old_line, mark) in marks {
        if let Some(new_line) = old_to_new.get(&old_line) {
            kept.insert(*new_line, mark);
        }
    }
    kept
}

/// Attach clip provenance to a block's rows by final line index, never by
/// text search: `final_start` is the block's first final line, and rows
/// with `Removed` change have no final line. Only lines a clip site wrote
/// are in `marks`.
pub(super) fn attach_clip_marks(
    lines: &mut [BlockLineJson],
    final_start: usize,
    marks: Option<&BTreeMap<usize, BlockLineClipJson>>,
) {
    let Some(marks) = marks.filter(|marks| !marks.is_empty()) else {
        return;
    };
    let mut final_index = 0usize;
    for row in lines.iter_mut() {
        if row.change == BlockLineChange::Removed {
            continue;
        }
        if let Some(mark) = marks.get(&(final_start + final_index)) {
            row.clip = Some(*mark);
        }
        final_index += 1;
    }
}

/// Nesting level of every line in `range` relative to the headline: the
/// headline is 0, a list item counts its parent hops to the headline, a
/// non-list continuation line gets its parent list item's depth + 1, and
/// a blank line is 0. Mixed tabs and spaces work because parents come
/// from [`nearest_shallower_list_item_parent`].
pub(crate) fn block_depths(
    lines: &[&str],
    headline: usize,
    range: std::ops::Range<usize>,
) -> Vec<usize> {
    let joined = lines.join("\n");
    let spans = line_spans(&joined);
    let fenced =
        crate::native::markdown::MarkdownIndex::parse(&joined).fenced_lines();
    let mut cache = BTreeMap::new();
    cache.insert(headline, 0);
    let mut depths = Vec::with_capacity(range.len());
    for index in range {
        if index == headline {
            depths.push(0);
            continue;
        }
        let text = lines.get(index).copied().unwrap_or("");
        if text.trim().is_empty() {
            depths.push(0);
            continue;
        }
        if !fenced.contains(&index) && list_item_body(text).is_some() {
            let mut depth = 0;
            let mut cursor = index;
            while let Some(parent) =
                nearest_shallower_list_item_parent(&spans, cursor)
            {
                depth += 1;
                if parent <= headline {
                    break;
                }
                cursor = parent;
            }
            cache.insert(index, depth);
            depths.push(depth);
        } else {
            let parent_depth =
                nearest_shallower_list_item_parent(&spans, index)
                    .map(|parent| {
                        if parent == headline {
                            0
                        } else {
                            cache.get(&parent).copied().unwrap_or(0)
                        }
                    })
                    .unwrap_or(0);
            let depth = parent_depth + 1;
            cache.insert(index, depth);
            depths.push(depth);
        }
    }
    depths
}

/// Pair pre-batch lines against final lines. Each `Replace` run becomes
/// `changed` rows (with `before`) for the first `min(old, new)` lines,
/// then `removed` rows for leftover old lines and `added` rows for
/// leftover new ones; adjacent `Delete` + `Insert` runs pair the same
/// way. A created (or otherwise empty-before) block is all `added`.
/// Removed lines keep their before-block depth.
pub(super) fn pair_lines(
    before: &[String],
    before_depths: &[usize],
    final_block: &[String],
    final_depths: &[usize],
    created: bool,
) -> Vec<BlockLineJson> {
    if created || before.is_empty() {
        return final_block
            .iter()
            .zip(final_depths.iter().copied())
            .map(|(text, depth)| {
                BlockLineJson::new(
                    text.clone(),
                    depth,
                    BlockLineChange::Added,
                    None,
                )
            })
            .collect();
    }
    let ops = similar::capture_diff_slices(
        similar::Algorithm::Myers,
        before,
        final_block,
    );
    let mut rows = Vec::new();
    let mut pending_old: Vec<(String, usize)> = Vec::new();
    let mut pending_new: Vec<(String, usize)> = Vec::new();
    let flush = |rows: &mut Vec<BlockLineJson>,
                 pending_old: &mut Vec<(String, usize)>,
                 pending_new: &mut Vec<(String, usize)>| {
        let shared = pending_old.len().min(pending_new.len());
        for offset in 0..shared {
            let (old_text, _) = &pending_old[offset];
            let (new_text, new_depth) = &pending_new[offset];
            rows.push(BlockLineJson::new(
                new_text.clone(),
                *new_depth,
                BlockLineChange::Changed,
                Some(old_text.clone()),
            ));
        }
        for (old_text, old_depth) in pending_old.drain(..).skip(shared) {
            rows.push(BlockLineJson::new(
                old_text,
                old_depth,
                BlockLineChange::Removed,
                None,
            ));
        }
        for (new_text, new_depth) in pending_new.drain(..).skip(shared) {
            rows.push(BlockLineJson::new(
                new_text,
                new_depth,
                BlockLineChange::Added,
                None,
            ));
        }
    };
    for op in ops {
        match op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                flush(&mut rows, &mut pending_old, &mut pending_new);
                for offset in 0..len {
                    rows.push(BlockLineJson::new(
                        final_block[new_index + offset].clone(),
                        final_depths[new_index + offset],
                        BlockLineChange::Unchanged,
                        None,
                    ));
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for offset in 0..old_len {
                    pending_old.push((
                        before[old_index + offset].clone(),
                        before_depths[old_index + offset],
                    ));
                }
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for offset in 0..new_len {
                    pending_new.push((
                        final_block[new_index + offset].clone(),
                        final_depths[new_index + offset],
                    ));
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                flush(&mut rows, &mut pending_old, &mut pending_new);
                let shared = old_len.min(new_len);
                for offset in 0..shared {
                    rows.push(BlockLineJson::new(
                        final_block[new_index + offset].clone(),
                        final_depths[new_index + offset],
                        BlockLineChange::Changed,
                        Some(before[old_index + offset].clone()),
                    ));
                }
                for offset in shared..old_len {
                    rows.push(BlockLineJson::new(
                        before[old_index + offset].clone(),
                        before_depths[old_index + offset],
                        BlockLineChange::Removed,
                        None,
                    ));
                }
                for offset in shared..new_len {
                    rows.push(BlockLineJson::new(
                        final_block[new_index + offset].clone(),
                        final_depths[new_index + offset],
                        BlockLineChange::Added,
                        None,
                    ));
                }
            }
        }
    }
    flush(&mut rows, &mut pending_old, &mut pending_new);
    rows
}

/// Snapshot the recognizer uses for one side of a block diff: the whole
/// note text plus the 0-based start of this block inside it.
#[derive(Clone, Copy)]
pub(super) struct ReqSnapshot<'a> {
    pub(super) contents: &'a str,
    pub(super) start: usize,
    pub(super) settings: &'a note_tasks::NoteTaskSettings,
}

/// Map of 0-based note line index → drawer annotation, built from one
/// recognizer pass over real task and `^prj` section headers (including
/// empty headers). Task drawers win a shared line; every other line stays
/// unmarked. Index-keyed, so duplicate text at unrelated depths annotates
/// deterministically.
pub(super) fn drawer_line_map(
    contents: &str,
    settings: &note_tasks::NoteTaskSettings,
) -> BTreeMap<usize, DrawerLineJson> {
    use crate::native::capture_drawers;
    let mut map = BTreeMap::new();
    for header in capture_drawers::project_h2_drawers(contents) {
        map.insert(
            header.line_index(),
            DrawerLineJson {
                title: header.title,
                key: header.key,
                marker: header.marker,
                empty: header.entry_count == 0,
            },
        );
    }
    let scan = note_tasks::scan(contents, settings);
    for task in scan.tasks() {
        for header in capture_drawers::drawers(contents, task) {
            map.insert(
                header.line_index(),
                DrawerLineJson {
                    title: header.title,
                    key: header.key,
                    marker: header.marker,
                    empty: header.entry_count == 0,
                },
            );
        }
    }
    map
}

/// Map of 0-based note line index → answer annotation, built from one
/// recognizer pass. A note without an answer is not scanned.
fn answer_line_map(
    contents: &str,
    settings: &note_tasks::NoteTaskSettings,
) -> BTreeMap<usize, AnswerLineJson> {
    use crate::native::task_answer;
    if !task_answer::may_hold_answer(contents) {
        return BTreeMap::new();
    }
    let lines: Vec<&str> = contents.lines().collect();
    task_answer::answer_heads(&lines, &note_tasks::scan(contents, settings))
        .into_iter()
        .map(|(line, text)| {
            let text = text.to_owned();
            (line, AnswerLineJson { text })
        })
        .collect()
}

/// Give each row the annotation of the note line it shows. Unchanged, added,
/// and changed rows use the after snapshot; removed rows use the before
/// snapshot.
fn annotate_lines<T: Clone>(
    lines: &mut [BlockLineJson],
    before: Option<ReqSnapshot<'_>>,
    after: Option<ReqSnapshot<'_>>,
    map: impl Fn(&str, &note_tasks::NoteTaskSettings) -> BTreeMap<usize, T>,
    set: impl Fn(&mut BlockLineJson, Option<T>),
) {
    let side = |snapshot: Option<ReqSnapshot<'_>>| {
        snapshot.map(|snapshot| {
            (snapshot.start, map(snapshot.contents, snapshot.settings))
        })
    };
    let (before, after) = (side(before), side(after));
    let mut before_index = 0usize;
    let mut after_index = 0usize;
    for row in lines {
        let removed = row.change == BlockLineChange::Removed;
        let (side, index) = match removed {
            true => (&before, before_index),
            false => (&after, after_index),
        };
        if let Some((start, map)) = side {
            set(row, map.get(&(start + index)).cloned());
        }
        if row.change != BlockLineChange::Added {
            before_index += 1;
        }
        if !removed {
            after_index += 1;
        }
    }
}

/// Fill `drawer` from the recognizer.
pub(super) fn annotate_drawer_lines(
    lines: &mut [BlockLineJson],
    before: Option<ReqSnapshot<'_>>,
    after: Option<ReqSnapshot<'_>>,
) {
    annotate_lines(lines, before, after, drawer_line_map, |row, drawer| {
        row.drawer = drawer;
    });
}

/// Fill `answer` from the recognizer.
pub(super) fn annotate_answer_lines(
    lines: &mut [BlockLineJson],
    before: Option<ReqSnapshot<'_>>,
    after: Option<ReqSnapshot<'_>>,
) {
    annotate_lines(lines, before, after, answer_line_map, |row, answer| {
        row.answer = answer;
    });
}

/// Fill `req` from the recognizer. Owner done → met and owner cancelled →
/// moot follow from the snapshots.
pub(super) fn annotate_req_lines(
    lines: &mut [BlockLineJson],
    before: Option<ReqSnapshot<'_>>,
    after: Option<ReqSnapshot<'_>>,
) {
    annotate_lines(
        lines,
        before,
        after,
        crate::native::task_reqs::req_line_map,
        |row, req| row.req = req,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture_drawers::DrawerMarker;
    use crate::native::task_reqs::ReqLineJson;
    use std::path::Path;

    fn settings() -> note_tasks::NoteTaskSettings {
        note_tasks::read_settings(Path::new("/no-bob-vault"))
    }

    fn req(depth: usize, state: &'static str) -> ReqLineJson {
        ReqLineJson {
            depth,
            state,
            created_at: None,
        }
    }

    fn drawer(
        title: &str,
        marker: DrawerMarker,
        empty: bool,
    ) -> DrawerLineJson {
        DrawerLineJson {
            title: title.to_string(),
            key: crate::native::capture_drawers::drawer_key(title),
            marker,
            empty,
        }
    }

    #[test]
    fn annotate_req_lines_uses_after_snapshot_except_removed() {
        let settings = settings();
        let before = concat!(
            "- [ ] #task Owner ^ex\n",
            "\t- [ ] Keep\n",
            "\t- [ ] Nested parent\n",
            "\t\t- [ ] Nested child\n",
            "\t- [ ] Dropped later\n",
        );
        let after = concat!(
            "- [x] #task Owner [completion:: 2026-06-15] ^ex\n",
            "\t- [ ] Keep\n",
            "\t- [ ] Nested parent\n",
            "\t\t- [ ] Nested child\n",
            "\t- [ ] Added\n",
        );
        let mut lines = vec![
            BlockLineJson::new(
                after.lines().next().unwrap().to_string(),
                0,
                BlockLineChange::Changed,
                Some(before.lines().next().unwrap().to_string()),
            ),
            BlockLineJson::new(
                "\t- [ ] Keep".into(),
                1,
                BlockLineChange::Unchanged,
                None,
            ),
            BlockLineJson::new(
                "\t- [ ] Nested parent".into(),
                1,
                BlockLineChange::Unchanged,
                None,
            ),
            BlockLineJson::new(
                "\t\t- [ ] Nested child".into(),
                2,
                BlockLineChange::Unchanged,
                None,
            ),
            BlockLineJson::new(
                "\t- [ ] Dropped later".into(),
                1,
                BlockLineChange::Removed,
                None,
            ),
            BlockLineJson::new(
                "\t- [ ] Added".into(),
                1,
                BlockLineChange::Added,
                None,
            ),
        ];
        annotate_req_lines(
            &mut lines,
            Some(ReqSnapshot {
                contents: before,
                start: 0,
                settings: &settings,
            }),
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines
                .iter()
                .map(|row| (row.change, row.req.clone()))
                .collect::<Vec<_>>(),
            vec![
                (BlockLineChange::Changed, None),
                (BlockLineChange::Unchanged, Some(req(1, "met"))),
                (BlockLineChange::Unchanged, Some(req(1, "met"))),
                (BlockLineChange::Unchanged, Some(req(2, "met"))),
                (BlockLineChange::Removed, Some(req(1, "pending"))),
                (BlockLineChange::Added, Some(req(1, "met"))),
            ]
        );
    }

    #[test]
    fn annotate_req_lines_omits_notes_and_drawers() {
        let settings = settings();
        let after = concat!(
            "- [ ] #task Owner ^ex\n",
            "\t- [ ] A req\n",
            "\t\t- attached note\n",
            "\t- NOTES\n",
            "\t\t- drawer note\n",
        );
        let after_block: Vec<String> =
            after.lines().map(str::to_owned).collect();
        let after_depths = vec![0, 1, 2, 1, 2];
        let mut lines = pair_lines(&[], &[], &after_block, &after_depths, true);
        annotate_req_lines(
            &mut lines,
            None,
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines.iter().map(|row| row.req.clone()).collect::<Vec<_>>(),
            vec![None, Some(req(1, "pending")), None, None, None]
        );
    }

    #[test]
    fn annotate_req_lines_reads_dropped_carried_excluded_and_moot() {
        let settings = settings();
        let after = concat!(
            "- [-] #task Owner ^ex\n",
            "\t- [ ] open under cancelled\n",
            "\t- [-] dropped req\n",
            "\t\t- [ ] excluded child\n",
            "\t- [>] [[#^own|carried req]]\n",
        );
        let after_block: Vec<String> =
            after.lines().map(str::to_owned).collect();
        let after_depths = vec![0, 1, 1, 2, 1];
        let mut lines = pair_lines(&[], &[], &after_block, &after_depths, true);
        annotate_req_lines(
            &mut lines,
            None,
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines.iter().map(|row| row.req.clone()).collect::<Vec<_>>(),
            vec![
                None,
                Some(req(1, "moot")),
                Some(req(1, "dropped")),
                Some(req(2, "excluded")),
                Some(req(1, "carried")),
            ]
        );
    }

    #[test]
    fn annotate_drawer_lines_uses_after_snapshot_except_removed() {
        let settings = settings();
        let before = concat!(
            "- [ ] #task Owner ^ex\n",
            "\t- NOTES\n",
            "\t\t- old note\n",
            "\t- **Stale**\n",
            "\t\t- stale note\n",
        );
        let after = concat!(
            "- [ ] #task Owner ^ex\n",
            "\t- **Notes**\n",
            "\t\t- old note\n",
            "\t- **Ideas**\n",
            "\t\t- new idea\n",
            "\t- **Empty**\n",
        );
        let mut lines = vec![
            BlockLineJson::new(
                "- [ ] #task Owner ^ex".into(),
                0,
                BlockLineChange::Unchanged,
                None,
            ),
            BlockLineJson::new(
                "\t- **Notes**".into(),
                1,
                BlockLineChange::Changed,
                Some("\t- NOTES".into()),
            ),
            BlockLineJson::new(
                "\t\t- old note".into(),
                2,
                BlockLineChange::Unchanged,
                None,
            ),
            BlockLineJson::new(
                "\t- **Stale**".into(),
                1,
                BlockLineChange::Removed,
                None,
            ),
            BlockLineJson::new(
                "\t\t- stale note".into(),
                2,
                BlockLineChange::Removed,
                None,
            ),
            BlockLineJson::new(
                "\t- **Ideas**".into(),
                1,
                BlockLineChange::Added,
                None,
            ),
            BlockLineJson::new(
                "\t\t- new idea".into(),
                2,
                BlockLineChange::Added,
                None,
            ),
            BlockLineJson::new(
                "\t- **Empty**".into(),
                1,
                BlockLineChange::Added,
                None,
            ),
        ];
        annotate_drawer_lines(
            &mut lines,
            Some(ReqSnapshot {
                contents: before,
                start: 0,
                settings: &settings,
            }),
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines
                .iter()
                .map(|row| row.drawer.clone())
                .collect::<Vec<_>>(),
            vec![
                None,
                Some(drawer("Notes", DrawerMarker::Bold, false)),
                None,
                Some(drawer("Stale", DrawerMarker::Bold, false)),
                None,
                Some(drawer("Ideas", DrawerMarker::Bold, false)),
                None,
                Some(drawer("Empty", DrawerMarker::Bold, true)),
            ]
        );
    }

    #[test]
    fn annotate_drawer_lines_ignores_nested_duplicates_and_marks_sections() {
        let settings = settings();
        // A nested `**Notes**` bullet is a note, not a drawer header, even
        // though its text matches the direct-child header above it. The
        // eligible `^prj` section is a section marker, and ordinary lines
        // stay unmarked.
        let after = concat!(
            "- [ ] #task Owner ^ex\n",
            "\t- **Notes**\n",
            "\t\t- regular note\n",
            "\t\t- **Notes**\n",
            "\t- second note\n",
            "## Ideas\n",
        );
        let after_block: Vec<String> =
            after.lines().map(str::to_owned).collect();
        let after_depths = vec![0, 1, 2, 2, 1, 0];
        let mut lines = pair_lines(&[], &[], &after_block, &after_depths, true);
        annotate_drawer_lines(
            &mut lines,
            None,
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines
                .iter()
                .map(|row| row.drawer.clone())
                .collect::<Vec<_>>(),
            vec![
                None,
                Some(drawer("Notes", DrawerMarker::Bold, false)),
                None,
                None,
                None,
                Some(drawer("Ideas", DrawerMarker::Section, true)),
            ]
        );
    }

    #[test]
    fn annotate_drawer_lines_reads_crlf_and_tab_indentation() {
        let settings = settings();
        let after =
            "- [ ] #task Owner ^ex\r\n\t- **Notes**\r\n\t\t- tabbed note\r\n";
        let after_block: Vec<String> =
            after.lines().map(str::to_owned).collect();
        let after_depths = vec![0, 1, 2];
        let mut lines = pair_lines(&[], &[], &after_block, &after_depths, true);
        annotate_drawer_lines(
            &mut lines,
            None,
            Some(ReqSnapshot {
                contents: after,
                start: 0,
                settings: &settings,
            }),
        );
        assert_eq!(
            lines
                .iter()
                .map(|row| row.drawer.clone())
                .collect::<Vec<_>>(),
            vec![None, Some(drawer("Notes", DrawerMarker::Bold, false)), None]
        );
        // `lines()` strips the carriage return, so the preview row carries
        // no terminator either.
        assert_eq!(lines[1].text, "\t- **Notes**");
    }

    #[test]
    fn drawer_headers_are_task_indented_vault_bullets() {
        // Vault drawer headers sit one indent under their task; a
        // column-zero bullet is a sibling task, never a drawer.
        let settings = settings();
        let contents = "- [ ] #task Owner ^ex\n- NOTES\n\t- old note\n";
        assert!(drawer_line_map(contents, &settings).is_empty());
    }

    #[test]
    fn annotate_answer_lines_marks_only_a_direct_answer() {
        let settings = settings();
        let before =
            concat!("- [ ] #task Owner ^ex\n", "\t- 🅰️ **ANSWER:** Old.\n",);
        let after = concat!(
            "- [x] #task Owner ^ex\r\n",
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — New.\r\n",
            "\t\t- 🅰️ **ANSWER:** a detail\r\n",
            "\t- `🅰️ **ANSWER:**` in code\r\n",
        );
        let block = |text: &str| -> Vec<String> {
            text.lines().map(str::to_owned).collect()
        };
        let mut lines = pair_lines(
            &block(before)[..1],
            &[0],
            &block(after),
            &[0, 1, 2, 1],
            false,
        );
        lines.push(BlockLineJson::new(
            "\t- 🅰️ **ANSWER:** Old.".to_owned(),
            1,
            BlockLineChange::Removed,
            None,
        ));
        let snapshot = |contents| {
            Some(ReqSnapshot {
                contents,
                start: 0,
                settings: &settings,
            })
        };
        annotate_answer_lines(&mut lines, snapshot(before), snapshot(after));
        let answers: Vec<_> = lines
            .iter()
            .map(|row| row.answer.as_ref().map(|answer| answer.text.as_str()))
            .collect();
        assert_eq!(
            answers,
            [
                None,
                Some("**ANSWER:** *2026-12-22 19:30* — New."),
                None,
                None,
                Some("**ANSWER:** Old."),
            ]
        );
    }

    #[test]
    fn a_note_without_an_answer_is_not_scanned_for_one() {
        let settings = settings();
        let contents = "- [ ] #task Owner ^ex\n\t- A note\n";
        assert!(answer_line_map(contents, &settings).is_empty());
    }
}
