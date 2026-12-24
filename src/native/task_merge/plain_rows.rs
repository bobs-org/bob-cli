//! Copied checkbox rows as plain bullets.
//!
//! Records and prose notes hold no checkboxes, so a merge drops the box from
//! each row it copies there. It uses the test that `bob records check` uses
//! to find one.

use super::super::{
    collect_done::split_line_ending,
    markdown,
    note_stamp::strip_note_stamp,
    note_tasks::{self, NoteTaskSettings},
    notebooks::rules::is_checkbox_line,
    req_instants::{note_line_from_req, req_birth},
    task_dependencies::inline_code_spans,
};

/// Rewrite every live checkbox row of one copied block, and count them.
/// Fenced code keeps its bytes. `is_task_row` spots a copied `#task` row.
pub(super) fn drop_checkboxes(
    block: &str,
    settings: &NoteTaskSettings,
    is_task_row: impl Fn(&str) -> bool,
) -> (String, usize) {
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let logical: Vec<&str> =
        lines.iter().map(|line| split_line_ending(line).0).collect();
    let fenced = markdown::fenced_lines(&logical, 0..logical.len());
    let mut updated = String::with_capacity(block.len());
    let mut count = 0;
    for (index, line) in lines.iter().enumerate() {
        let (content, ending) = split_line_ending(line);
        if fenced.contains(&index) || !is_checkbox_line(content) {
            updated.push_str(line);
            continue;
        }
        count += 1;
        let mut row = plain_row(content, settings, &is_task_row);
        // `- [ ] [x] note` holds a second box once the first is gone.
        while is_checkbox_line(&row) {
            row = plain_row(&row, settings, &is_task_row);
        }
        updated.push_str(&row);
        updated.push_str(ending);
    }
    (updated, count)
}

/// One checkbox row without its box: `- [ ] x` and `- [x] x` become `- x`,
/// and `- [-] x` becomes `- ~~x~~`. A `#task` row keeps its cleaned title. A
/// requirement's birth minute becomes the date that note rows carry.
fn plain_row(
    line: &str,
    settings: &NoteTaskSettings,
    is_task_row: &impl Fn(&str) -> bool,
) -> String {
    let Some(open) = line.find('[') else {
        return line.to_string();
    };
    let prefix = line[..open].trim_end();
    let mut inside = line[open + 1..].chars();
    let status = inside.next();
    let body = inside.as_str().strip_prefix(']').unwrap_or_default().trim();
    let text = if is_task_row(line) {
        note_tasks::clean_title(body, &settings.global_filter, None)
    } else {
        note_line_from_req("", body, req_birth(line).ok().flatten())
    };
    let text = if status == Some('-') {
        strike(&text)
    } else {
        text
    };
    if text.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} {text}")
    }
}

/// Strike a cancelled row through, leaving a leading note date readable.
fn strike(text: &str) -> String {
    let note = strip_note_stamp(text);
    let date = text.strip_suffix(note).unwrap_or_default();
    let code = inline_code_spans(note);
    // A strike cannot hold another one.
    let mut plain = String::with_capacity(note.len());
    let mut cursor = 0;
    for (index, marker) in note.match_indices("~~") {
        if code.iter().any(|span| span.contains(&index)) {
            continue;
        }
        plain.push_str(&note[cursor..index]);
        cursor = index + marker.len();
    }
    plain.push_str(&note[cursor..]);
    let plain = plain.trim();
    if plain.is_empty() {
        text.to_string()
    } else {
        format!("{date}~~{plain}~~")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn plain(block: &str) -> (String, usize) {
        let settings = note_tasks::read_settings(Path::new("/nonexistent"));
        drop_checkboxes(block, &settings, |line| line.contains("#task"))
    }

    #[test]
    fn each_checkbox_form_becomes_a_plain_bullet() {
        for (row, expected) in [
            ("- [ ] open", "- open"),
            ("  - [x] done", "  - done"),
            ("\t* [X] done", "\t* done"),
            ("+ [/] started", "+ started"),
            ("- [-] dropped", "- ~~dropped~~"),
            ("- [-] was ~~half~~ dropped", "- ~~was half dropped~~"),
            ("- [-] keep `~~` here", "- ~~keep `~~` here~~"),
            ("3. [ ] third", "3. third"),
            ("4) [-] fourth", "4) ~~fourth~~"),
            ("-[ ] tight", "- tight"),
            ("- [ ]", "-"),
            ("- [-]", "-"),
            ("- [ ] [x] twice", "- twice"),
            (
                "- [x] #task Filed it [completion:: 2026-12-01]",
                "- Filed it",
            ),
            ("- [-] #task Skipped it", "- ~~Skipped it~~"),
            (
                "- [ ] Later [created_at:: 2026-12-15T12:24]",
                "- *2026-12-15 12:24* — Later",
            ),
            (
                "- [-] Later [created_at:: 2026-12-15T12:24]",
                "- *2026-12-15 12:24* — ~~Later~~",
            ),
        ] {
            assert_eq!(plain(row), (expected.to_string(), 1), "{row}");
        }
    }

    #[test]
    fn other_lines_keep_their_bytes() {
        let block = "- Title\r\n  - [link](x)\n  - [[note]]\n  ```\n  - [ ] sample\n  ```\n  - [ ] real\r\n";
        assert_eq!(
            plain(block),
            (
                "- Title\r\n  - [link](x)\n  - [[note]]\n  ```\n  - [ ] sample\n  ```\n  - real\r\n"
                    .to_string(),
                1
            )
        );
    }
}
