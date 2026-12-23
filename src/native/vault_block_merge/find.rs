//! Finding a set-aside change in a note as it is now.
//!
//! A conflict can stay open for days while the note goes on changing. These
//! functions answer what is left of it: which blocks the note has, whether a
//! block already carries the change, and where a missing block belongs.

use super::{
    anchor, census,
    outline::{Kind, Outline, RAW, ROOT},
    plan, title, unit, Anchor, BlockUnit, Excerpt, MergeInput, MergeOutcome,
    MergePolicy, NoteTaskSettings, Side,
};

/// One block of a note, nested blocks included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct Block {
    pub(in crate::native) unit: BlockUnit,
    pub(in crate::native) id: Option<String>,
    pub(in crate::native) title: String,
    pub(in crate::native) excerpt: Excerpt,
    pub(in crate::native) anchor: Anchor,
}

/// Every authored block of a note, outer blocks before the ones in them.
pub(in crate::native) fn blocks(
    text: &str,
    settings: &NoteTaskSettings,
) -> Vec<Block> {
    let outline = Outline::parse(&readable(text), settings);
    outline
        .written()
        .filter(|(_, node)| !node.is_generated())
        .map(|(index, node)| {
            let (line, text) = outline.excerpt(index);
            Block {
                unit: unit(node),
                id: node.block_id.clone(),
                title: title(node),
                excerpt: Excerpt { line, text },
                anchor: anchor(&outline, index),
            }
        })
        .collect()
}

/// Whether the block `now` already has everything the change from `before` to
/// `proposed` did. It does when making that change to it again would change
/// nothing, so a fix typed by hand counts even if other words differ.
pub(in crate::native) fn holds(
    unit: BlockUnit,
    before: Option<&str>,
    proposed: &str,
    now: &str,
    settings: &NoteTaskSettings,
) -> bool {
    let (proposed, now) = (dedent(proposed), dedent(now));
    if proposed == now {
        return true;
    }
    let Some(before) = before.map(dedent) else {
        return false;
    };
    if before == proposed {
        return false;
    }
    let note = |text: &str| match unit {
        BlockUnit::Property => format!("---\n{text}\n---\n"),
        _ => format!("{text}\n"),
    };
    let now = note(&now);
    let merged = plan(&MergeInput {
        base: &note(&before),
        local: &now,
        remote: &note(&proposed),
        policy: MergePolicy {
            prefer: Side::Local,
            insert_first: Side::Local,
        },
        settings,
    });
    matches!(
        merged,
        MergeOutcome::Merged(merged)
            if merged.set_asides.is_empty() && merged.text == now
    )
}

/// Whether a missing task is back as `now`. Its place and mark may be new,
/// but everything written under it has to be there, and so does what the lost
/// version changed.
pub(in crate::native) fn is_back(
    before: Option<&str>,
    proposed: &str,
    now: &str,
    settings: &NoteTaskSettings,
) -> bool {
    if holds(BlockUnit::Task, before, proposed, now, settings) {
        return true;
    }
    let [lost, found] =
        [proposed, now].map(|text| census(&dedent(text), settings));
    let (Some(lost_task), Some(found_task)) =
        (lost.tasks.first(), found.tasks.first())
    else {
        return false;
    };
    let mut rest = found.lines.iter().skip(1).collect::<Vec<_>>();
    let has_children = lost.lines.iter().skip(1).all(|line| {
        rest.iter()
            .position(|other| *other == line)
            .map(|at| rest.remove(at))
            .is_some()
    });
    let closed = |text: &str| {
        super::text::status(text)
            .is_some_and(|mark| ["[x]", "[X]", "[-]"].contains(&mark.as_str()))
    };
    let nothing_else_changed =
        before.is_none_or(|before| dedent(before) == dedent(proposed));
    lost_task.title == found_task.title
        && has_children
        && nothing_else_changed
        && (closed(&dedent(now)) || !closed(&dedent(proposed)))
}

/// The one-based line a missing block belongs on: after its old neighbor
/// above, else before the one below, else first in its old lane. The line can
/// be one past the end of the note. `None` when that place is gone.
pub(in crate::native) fn spot(
    text: &str,
    anchor: &Anchor,
    settings: &NoteTaskSettings,
) -> Option<usize> {
    let outline = Outline::parse(&readable(text), settings);
    let is_line = |index: usize, wanted: &str| {
        let line = outline.first_line(index);
        let id = wanted.rsplit_once(" ^").map(|(_, id)| id);
        line == wanted
            || (id.is_some() && outline.node(index).block_id.as_deref() == id)
    };
    let find = |wanted: &str, parent: Option<&str>| {
        outline
            .written()
            .map(|(index, _)| index)
            .filter(|&index| outline.headings(index) == anchor.headings)
            .filter(|&index| {
                let above = outline.node(index).parent;
                let above_is_item = outline.node(above).kind == Kind::Item;
                parent.is_none_or(|parent| {
                    above_is_item && is_line(above, parent)
                }) && (parent.is_some() || !above_is_item)
            })
            .find(|&index| is_line(index, wanted))
    };
    let parent = anchor.parent.as_deref();
    if let Some(after) = &anchor.after
        && let Some(index) = find(after, parent)
    {
        return Some(outline.node(index).lines.end + 1);
    }
    if let Some(before) = &anchor.before
        && let Some(index) = find(before, parent)
    {
        return Some(outline.node(index).lines.start + 1);
    }
    let container = match parent {
        // The parent's own parent is not on record, so any depth will do.
        Some(parent) => {
            outline.written().map(|(index, _)| index).find(|&index| {
                outline.headings(index) == anchor.headings
                    && is_line(index, parent)
            })
        }
        None => outline.written().map(|(index, _)| index).find(|&index| {
            let node = outline.node(index);
            let mut path = outline.headings(index);
            path.push(node.title.clone());
            matches!(node.kind, Kind::Section(_)) && path == anchor.headings
        }),
    }?;
    debug_assert_ne!(container, ROOT);
    let node = outline.node(container);
    let first = node
        .children
        .iter()
        .find(|&&child| !outline.node(child).is_blank())
        .map(|&child| outline.node(child).lines.start + 1);
    Some(first.unwrap_or(node.lines.start + 2))
}

/// The text the outline reads. Line numbers stay those of the file.
fn readable(text: &str) -> String {
    text.replace("\r\n", "\n").replace(RAW, "\u{fffd}")
}

/// A block as if it were not nested, without space at the ends of lines.
fn dedent(text: &str) -> String {
    let text = readable(text);
    let first = text.lines().next().unwrap_or_default();
    let indent = &first[..first.len() - first.trim_start().len()];
    text.lines()
        .map(|line| line.strip_prefix(indent).unwrap_or(line).trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::native::note_tasks;

    fn settings() -> NoteTaskSettings {
        note_tasks::read_settings(Path::new("/nonexistent-bob-vault"))
    }

    const NOTE: &str = "---\nstatus: open\n---\n# Garden\n\nSome prose.\n\n## Next\n\n- [*] #task Order trays ^trays\n\t- Two sizes\n- [ ] #task Water the beds ^beds\n\n## Later\n\n## Done\n";

    fn anchor_of(
        headings: &[&str],
        parent: Option<&str>,
        after: Option<&str>,
        before: Option<&str>,
    ) -> Anchor {
        let own = |text: Option<&str>| text.map(str::to_string);
        Anchor {
            headings: headings.iter().map(|text| text.to_string()).collect(),
            parent: own(parent),
            after: own(after),
            before: own(before),
        }
    }

    #[test]
    fn blocks_lists_every_kind_with_its_place() {
        let found = blocks(NOTE, &settings())
            .into_iter()
            .map(|block| {
                (block.unit, block.title, block.id, block.excerpt.line)
            })
            .filter(|(_, title, ..)| !title.is_empty())
            .collect::<Vec<_>>();
        let id = |id: &str| Some(id.to_string());
        for expected in [
            (BlockUnit::Property, "status".to_string(), None, 2),
            (BlockUnit::Heading, "Garden".to_string(), None, 4),
            (BlockUnit::Text, "Some prose.".to_string(), None, 6),
            (BlockUnit::Task, "Order trays".to_string(), id("trays"), 10),
            (BlockUnit::Item, "Two sizes".to_string(), None, 11),
            (BlockUnit::Heading, "Done".to_string(), None, 16),
        ] {
            assert!(found.contains(&expected), "{expected:?} in {found:#?}");
        }
    }

    #[test]
    fn a_change_is_there_when_making_it_again_changes_nothing() {
        let holds = |before, proposed, now| {
            holds(BlockUnit::Task, Some(before), proposed, now, &settings())
        };
        let (before, closed) = (
            "- [ ] #task Water beds ^beds",
            "- [x] #task Water beds ^beds",
        );
        assert!(holds(before, closed, closed));
        assert!(holds(before, closed, "\t- [x] #task Water beds ^beds"));
        // Closed by hand, with a note added since.
        assert!(holds(
            before,
            closed,
            "- [x] #task Water beds ^beds\n\t- Twice"
        ));
        // The ID alone is not the change.
        assert!(!holds(before, closed, before));
        assert!(!holds(before, closed, "- [/] #task Water beds ^beds"));

        let property = |now: &str| {
            super::holds(
                BlockUnit::Property,
                Some("status: open"),
                "status: done",
                now,
                &settings(),
            )
        };
        assert!(property("status: done"));
        assert!(!property("status: held"));
    }

    #[test]
    fn a_missing_task_is_back_with_all_its_children() {
        let lost = "- [ ] #task Order trays ^trays\n\t- Two sizes\n\t- [ ] #task Pay ^pay";
        let back = |before: Option<&str>, now: &str| {
            is_back(before, lost, now, &settings())
        };
        // Restored to another lane, where it gets another mark and a note.
        let moved = "\t- [*] #task Order trays ^trays\n\t\t- [ ] #task Pay ^pay\n\t\t- Two sizes\n\t\t- Blue";
        assert!(back(None, moved));
        assert!(back(Some(lost), moved));
        assert!(!back(Some(lost), "- [ ] #task Order trays ^trays"));
        assert!(!back(
            None,
            "- [ ] #task Something else ^trays\n\t- Two sizes"
        ));
        // The lost version had also been changed, and that is still missing.
        let before = "- [ ] #task Order trays ^trays";
        assert!(!back(Some(before), before));
        assert!(back(Some(before), lost));
        // Lost as Done, back as open.
        assert!(!is_back(
            None,
            "- [x] #task Pay ^pay",
            "- [ ] #task Pay ^pay",
            &settings()
        ));
    }

    #[test]
    fn a_missing_block_belongs_beside_its_old_neighbors() {
        let spot = |anchor: Anchor| spot(NOTE, &anchor, &settings());
        let trays = "- [*] #task Order trays ^trays";
        let beds = "- [ ] #task Water the beds ^beds";
        for (anchor, expected) in [
            (
                anchor_of(&["Garden", "Next"], None, Some(trays), None),
                Some(12),
            ),
            (
                anchor_of(&["Garden", "Next"], None, None, Some(beds)),
                Some(12),
            ),
            // The neighbor changed since, but its ID did not.
            (
                anchor_of(
                    &["Garden", "Next"],
                    None,
                    Some("- [x] #task Order all trays ^trays"),
                    None,
                ),
                Some(12),
            ),
            // Both neighbors are gone: first in the lane.
            (
                anchor_of(&["Garden", "Next"], None, Some("- gone"), None),
                Some(10),
            ),
            (anchor_of(&["Garden", "Later"], None, None, None), Some(15)),
            // Last in the note.
            (anchor_of(&["Garden", "Done"], None, None, None), Some(17)),
            (
                anchor_of(
                    &["Garden", "Next"],
                    Some(trays),
                    Some("- Two sizes"),
                    None,
                ),
                Some(12),
            ),
            (
                anchor_of(&["Garden", "Next"], Some(trays), None, None),
                Some(11),
            ),
            (anchor_of(&["Garden", "Someday"], None, None, None), None),
            (
                anchor_of(&["Garden", "Next"], Some("- gone"), None, None),
                None,
            ),
        ] {
            assert_eq!(spot(anchor.clone()), expected, "{anchor:?}");
        }
    }
}
