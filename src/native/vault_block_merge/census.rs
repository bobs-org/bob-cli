//! The tasks of one note as separate blocks, so a finished merge can be
//! compared with both of its parents across notes.

use super::{
    anchor,
    outline::{Kind, Outline, RAW},
    Anchor, Excerpt, NoteTaskSettings,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct TaskBlock {
    pub(in crate::native) id: Option<String>,
    pub(in crate::native) title: String,
    /// The whole block, nested tasks included.
    pub(in crate::native) excerpt: Excerpt,
    pub(in crate::native) anchor: Anchor,
    /// The task's own lines, trimmed. Nested tasks are counted on their own
    /// and rows Bob generates are left out.
    pub(in crate::native) lines: Vec<String>,
    /// Position in the list of the task this one is nested under.
    pub(in crate::native) parent: Option<usize>,
}

pub(in crate::native) struct Census {
    pub(in crate::native) tasks: Vec<TaskBlock>,
    /// Every authored line of the note, trimmed, in order.
    pub(in crate::native) lines: Vec<String>,
}

pub(in crate::native) fn census(
    text: &str,
    settings: &NoteTaskSettings,
) -> Census {
    let text = text.replace("\r\n", "\n").replace(RAW, "\u{fffd}");
    let outline = Outline::parse(&text, settings);
    let mut tasks: Vec<TaskBlock> = Vec::new();
    let mut lines = Vec::new();
    // Per node: the innermost task it belongs to, and whether Bob generates
    // the row. A generated lane heading still holds authored tasks.
    let mut owner = vec![None; outline.len()];
    let mut generated = vec![false; outline.len()];
    for (index, node) in outline.written() {
        let above = outline.node(node.parent);
        owner[index] = owner[node.parent];
        generated[index] = node.is_generated()
            || (generated[node.parent]
                && !matches!(above.kind, Kind::Section(_)));
        if node.is_task() {
            let (line, text) = outline.excerpt(index);
            tasks.push(TaskBlock {
                id: node.block_id.clone(),
                title: node.title.clone(),
                excerpt: Excerpt { line, text },
                anchor: anchor(&outline, index),
                lines: Vec::new(),
                parent: owner[index],
            });
            owner[index] = Some(tasks.len() - 1);
        }
        if generated[index] {
            continue;
        }
        let own = node
            .text
            .lines()
            .chain(node.tail.as_deref())
            .map(|line| line.trim_matches([RAW, ' ', '\t']).to_string())
            .filter(|line| !line.is_empty());
        for line in own {
            if let Some(task) = owner[index] {
                tasks[task].lines.push(line.clone());
            }
            lines.push(line);
        }
    }
    Census { tasks, lines }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::native::note_tasks;

    fn read(text: &str) -> Census {
        let settings =
            note_tasks::read_settings(Path::new("/nonexistent-bob-vault"));
        census(text, &settings)
    }

    #[test]
    fn a_task_owns_its_lines_and_not_those_of_a_nested_task() {
        let found = read(
            "## Tasks\n[`⚪ 0 open`](#Tasks) · \
             [`🔵 2 next/wip`](#Tasks#Next%20&%20In%20Progress) · \
             `🔴 0 blocked` · `🟢 0 done/canceled`\n\n### Next & In Progress\n\n\
             - [*] #task Mend the fence ^mend\n\
             \t- 🧱 **BLOCKS:** [[#^paint]]\n\
             \t- Two posts\n\
             \t- [ ] #task Buy nails\n\
             \t\t- Galvanised\n",
        );
        let [mend, nails] = found.tasks.as_slice() else {
            panic!("{:#?}", found.tasks);
        };
        assert_eq!(mend.id.as_deref(), Some("mend"));
        assert_eq!(
            mend.lines,
            ["- [*] #task Mend the fence ^mend", "- Two posts"]
        );
        assert!(mend.excerpt.text.ends_with("Galvanised"));
        assert_eq!(nails.parent, Some(0));
        assert_eq!(nails.lines, ["- [ ] #task Buy nails", "- Galvanised"]);
        assert_eq!(nails.anchor.headings, ["Tasks", "Next & In Progress"]);
        assert_eq!(
            found.lines,
            [
                "## Tasks",
                "- [*] #task Mend the fence ^mend",
                "- Two posts",
                "- [ ] #task Buy nails",
                "- Galvanised",
            ],
            "counts, lanes and mirrors are generated"
        );
    }
}
