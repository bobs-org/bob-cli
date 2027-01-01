//! Making a set-aside change in a note as it is now.
//!
//! These functions change one block and keep every other byte, line endings
//! included. Where a block belongs is up to [`super::spot`], and whether a
//! change is still wanted is up to `conflicts`.

use super::{
    find::{is_back, Spot},
    outline::{Kind, Outline, ROOT},
    plan, regrouping, BlockUnit, Excerpt, MergeInput, MergeOutcome,
    MergePolicy, NoteTaskSettings, Side,
};
use crate::native::{markdown, projects, task_status_groups};

/// Put `block` on its spot, with the indentation of that place.
pub(in crate::native) fn insert(
    text: &str,
    spot: &Spot,
    block: &str,
) -> String {
    let ending = ending(text);
    let lines = split(text);
    let mut at = (spot.line - 1).min(lines.len());
    let mut block = written(block, &spot.indent, ending);
    if spot.indent.is_empty() {
        // A list stands apart from a heading or a paragraph.
        if at > 0 && is_prose(lines[at - 1]) {
            if lines.get(at).is_some_and(|line| is_blank(line)) {
                at += 1;
            } else {
                block.insert_str(0, ending);
            }
        }
        if lines.get(at).is_some_and(|line| is_prose(line)) {
            block.push_str(ending);
        }
    }
    let (above, below) = lines.split_at(at);
    let mut out = above.concat();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(ending);
    }
    out.push_str(&block);
    out.push_str(&below.concat());
    like_the_end_of(text, out)
}

/// Take the lines of `block` out, with one of the two blank lines that would
/// meet.
pub(in crate::native) fn take_out(text: &str, block: &Excerpt) -> String {
    let lines = split(text);
    let (mut start, mut end) = range(block, lines.len());
    if start == 0 || is_blank(lines[start - 1]) {
        if end < lines.len() && is_blank(lines[end]) {
            end += 1;
        } else if end == lines.len() && start > 0 {
            start -= 1;
        }
    }
    let out = [lines[..start].concat(), lines[end..].concat()].concat();
    like_the_end_of(text, out)
}

/// Write `with` where `block` is, at the same depth.
pub(in crate::native) fn replace(
    text: &str,
    block: &Excerpt,
    with: &str,
) -> String {
    let lines = split(text);
    let (start, end) = range(block, lines.len());
    let out = [
        lines[..start].concat(),
        written(with, leading(&block.text), ending(text)),
        lines[end..].concat(),
    ]
    .concat();
    like_the_end_of(text, out)
}

/// A set-aside version of a block that is still in the note.
#[derive(Debug, Clone, Copy)]
pub(in crate::native) struct Edit<'a> {
    pub(in crate::native) unit: BlockUnit,
    /// First line of the item the block is nested under. What a child line
    /// means depends on it.
    pub(in crate::native) parent: Option<&'a str>,
    pub(in crate::native) before: Option<&'a str>,
    /// What the merge left in the note.
    pub(in crate::native) kept: Option<&'a str>,
    pub(in crate::native) proposed: &'a str,
}

/// The block `now` with the set-aside change in place of the one that was
/// kept. Changes of the kept side that never competed stay, and so does
/// everything edited since. `None` when such a later edit is in the way.
pub(in crate::native) fn reapply(
    edit: &Edit<'_>,
    now: &str,
    settings: &NoteTaskSettings,
) -> Option<String> {
    let now = flat(now);
    let proposed = flat(edit.proposed);
    let kept = edit.kept.or(edit.before).map_or_else(|| now.clone(), flat);
    if edit.unit == BlockUnit::Heading {
        // A heading is one line, and its blocks are not part of the change.
        return (now == kept).then_some(proposed);
    }
    let frame = Frame {
        unit: edit.unit,
        parent: edit.parent,
    };
    let merge = |base: &str, local: &str, remote: &str, prefer: Side| {
        plan(&MergeInput {
            base: &frame.wrap(base),
            local: &frame.wrap(local),
            remote: &frame.wrap(remote),
            policy: MergePolicy {
                prefer,
                insert_first: Side::Local,
            },
            settings,
        })
    };
    let wanted = match edit.before.map(flat) {
        Some(before) if before != kept => {
            match merge(&before, &kept, &proposed, Side::Remote) {
                MergeOutcome::Merged(merged) => {
                    frame.unwrap(&merged.text, settings)
                }
                MergeOutcome::Refused(_) => None,
            }
        }
        _ => None,
    }
    .unwrap_or(proposed);
    if now == kept {
        return Some(wanted);
    }
    match merge(&kept, &now, &wanted, Side::Local) {
        MergeOutcome::Merged(merged) if merged.set_asides.is_empty() => {
            frame.unwrap(&merged.text, settings)
        }
        _ => None,
    }
}

/// The task `now` with everything the lost version had and it does not.
/// `None` when the two cannot both be right.
pub(in crate::native) fn complete(
    before: Option<&str>,
    proposed: &str,
    now: &str,
    settings: &NoteTaskSettings,
) -> Option<String> {
    let is_whole = |text: &str| is_back(before, proposed, text, settings);
    let changed = match before {
        Some(before) if flat(before) != flat(proposed) => reapply(
            &Edit {
                unit: BlockUnit::Task,
                parent: None,
                before: Some(before),
                kept: Some(before),
                proposed,
            },
            now,
            settings,
        )?,
        _ => flat(now),
    };
    if is_whole(&changed) {
        return Some(changed);
    }
    let first =
        |text: &str| text.lines().next().unwrap_or_default().to_string();
    let head = first(&changed);
    let children = flat(proposed)
        .lines()
        .skip(1)
        .map(|line| format!("\n{line}"))
        .collect::<String>();
    let joined = reapply(
        &Edit {
            unit: BlockUnit::Task,
            parent: None,
            before: None,
            kept: Some(&head),
            proposed: &format!("{head}{children}"),
        },
        &changed,
        settings,
    )?;
    is_whole(&joined).then_some(joined)
}

/// Whether a task that is put back can be filed in this note when its old
/// place is gone: an area, a project, or an idea note.
pub(in crate::native) fn is_task_home(text: &str) -> bool {
    is_grouped_by_status(text)
        || projects::parse_frontmatter(text).is_some_and(|frontmatter| {
            projects::frontmatter_is_idea_note(&frontmatter)
        })
}

/// Whether Bob groups the tasks of this note by status. An idea note groups
/// its tasks by priority, and only the mover does that.
fn is_grouped_by_status(text: &str) -> bool {
    projects::parse_frontmatter(text).is_some_and(|frontmatter| {
        projects::frontmatter_is_area(&frontmatter)
            || projects::frontmatter_is_project(&frontmatter)
    })
}

/// Rebuild the generated counts and lanes of a note Bob groups, after one of
/// its tasks came or went. Both go with the last task that needs them, and
/// come back with it. A note that was not grouped before gets only its counts
/// updated, because its tasks may be on their way somewhere.
pub(in crate::native) fn refresh_groups(
    before: &str,
    after: String,
    settings: &NoteTaskSettings,
) -> String {
    let has_counts = after
        .lines()
        .any(|line| task_status_groups::is_badge_row(line.trim_end()));
    if !has_counts && !is_grouped_by_status(&after) {
        return after;
    }
    let was_grouped = regrouping(before, settings).is_none();
    match regrouping(&after, settings) {
        Some(rebuilt) if was_grouped || rebuilt.moves_nothing => rebuilt.text,
        _ => after,
    }
}

/// Whether the heading on this one-based line has nothing under it.
pub(in crate::native) fn is_empty_section(
    text: &str,
    line: usize,
    settings: &NoteTaskSettings,
) -> bool {
    let outline = Outline::parse(&text.replace("\r\n", "\n"), settings);
    let found = outline.written().find(|(_, node)| {
        matches!(node.kind, Kind::Section(_)) && node.lines.start + 1 == line
    });
    found.is_some_and(|(_, node)| {
        node.children
            .iter()
            .all(|&child| outline.node(child).is_blank())
    })
}

/// One block as a note of its own, which is what the planner merges.
struct Frame<'a> {
    unit: BlockUnit,
    parent: Option<&'a str>,
}

impl Frame<'_> {
    fn wrap(&self, block: &str) -> String {
        match (self.unit, self.parent) {
            (BlockUnit::Property, _) => format!("---\n{block}\n---\n"),
            (_, Some(parent)) => {
                let block = block
                    .lines()
                    .map(|line| format!("\t{line}\n"))
                    .collect::<String>();
                format!("{parent}\n{block}")
            }
            (_, None) => format!("{block}\n"),
        }
    }

    /// The block again, or `None` when the merge made something else of it.
    fn unwrap(
        &self,
        note: &str,
        settings: &NoteTaskSettings,
    ) -> Option<String> {
        let outline = Outline::parse(note, settings);
        let container = match (self.unit, self.parent) {
            (BlockUnit::Property, _) => {
                outline
                    .written()
                    .find(|(_, node)| node.kind == Kind::Frontmatter)?
                    .0
            }
            (_, Some(_)) => {
                outline
                    .written()
                    .find(|(_, node)| node.kind == Kind::Item)?
                    .0
            }
            (_, None) => ROOT,
        };
        let children = outline
            .node(container)
            .children
            .iter()
            .filter(|&&child| !outline.node(child).is_blank())
            .collect::<Vec<_>>();
        match children.as_slice() {
            [only] => Some(flat(&outline.excerpt(**only).1)),
            _ => None,
        }
    }
}

fn split(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// A line that is no part of a list.
fn is_prose(line: &str) -> bool {
    !is_blank(line)
        && !line.starts_with([' ', '\t'])
        && markdown::after_list_marker(line, 0).is_none()
}

fn leading(text: &str) -> &str {
    &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
}

fn range(block: &Excerpt, len: usize) -> (usize, usize) {
    let start = (block.line - 1).min(len);
    (start, (start + block.text.lines().count()).min(len))
}

/// The lines of a block with `indent` in place of its own.
fn written(block: &str, indent: &str, ending: &str) -> String {
    let own = leading(block);
    block
        .lines()
        .map(|line| match line.strip_prefix(own) {
            Some(rest) if !is_blank(line) => format!("{indent}{rest}{ending}"),
            _ => format!("{line}{ending}"),
        })
        .collect()
}

/// A block as if it were not nested.
fn flat(block: &str) -> String {
    let text = written(&block.replace("\r\n", "\n"), "", "\n");
    text.strip_suffix('\n').unwrap_or(&text).to_string()
}

/// A note that did not end in a newline still does not.
fn like_the_end_of(text: &str, mut out: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        out.truncate(out.trim_end_matches(['\r', '\n']).len());
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::native::{note_tasks, vault_block_merge::blocks};

    fn settings() -> NoteTaskSettings {
        note_tasks::read_settings(Path::new("/nonexistent-bob-vault"))
    }

    fn at(line: usize, indent: &str) -> Spot {
        Spot {
            line,
            indent: indent.to_string(),
        }
    }

    fn block(text: &str, title: &str) -> Excerpt {
        blocks(text, &settings())
            .into_iter()
            .find(|block| block.title == title)
            .unwrap_or_else(|| panic!("{title} in {text}"))
            .excerpt
    }

    #[test]
    fn a_block_goes_in_apart_from_prose_and_beside_list_rows() {
        let row = "- [ ] #task Buy string";
        for (text, line, expected) in [
            ("- a\n- b\n", 2, "- a\n- [ ] #task Buy string\n- b\n"),
            // An empty lane, with and without a blank line under it.
            (
                "## Next\n\n## Later\n",
                2,
                "## Next\n\n- [ ] #task Buy string\n\n## Later\n",
            ),
            (
                "## Next\n## Later\n",
                2,
                "## Next\n\n- [ ] #task Buy string\n\n## Later\n",
            ),
            ("## Done\n", 2, "## Done\n\n- [ ] #task Buy string\n"),
            ("- a", 2, "- a\n- [ ] #task Buy string"),
            ("", 1, "- [ ] #task Buy string\n"),
            (
                "- a\r\n- b\r\n",
                2,
                "- a\r\n- [ ] #task Buy string\r\n- b\r\n",
            ),
        ] {
            assert_eq!(insert(text, &at(line, ""), row), expected, "{text:?}");
        }
        assert_eq!(
            insert("- a\n  - b\n", &at(2, "  "), "\t- c\n\t\t- d"),
            "- a\n  - c\n  \t- d\n  - b\n",
            "the depth of the place, not of the version it came from"
        );
    }

    #[test]
    fn a_block_goes_out_without_leaving_a_gap() {
        for (text, title, expected) in [
            ("- a\n- b\n\t- c\n- d\n", "b", "- a\n- d\n"),
            ("One.\n\nTwo.\n\nThree.\n", "Two.", "One.\n\nThree.\n"),
            ("## Next\n\n- a\n\n## Later\n", "a", "## Next\n\n## Later\n"),
            ("One.\n\nTwo.\n", "Two.", "One.\n"),
            ("- a\n- b", "b", "- a"),
            ("- a\r\n- b\r\n", "a", "- b\r\n"),
            (
                "---\na: 1\nb: 2\n---\nText\n",
                "a",
                "---\nb: 2\n---\nText\n",
            ),
        ] {
            assert_eq!(
                take_out(text, &block(text, title)),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_replaced_block_keeps_its_depth_and_its_surroundings() {
        let text = "- a\n\t- b\n\t\t- c\n\t- d";
        assert_eq!(
            replace(text, &block(text, "b"), "- B\n\t- C"),
            "- a\n\t- B\n\t\t- C\n\t- d"
        );
        assert_eq!(
            replace(text, &block(text, "d"), "- D"),
            "- a\n\t- b\n\t\t- c\n\t- D"
        );
    }

    fn edit<'a>(before: &'a str, kept: &'a str, proposed: &'a str) -> Edit<'a> {
        Edit {
            unit: BlockUnit::Task,
            parent: None,
            before: Some(before),
            kept: Some(kept),
            proposed,
        }
    }

    #[test]
    fn the_other_version_replaces_only_what_it_competed_with() {
        let before = "- [ ] #task Order trays ^trays\n\t- Two sizes";
        let kept =
            "- [ ] #task Order pots ^trays\n\t- Two sizes\n\t- From the shop";
        let proposed = "- [ ] #task Order ten trays ^trays\n\t- Two sizes";
        let edit = edit(before, kept, proposed);
        let wanted =
            "- [ ] #task Order ten trays ^trays\n\t- Two sizes\n\t- From the shop";
        let reapply = |now: &str| reapply(&edit, now, &settings());
        assert_eq!(reapply(kept).as_deref(), Some(wanted));
        assert_eq!(
            reapply(&format!("{kept}\n\t- Blue")).as_deref(),
            Some(format!("{wanted}\n\t- Blue").as_str()),
            "a note added since stays"
        );
        assert_eq!(
            reapply(&kept.replace("pots", "big pots")),
            None,
            "the same words were edited since"
        );
    }

    #[test]
    fn a_line_under_a_task_and_a_property_are_reapplied_in_place() {
        let nested = Edit {
            unit: BlockUnit::Item,
            parent: Some("- [ ] #task Water the beds ^water-beds"),
            before: Some("\t- Early"),
            kept: Some("\t- After dark"),
            proposed: "\t- Before eight",
        };
        assert_eq!(
            reapply(&nested, "\t- After dark", &settings()).as_deref(),
            Some("- Before eight")
        );
        assert_eq!(
            reapply(&nested, "\t- After dark\n\t\t- Twice", &settings())
                .as_deref(),
            Some("- Before eight\n\t- Twice")
        );
        let property = Edit {
            unit: BlockUnit::Property,
            parent: None,
            before: Some("status: open"),
            kept: Some("status: held"),
            proposed: "status: done",
        };
        let now = |text: &str| reapply(&property, text, &settings());
        assert_eq!(now("status: held").as_deref(), Some("status: done"));
        assert_eq!(now("status: gone"), None);
    }

    #[test]
    fn a_task_that_came_back_without_its_notes_gets_them() {
        let lost = "- [ ] #task Order trays ^trays\n\t- Two sizes\n\t- Blue";
        let complete = |before: Option<&str>, now: &str| {
            complete(before, lost, now, &settings())
        };
        let bare = "- [*] #task Order trays ^trays";
        for before in [None, Some(lost)] {
            assert_eq!(
                complete(before, bare).as_deref(),
                Some("- [*] #task Order trays ^trays\n\t- Two sizes\n\t- Blue")
            );
        }
        let whole = complete(Some(lost), &format!("{bare}\n\t- Blue\n\t- New"))
            .expect("both have notes");
        for line in ["- Two sizes", "- Blue", "- New"] {
            assert_eq!(whole.matches(line).count(), 1, "{whole}");
        }
    }

    #[test]
    fn counts_follow_a_task_that_comes_or_goes() {
        let counts = |open: usize, next: &str| {
            format!("[`⚪ {open} open`](#Tasks) · {next} · `🔴 0 blocked` · `🟢 0 done/canceled`")
        };
        let next = "[`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress)";
        let note = format!(
            "## Tasks\n{}\n\n- [ ] #task Buy string ^string\n\n### Next & In Progress\n\n- [*] #task Water ^water\n",
            counts(1, next)
        );
        let with = insert(&note, &at(5, ""), "- [ ] #task Rake ^rake");
        let refreshed = refresh_groups(&note, with, &settings());
        assert!(refreshed.contains("⚪ 2 open"), "{refreshed}");
        let without = take_out(&refreshed, &block(&refreshed, "Rake"));
        assert_eq!(refresh_groups(&refreshed, without, &settings()), note);

        let plain = "## Tasks\n\n- [ ] #task Rake ^rake\n";
        assert_eq!(
            refresh_groups("", plain.to_string(), &settings()),
            plain,
            "a note without counts gets none"
        );
    }

    #[test]
    fn a_lane_comes_back_with_the_task_it_went_with() {
        let area = "---\ntype: \"[[area]]\"\n---\n";
        let empty =
            format!("{area}\n## Tasks\n\n- [ ] #task Buy string ^string\n");
        let added = format!("{empty}- [*] #task Water ^water\n");
        let grouped = refresh_groups(&empty, added, &settings());
        assert!(
            grouped.ends_with(
                "### Next & In Progress\n\n- [*] #task Water ^water\n"
            ),
            "{grouped}"
        );
        assert!(grouped.contains("🔵 1 next/wip"), "{grouped}");
        let without = take_out(&grouped, &block(&grouped, "Water"));
        assert_eq!(refresh_groups(&grouped, without, &settings()), empty);
    }

    #[test]
    fn an_idea_note_takes_a_task_back_and_is_never_grouped() {
        let ideas = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\
            \n## Tasks\n\n### P2\n\n- [?] #task Kite [p:: 2] ^kite\n";
        assert!(is_task_home(ideas));
        let (with, _) = crate::native::capture::insert_task_line(
            ideas,
            "- [*] #task Water ^water",
        );
        assert_eq!(refresh_groups(ideas, with.clone(), &settings()), with);
    }

    #[test]
    fn only_a_section_without_blocks_is_empty() {
        let text = "## Next\n\n- a\n\n## Later\n\n## Done\n";
        let is_empty = |line| is_empty_section(text, line, &settings());
        assert!(!is_empty(1));
        assert!(is_empty(5));
        assert!(is_empty(7));
        assert!(!is_empty(3), "not a heading");
    }
}
