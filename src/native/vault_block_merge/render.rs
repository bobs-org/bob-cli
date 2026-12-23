//! Write the planned blocks back to Markdown.

use std::collections::HashSet;

use super::{
    outline::{Kind, Outline, RAW, ROOT},
    weave::{Weave, OTHER, PREFERRED},
};

pub(super) struct Rendered {
    /// The note with `\n` line endings, each line terminated.
    pub(super) text: String,
    /// Written blocks in document order.
    pub(super) order: Vec<usize>,
}

pub(super) fn render(weave: &Weave<'_>) -> Rendered {
    let mut writer = Writer {
        weave,
        touching: [PREFERRED, OTHER]
            .into_iter()
            .flat_map(|side| {
                neighbors(weave.sides[side], &weave.block_of[side])
            })
            .collect(),
        out: Rendered {
            text: String::new(),
            order: Vec::new(),
        },
        blank: None,
    };
    writer.children(ROOT, "");
    if let Some(blank) = writer.blank.take() {
        writer.lines("", &blank);
    }
    writer.out
}

/// Blocks a side wrote with no blank line between them.
fn neighbors(side: &Outline, block_of: &[usize]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut previous = None;
    for (index, node) in side.nodes.iter().enumerate().skip(1) {
        if node.is_blank() {
            previous = None;
            continue;
        }
        if let Some(previous) = previous {
            found.push((previous, block_of[index]));
        }
        previous = Some(block_of[index]);
    }
    found
}

struct Writer<'w, 'a> {
    weave: &'w Weave<'a>,
    touching: HashSet<(usize, usize)>,
    out: Rendered,
    /// Blank lines seen since the last written block. Where a block left, two
    /// runs meet; the longer one stays.
    blank: Option<String>,
}

impl Writer<'_, '_> {
    fn children(&mut self, parent: usize, indent: &str) {
        for &child in &self.weave.blocks[parent].children {
            self.block(child, indent);
        }
    }

    fn block(&mut self, index: usize, outer: &str) {
        let block = &self.weave.blocks[index];
        if block.kind == Kind::Blank {
            let longer = self.blank.as_ref().is_none_or(|blank| {
                blank.matches('\n').count() < block.text.matches('\n').count()
            });
            if longer {
                self.blank = Some(block.text.clone());
            }
            return;
        }
        if let Some(blank) = self.blank.take() {
            self.lines("", &blank);
        } else if self.needs_separator(index) {
            self.out.text.push('\n');
        }
        let indent = match block.indent.strip_prefix(RAW) {
            Some(whole) => whole.to_string(),
            None => format!("{outer}{}", block.indent),
        };
        self.lines(&indent, &block.text);
        self.out.order.push(index);
        self.children(index, &indent);
        if let Some(tail) = &block.tail {
            self.lines(&indent, tail);
        }
    }

    fn lines(&mut self, indent: &str, text: &str) {
        for line in text.split('\n') {
            match line.strip_prefix(RAW) {
                Some(whole) => self.out.text.push_str(whole),
                None => {
                    self.out.text.push_str(indent);
                    self.out.text.push_str(line);
                }
            }
            self.out.text.push('\n');
        }
    }

    /// Two blocks that neither side wrote back to back can run together, for
    /// example two paragraphs. List items never need the gap.
    fn needs_separator(&self, next: usize) -> bool {
        let Some(&previous) = self.out.order.last() else {
            return false;
        };
        if self.touching.contains(&(previous, next)) {
            return false;
        }
        let in_text = |index: usize| {
            let block = &self.weave.blocks[index];
            block.kind != Kind::Item
                && !matches!(
                    self.weave.blocks[block.parent].kind,
                    Kind::Item | Kind::Frontmatter
                )
        };
        let block = &self.weave.blocks[next];
        let both_paragraphs = block.kind == Kind::Paragraph
            && self.weave.blocks[previous].kind == Kind::Paragraph;
        both_paragraphs
            || in_text(next)
            || (in_text(previous)
                && !matches!(
                    self.weave.blocks[previous].kind,
                    Kind::Section(_)
                ))
    }
}
