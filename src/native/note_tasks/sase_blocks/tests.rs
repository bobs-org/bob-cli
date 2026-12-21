use std::path::Path;

use super::{NoteTaskScan, SaseBlock};
use crate::native::{
    markdown, note_tasks, task_status_hooks::parse_tasks_settings,
};

fn scan(text: &str) -> NoteTaskScan {
    note_tasks::scan(text, &parse_tasks_settings(Path::new("test"), None))
}

const EMPTY_PAYLOAD_SHA: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const HELLO_SHA: &str =
    "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

fn present(
    note: &NoteTaskScan,
    task: usize,
    line: usize,
    payload: &str,
    digest: &str,
) {
    present_on(note, task, line, payload, digest, None);
}

fn present_on(
    note: &NoteTaskScan,
    task: usize,
    line: usize,
    payload: &str,
    digest: &str,
    machine: Option<&str>,
) {
    assert_eq!(
        note.sase_block(task),
        &SaseBlock::Present {
            line,
            text: payload.into(),
            revision: format!("sha256:{digest}"),
            machine: machine.map(str::to_owned),
        }
    );
}

fn invalid(
    note: &NoteTaskScan,
    task: usize,
    opener: usize,
    expected: &[(usize, &str)],
) {
    let SaseBlock::Invalid { line, diagnostics } = note.sase_block(task) else {
        panic!("expected invalid, got {:?}", note.sase_block(task));
    };
    assert_eq!(*line, opener);
    assert!(diagnostics.iter().all(|d| !d.message.is_empty()));
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| (d.line, d.code))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn physical_bytes_and_logical_payload_have_different_boundaries() {
    let header = "前言\r\n- [ ] #task Example ^real\r\n";
    let raw = concat!(
        "\t12. ~~~~  SaSe\t\r\n",
        "\t\t  café 🙂\t  \r\n",
        "        \t#plan\n",
        "\r\n",
        "\t    +dev  \r\n",
        "\t\t\n",
        "        ~~~~~\t",
    );
    let text = format!("{header}{raw}");
    let note = scan(&text);
    let fence = note.sase_fences(1).next().unwrap();
    assert_eq!(fence.open_line, 2);
    assert_eq!(fence.close_line, Some(8));
    assert_eq!(fence.end_line, 9);
    assert_eq!(fence.marker.content_indent_col, 8);
    assert_eq!(fence.marker.character, b'~');
    assert_eq!(fence.marker.length, 4);
    assert_eq!(fence.container_prefix, "\t12. ");
    assert_eq!(fence.info, "  SaSe\t");
    assert_eq!(fence.bytes.start, header.len());
    assert_eq!(note.markdown.fence_at_byte(header.len() - 1), None);
    assert_eq!(note.markdown.fence_at_byte(header.len()), Some(fence));
    assert_eq!(note.markdown.fence_at_byte(text.len() - 1), Some(fence));
    assert_eq!(note.markdown.fence_at_byte(text.len()), None);
    assert_eq!(&text[fence.bytes.clone()], raw);
    assert_eq!(note.tasks()[0].block_end, text.len());
    // SHA-256 constants are from Python hashlib over the expected UTF-8.
    present(
        &note,
        1,
        3,
        "  café 🙂\t  \r\n\t#plan\n\r\n+dev  \r\n",
        "e359d3fdc9b59795151cc6fe215c762dcbaeb4ca37a7ff6c55a8082068da7851",
    );
}

#[test]
fn extra_blank_lines_tabs_and_trailing_spaces_are_significant() {
    let note = scan(concat!(
        "- [ ] #task One\n  ```sase\n  hello\n  ```\n",
        "- [ ] #task Two\n  ```sase\n  hello \n  ```\n",
        "- [ ] #task Three\n \t```sase\n    \t42\n\n\t```\n",
        "- [ ] #task Four\n  ```sase\n  first\n\n  last\n  \n  ```\n",
    ));
    present(&note, 0, 2, "hello", HELLO_SHA);
    present(
        &note,
        4,
        6,
        "hello ",
        "5e3235a8346e5a4585f8c58562f5052b8fe26a3bb122e1e96c76784964dfc461",
    );
    present(
        &note,
        8,
        10,
        "\t42\n",
        "c0d80b9a41b519da88a49c334b47e30b1d97d137806e99c35ebc5d68dbfee4d5",
    );
    present(
        &note,
        13,
        15,
        "first\n\nlast\n",
        "b0e67e17c4436751f1c4191a5de17771e6a97d3be5bde4ebbf4b808154d12e18",
    );
}

#[test]
fn only_the_configured_task_can_own_a_direct_block() {
    let text = concat!(
        "---\n```sase\n- [ ] #work YAML ^trap\n---\n",
        "> ```sase\n> - [ ] #work Quote ^trap\n> ```\n",
        "```sase\n- [ ] #work Example ^trap\n```\n",
        "- [ ] #task Default ^ordinary\n\t```sase\n\tliteral\n\t```\n",
        "- [ ] #work Parent ^p\n",
        "\t> ```sase\n\t> quoted\n\t> ```\n",
        "\t```json extra\n\tliteral\n\t```\n",
        "\t```rust\n\tliteral\n\t```\n",
        "\t- [ ] req\n\t\t```sase\n\t\t- [ ] #work Trap ^trap\n\t\t```\n",
        "\t- note\n\t  ```sase\n\t  literal\n\t  ```\n",
        "\t- **Notes**\n\t\t- ```sase\n\t\t  literal\n\t\t  ```\n",
        "\t- **WORK LOG**\n\t\t```sase\n\t\tliteral\n\t\t```\n",
        "\t- [x] #work Nested ^n\n",
        "      + ```SASE\n\t\thello\n\t\t```\n",
        "    - real sibling\n",
    );
    let mut settings = parse_tasks_settings(Path::new("test"), None);
    settings.global_filter = "#work".into();
    let note = note_tasks::scan(text, &settings);
    let [parent, nested] = note.tasks() else {
        panic!("{note:#?}")
    };
    assert!(note.hits_for("trap").is_empty());
    assert!(
        note_tasks::unique_capture_task_line(text, &settings, "trap").is_none()
    );
    assert_eq!(note.sase_block(parent.line_index), &SaseBlock::Absent);
    assert_eq!(note.markdown.fences.len(), 9);
    for f in &note.markdown.fences[..2] {
        assert_eq!(f.owner_task_line, None);
    }
    for f in &note.markdown.fences[4..8] {
        assert_eq!(f.owner_task_line, Some(parent.line_index));
        assert!(!f.is_direct_child);
    }
    present(
        &note,
        nested.line_index,
        nested.line_index + 2,
        "hello",
        HELLO_SHA,
    );
    assert_eq!(&text[nested.block_end..], "    - real sibling\n");
    assert_eq!(
        note.markdown.lines.last().unwrap().parent,
        Some(parent.line_index)
    );
}

#[test]
fn unclosed_child_quarantines_decoys_and_reprocesses_the_sibling() {
    let first = concat!(
        "- [ ] #task Parent\n",
        "  - [ ] #task Broken ^broken\n",
        "\t````sase\n",
        "\t```\n\t~~~~\n\t````suffix\n\t\t````\n",
        "\n\t- ````\n\t- [ ] #task Trap #agent ^next\n\n",
    );
    let next = "  - [ ] #task Next ^next\n    ```sase\n    hello\n    ```\n";
    let text = format!("{first}{next}");
    let note = scan(&text);
    let [_, broken, sibling] = note.tasks() else {
        panic!("{note:#?}")
    };
    assert_eq!(note.hits_for("next").len(), 1);
    assert_eq!(broken.block_end, first.len());
    let fence = note.sase_fences(1).next().unwrap();
    assert_eq!(fence.bytes.end, first.len());
    assert_eq!(fence.close_line, None);
    assert_eq!(fence.end_line, sibling.line_index);
    assert_eq!(note.markdown.lines[sibling.line_index].parent, Some(0));
    let lines: Vec<_> = text.lines().collect();
    let mask = markdown::fenced_lines(&lines, 0..lines.len());
    for (i, row) in note.markdown.lines.iter().enumerate() {
        assert_eq!(mask.contains(&i), row.fence.is_some());
        assert_eq!(row.fence == Some(0), (2..sibling.line_index).contains(&i));
    }
    invalid(&note, 1, 3, &[(3, "unclosed_sase_block")]);
    present(
        &note,
        sibling.line_index,
        sibling.line_index + 2,
        "hello",
        HELLO_SHA,
    );
}

#[test]
fn a_named_empty_fence_is_present_and_an_invalid_opener_is_not_ordinary() {
    let named = scan(concat!(
        "- [ ] #task Named\n",
        "\t```sase @Apollo\n",
        "\t```\n",
        "- [ ] #task Payload\n",
        "\t```SASE @athena\n",
        "\thello\n",
        "\t```\n",
        "- [ ] #task Extra\n",
        "\t```sase extra\n",
        "\trecipe\n",
        "\t```\n",
        "- [ ] #task Other\n",
        "\t```json extra\n",
        "\tliteral\n",
        "\t```\n",
    ));
    present_on(&named, 0, 2, "", EMPTY_PAYLOAD_SHA, Some("apollo"));
    present_on(&named, 3, 5, "hello", HELLO_SHA, Some("athena"));
    invalid(&named, 7, 9, &[(9, "invalid_sase_opener")]);
    assert_eq!(named.sase_block(11), &SaseBlock::Absent);
    assert_eq!(named.sase_fences(11).count(), 0);
}

#[test]
fn count_candidates_before_omitting_empty_or_unclosed_blocks() {
    let text = concat!(
        "- [ ] #task Empty\n\t```sase\n\t\n\t```\n",
        "- [ ] #task Duplicate\n\t```sase\n\t```\n",
        "\t- ~~~sase\n\t  hello\n\t  ~~~\n",
        "- [ ] #task Ambiguous\n ```sase\n hello\n ```\n",
        "- [ ] #task Too deep without an intervening list\n\t\t```sase\n\t\t```\n",
        "- [ ] #task Unclosed\n\t```sase",
    );
    let note = scan(text);
    assert_eq!(note.sase_block(0), &SaseBlock::Absent);
    assert_eq!(note.sase_fences(0).count(), 1);
    invalid(&note, 4, 6, &[(8, "duplicate_sase_block")]);
    assert_eq!(note.sase_fences(4).count(), 2);
    invalid(&note, 10, 12, &[(12, "ambiguous_sase_block_indent")]);
    invalid(&note, 14, 16, &[(16, "ambiguous_sase_block_indent")]);
    invalid(&note, 17, 19, &[(19, "unclosed_sase_block")]);
    assert_eq!(
        &text[note.sase_fences(17).next().unwrap().bytes.clone()],
        "\t```sase"
    );
}

#[test]
fn one_scan_serves_many_owners() {
    let text =
        "- [ ] #task Real\n\t```sase\n\t- [ ] #task Trap\n\t```\n".repeat(4096);
    let note = scan(&text);
    assert_eq!(note.tasks().len(), 4096);
    for (i, task) in note.tasks().iter().enumerate() {
        assert_eq!(task.line_index, i * 4);
        assert_eq!(note.sase_fences(task.line_index).count(), 1);
        assert!(matches!(note.sase_block(task.line_index),
            SaseBlock::Present { line, .. } if *line == i * 4 + 2));
    }
}

#[test]
fn bullet_content_is_opaque_and_exits_at_a_real_list_sibling() {
    let raw = concat!(
        "\t- ```sase\r\n",
        "\t  - ```\r\n",
        "\t  - [ ] #task Trap #agent ^trap\r\n",
        "\r\n",
    );
    let first = format!("- [ ] #task Parent\r\n{raw}");
    let text = format!("{first}\t- [ ] #task Sibling ^sibling\r\n");
    let note = scan(&text);
    invalid(&note, 0, 2, &[(2, "unclosed_sase_block")]);
    assert_eq!(
        &text[note.sase_fences(0).next().unwrap().bytes.clone()],
        raw
    );
    assert!(note.hits_for("trap").is_empty());
    assert_eq!(note.tasks().len(), 2);
    let sibling = &note.tasks()[1];
    assert_eq!(sibling.block_id.as_deref(), Some("sibling"));
    assert_eq!(note.markdown.lines[sibling.line_index].parent, Some(0));
}

#[test]
fn a_closed_fence_can_contain_unindented_plain_text() {
    let text = concat!(
        "- [ ] #task Parent\n",
        "  ```sase\nhello\n  ```\n",
        "  - real child\n\n",
        "- [ ] #task Next\n",
    );
    let note = scan(text);
    present(&note, 0, 2, "hello", HELLO_SHA);
    assert_eq!(note.tasks()[0].child_count, 2);
    assert_eq!(&text[note.tasks()[0].block_end..], "\n- [ ] #task Next\n");
}
