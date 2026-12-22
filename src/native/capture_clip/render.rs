use super::{ClipMode, ClipOutput, ClipRowStyle, ClipStatus};

pub(super) fn rendered_lines(items: &[String], indent: &str) -> Vec<String> {
    items
        .iter()
        .map(|item| {
            let item =
                crate::native::task_text_escape::defuse_drawer_header(item);
            format!("{indent}- {item}")
        })
        .collect()
}

/// Clipboard text items with the site's escaping applied. Attachment and
/// snippet references are Bob-generated links and never pass through here.
fn styled_items<'a>(
    items: impl IntoIterator<Item = &'a str>,
    style: ClipRowStyle,
) -> Vec<String> {
    items
        .into_iter()
        .map(|item| match style {
            ClipRowStyle::ParentLine => item.to_string(),
            ClipRowStyle::NewAnchor => {
                crate::native::task_text_escape::escape_bullet_start_checkbox(
                    item,
                )
            }
        })
        .collect()
}

pub(super) fn inline_output(
    text: &str,
    indent: &str,
    style: ClipRowStyle,
) -> ClipOutput {
    ClipOutput {
        status: ClipStatus::Read,
        count: None,
        mode: ClipMode::Inline,
        lines: rendered_lines(&styled_items([text], style), indent),
        attachments: Vec::new(),
        snippet: None,
        snippet_preview: None,
        entries: Vec::new(),
        history: None,
        pinned: None,
    }
}

pub(super) fn lines_output(
    clipboard_lines: &[&str],
    indent: &str,
    style: ClipRowStyle,
) -> ClipOutput {
    let items = styled_items(clipboard_lines.iter().copied(), style);
    ClipOutput {
        status: ClipStatus::Read,
        count: None,
        mode: ClipMode::Lines,
        lines: rendered_lines(&items, indent),
        attachments: Vec::new(),
        snippet: None,
        snippet_preview: None,
        entries: Vec::new(),
        history: None,
        pinned: None,
    }
}
