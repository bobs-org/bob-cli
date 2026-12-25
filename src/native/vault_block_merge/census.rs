//! The tasks of one note as separate blocks, so a finished merge can be
//! compared with both of its parents across notes.

use super::{
    anchor,
    find::readable,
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
    let outline = Outline::parse(&readable(text), settings);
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

/// One task as two versions of a note can be compared by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct TaskText {
    /// The task's own line, without its indentation.
    pub(in crate::native) line: String,
    /// The task and everything under it, nested tasks included. Rows Bob
    /// generates, blank lines and the kind of indentation do not count.
    pub(in crate::native) whole: String,
}

pub(in crate::native) fn task_texts(
    text: &str,
    settings: &NoteTaskSettings,
) -> Vec<TaskText> {
    fn write(
        outline: &Outline,
        index: usize,
        depth: usize,
        whole: &mut String,
    ) {
        let node = outline.node(index);
        if node.is_generated() {
            return;
        }
        whole.push_str(&"\t".repeat(depth));
        whole.push_str(&node.text);
        whole.push('\n');
        for &child in &node.children {
            write(outline, child, depth + 1, whole);
        }
    }

    let outline = Outline::parse(&readable(text), settings);
    outline
        .tasks()
        .map(|(index, node)| {
            let mut whole = String::new();
            write(&outline, index, 0, &mut whole);
            TaskText {
                line: node.text.clone(),
                whole,
            }
        })
        .collect()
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

    #[test]
    fn a_task_text_changes_with_what_is_under_it_and_not_with_its_mirrors() {
        let settings =
            note_tasks::read_settings(Path::new("/nonexistent-bob-vault"));
        let whole = |note: &str| {
            let found = task_texts(note, &settings);
            assert_eq!(found[0].line, "- [*] #task Mend the fence ^mend");
            found[0].whole.clone()
        };
        let note = |rows: &str| {
            format!("## Tasks\n\n- [*] #task Mend the fence ^mend\n{rows}")
        };
        let mend = whole(&note("\t- [ ] #task Buy nails\n\t\t- Galvanised\n"));
        assert_eq!(
            mend,
            "- [*] #task Mend the fence ^mend\n\t- [ ] #task Buy nails\n\t\t- Galvanised\n"
        );
        assert_eq!(
            whole(&note(
                "\t- 🧱 **BLOCKS:** [[#^paint]]\r\n    - [ ] #task Buy nails\r\n        - Galvanised\r\n\r\n",
            )),
            mend,
            "mirrors, blank lines, line endings and spaces say nothing new"
        );
        assert_ne!(
            whole(&note("\t- [ ] #task Buy nails\n\t\t- Stainless\n")),
            mend
        );
        assert_ne!(
            whole(&note("\t- [ ] #task Buy nails\n\t- Galvanised\n")),
            mend,
            "a row under another parent is a change"
        );
    }
}
