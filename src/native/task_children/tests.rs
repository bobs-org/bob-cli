use std::path::Path;

use super::*;

#[test]
fn classifies_managed_links_logs_drawers_and_nested_tasks() {
    for (line, expected) in [
        (
            "\t- ⛓️ **DEPENDS ON:** [[#^prep]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::DependsOn),
        ),
        (
            "\t- 🧱 **BLOCKS:** [[#^dependent]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::Blocks),
        ),
        (
            "\t- 🧱 **MOVED:** [[#^dependent]] → [[#^target]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::Moved),
        ),
        (
            "\t- 🧱 **MOVED:** [[#^d]] →",
            TaskChildKind::ManagedLink(ManagedLinkKind::Moved),
        ),
        (
            "\t- 🪢 **LINKS:** [[#^related]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::Links),
        ),
        (
            "\t- 🪢 **LINKED FROM:** [[other#^related]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::LinkedFrom),
        ),
        (
            "\t- 🧩 **Sub-projects:** [[Child]]",
            TaskChildKind::ManagedLink(ManagedLinkKind::SubProjects),
        ),
        (
            "\t- 🗓️ **SCHEDULE LOG**",
            TaskChildKind::ManagedLog(ManagedLogKind::Schedule),
        ),
        (
            "\t- 🛠️ **WORK LOG**",
            TaskChildKind::ManagedLog(ManagedLogKind::Work),
        ),
        (
            "\t- 🥀 **ROTTEN LOG**",
            TaskChildKind::ManagedLog(ManagedLogKind::Rotten),
        ),
        (
            "\t- 📬 **REOPEN LOG**",
            TaskChildKind::ManagedLog(ManagedLogKind::Reopen),
        ),
        (
            "\t- ❌ **CANCEL LOG**",
            TaskChildKind::ManagedLog(ManagedLogKind::Cancel),
        ),
        (
            "\t- 🅰️ **ANSWER:** *2026-12-22 19:30* — Yes.",
            TaskChildKind::Answer,
        ),
        ("\t- \u{1F170} **ANSWER:**", TaskChildKind::Answer),
        ("\t- **ANSWER:** Yes.", TaskChildKind::Authored),
        (
            "\t- ⚠️ AGENT: busy · wait",
            TaskChildKind::Warning(WarningKind::Agent),
        ),
        (
            "\t- ⚠️ **GMAIL ROUTE:** `#/x` unknown note",
            TaskChildKind::Warning(WarningKind::GmailRoute),
        ),
        (
            "\t- ⚠️ **KEEP ROUTE:** No project",
            TaskChildKind::Warning(WarningKind::KeepRoute),
        ),
        ("\t- ⚠️ Careful", TaskChildKind::Authored),
        ("\t- ⚠️ AGENT busy", TaskChildKind::Authored),
        (
            "\t- [[mail/2026/thread.md|✉️ Reply thread]]",
            TaskChildKind::Wire,
        ),
        ("\t- [[/mail/2026/thread.md]]", TaskChildKind::Wire),
        (
            "\t- **Requirements**",
            TaskChildKind::Drawer {
                title: "Requirements".to_string(),
            },
        ),
        (
            "\t- [ ] #task Nested",
            TaskChildKind::NestedTask { open: true },
        ),
        (
            "\t- [x] #task Closed",
            TaskChildKind::NestedTask { open: false },
        ),
        ("\t- an authored note", TaskChildKind::Authored),
    ] {
        let open = match &expected {
            TaskChildKind::NestedTask { open } => Some(*open),
            _ => None,
        };
        assert_eq!(classify_task_child(line, open), expected, "{line}");
    }
}

#[test]
fn only_link_only_mail_bullets_are_managed_wires() {
    for line in [
        "\t- [[projects/one.md|✉️ Reply thread]]",
        "\t- Reply in [[mail/2026/thread.md]]",
        "\t- [[mail/2026/thread.md]] and [[mail/2026/other.md]]",
    ] {
        assert_eq!(
            classify_task_child(line, None),
            TaskChildKind::Authored,
            "{line}"
        );
    }
    assert_eq!(
        classify_task_child("\t- [ ] [[mail/2026/thread.md]]", None),
        TaskChildKind::Requirement {
            mark: task_reqs::ReqMark::Open
        }
    );

    assert!(TaskChildKind::Wire.is_managed());
    assert!(TaskChildKind::Warning(WarningKind::Agent).is_managed());
    assert!(TaskChildKind::ManagedLog(ManagedLogKind::Reopen).is_managed());
    assert!(TaskChildKind::ManagedLog(ManagedLogKind::Agent).is_managed());
}

#[test]
fn wire_recognition_uses_the_configured_gmail_folder() {
    assert_eq!(
        classify_task_child_with_filter_and_gmail_folder(
            "\t- [[archive/mail/2026/thread.md|✉️ Reply thread]]",
            None,
            "#task",
            "archive/mail",
        ),
        TaskChildKind::Wire
    );
    assert_eq!(
        classify_task_child_with_filter_and_gmail_folder(
            "\t- [[mail/2026/thread.md|✉️ Reply thread]]",
            None,
            "#task",
            "archive/mail",
        ),
        TaskChildKind::Authored
    );
}

#[test]
fn direct_children_exclude_grandchildren_and_fenced_examples() {
    let contents = concat!(
        "- [ ] #task Parent ^parent\n",
        "  - direct note\n",
        "    - grandchild note\n",
        "  - [x] #task Closed child ^closed\n",
        "  - ```markdown\n",
        "    - not a child\n",
        "  - ```\n",
        "- [ ] #task Sibling ^sibling\n",
    );
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    let scan = note_tasks::scan(contents, &settings);
    let parent = scan.tasks().first().expect("parent task");
    let children = classify_direct_children(contents, parent, &settings);

    assert_eq!(children.len(), 2);
    assert_eq!(children[0].line_index, 1);
    assert_eq!(children[0].kind, TaskChildKind::Authored);
    assert_eq!(children[1].line_index, 3);
    assert_eq!(children[1].kind, TaskChildKind::NestedTask { open: false });
}

#[test]
fn physical_fences_hide_rows_and_never_parent_a_later_sibling() {
    use crate::native::{
        capture_drawers,
        note_tasks::BlockIdLookup,
        task_anatomy::{task_anatomy, AnatomyRole},
    };
    let settings = note_tasks::read_settings(Path::new("/no-bob-vault"));
    for language in ["text", "sase"] {
        let example = format!(
            "```{language}\n- ```\n- **Fake**\n- 🪢 **LINKS:** [[#^trap]]\n- [ ] Trap\n- [ ] #task Trap #agent ^next\n```\n"
        );
        let indented = |indent: &str| {
            example
                .split_inclusive('\n')
                .map(|line| format!("{indent}{line}"))
                .collect::<String>()
        };
        let source = [
            &example,
            "- [ ] #task Owner ^owner\n",
            &indented("  "),
            "\t- [ ] Actual req\n\t- **Notes**\n",
            &indented("\t\t"),
            "\t\t- Actual note\n",
            "\t- 🪢 **LINKS:** [[#^next]]\n",
            "- [ ] #task Next #agent ^next\n",
        ]
        .concat()
        .replace('\n', "\r\n");
        let scan = note_tasks::scan(&source, &settings);
        let [owner, next] = scan.tasks() else {
            panic!("{scan:#?}")
        };
        assert_eq!(scan.by_block_id("next"), BlockIdLookup::Found(next));
        assert_eq!(
            note_tasks::unique_capture_task_line(&source, &settings, "next"),
            Some("- [ ] #task Next #agent ^next")
        );
        assert_eq!(
            &source[owner.block_end..],
            "- [ ] #task Next #agent ^next\r\n"
        );
        let children = classify_direct_children(&source, owner, &settings);
        if language == "sase" {
            assert!(matches!(
                &children[..],
                [
                    ClassifiedTaskChild {
                        kind: TaskChildKind::SaseBlock,
                        ..
                    },
                    ClassifiedTaskChild {
                        kind: TaskChildKind::Requirement { .. },
                        ..
                    },
                    ClassifiedTaskChild {
                        kind: TaskChildKind::Drawer { .. },
                        ..
                    },
                    ClassifiedTaskChild {
                        kind: TaskChildKind::ManagedLink(
                            ManagedLinkKind::Links
                        ),
                        ..
                    },
                ]
            ));
        } else {
            assert!(matches!(
                &children[..],
                [
                    ClassifiedTaskChild {
                        kind: TaskChildKind::Requirement { .. },
                        ..
                    },
                    ClassifiedTaskChild {
                        kind: TaskChildKind::Drawer { .. },
                        ..
                    },
                    ClassifiedTaskChild {
                        kind: TaskChildKind::ManagedLink(
                            ManagedLinkKind::Links
                        ),
                        ..
                    },
                ]
            ));
        }
        let drawers = capture_drawers::drawers(&source, owner);
        assert_eq!(drawers.len(), 1);
        assert_eq!(drawers[0].entry_count, 1);
        assert_eq!(
            capture_drawers::drawer_last_entry_text(&source, &drawers[0])
                .as_deref(),
            Some("Actual note")
        );
        let rows = task_anatomy(
            &source,
            &settings.global_filter,
            &settings.gmail_folder,
        );
        if language == "sase" {
            assert_eq!(
                rows.iter().map(|r| (r.role, r.depth)).collect::<Vec<_>>(),
                [
                    (AnatomyRole::SaseBlock, 1),
                    (AnatomyRole::Req, 1),
                    (AnatomyRole::Drawer, 1),
                    (AnatomyRole::Note, 2),
                    (AnatomyRole::Link, 1)
                ]
            );
        } else {
            assert_eq!(
                rows.iter().map(|r| (r.role, r.depth)).collect::<Vec<_>>(),
                [
                    (AnatomyRole::Req, 1),
                    (AnatomyRole::Drawer, 1),
                    (AnatomyRole::Note, 2),
                    (AnatomyRole::Link, 1)
                ]
            );
        }
    }
}
