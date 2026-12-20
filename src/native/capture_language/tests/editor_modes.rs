//! Editor mode, need, and agreement tests.

use super::super::draft::*;
use super::super::editor_model::*;
use super::super::editor_parse::*;
use super::super::markers::*;
use super::super::model::*;
use super::super::move_bullet::move_bullet_checkbox_error;
use super::super::project_tasks::*;
use super::*;

#[test]
fn editor_modes_and_needs_cover_every_marker_shape() {
    // (input, mode, route, section, block_id, needs)
    let cases: &[MarkerCase] = &[
        (
            "Body @dev+focus-123",
            EditorMode::SubBullet,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev+",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::Task],
        ),
        (
            "Body @+focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @+",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::Task],
        ),
        (
            "Body @dev+focus-123#req",
            EditorMode::SubBullet,
            Some("dev"),
            Some("req"),
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev+focus-123#",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            Some("focus-123"),
            &[Need::Drawer],
        ),
        (
            "Body @dev+#req",
            EditorMode::Incomplete,
            Some("dev"),
            Some("req"),
            None,
            &[Need::Task],
        ),
        (
            "Body @dev+#",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::Task, Need::Drawer],
        ),
        (
            "Body @+focus-123#req",
            EditorMode::Incomplete,
            None,
            Some("req"),
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @+#req",
            EditorMode::Incomplete,
            None,
            Some("req"),
            None,
            &[Need::Route, Need::Task],
        ),
        (
            "Body @+#",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::Task, Need::Drawer],
        ),
        (
            "Body @dev^focus-123",
            EditorMode::Task,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev^",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::BlockId],
        ),
        (
            "Body @^focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @^",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::BlockId],
        ),
        (
            "Body @dev^focus-123@",
            EditorMode::ProjectNote,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @^focus-123@",
            EditorMode::ProjectNote,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @dev^@",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::BlockId],
        ),
        (
            "Body @dev:focus-123@",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @:focus-123@",
            EditorMode::PomodoroProjectNote,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        // Every recognized sealed offer keeps the project-note mode while the
        // needs name what is still missing (route, ID, and/or name).
        (
            "Body @dev:@",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @:@",
            EditorMode::PomodoroProjectNote,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "Body @dev:focus-123@#bugs",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            Some("bugs"),
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev:focus-123@#",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            None,
            Some("focus-123"),
            &[Need::PomodoroName],
        ),
        (
            "Body @dev:focus-123@#\"Lit Name\"",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            Some("LIT NAME"),
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev:focus-123@#\"Lit Na",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            None,
            Some("focus-123"),
            &[Need::PomodoroName],
        ),
        (
            "Body @:focus-123@#bugs",
            EditorMode::PomodoroProjectNote,
            None,
            Some("bugs"),
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @:focus-123@#\"Lit Name\"",
            EditorMode::PomodoroProjectNote,
            None,
            Some("LIT NAME"),
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @:focus-123@#",
            EditorMode::PomodoroProjectNote,
            None,
            None,
            Some("focus-123"),
            &[Need::Route, Need::PomodoroName],
        ),
        (
            "Body @:focus-123@#\"Lit Na",
            EditorMode::PomodoroProjectNote,
            None,
            None,
            Some("focus-123"),
            &[Need::Route, Need::PomodoroName],
        ),
        (
            "Body @dev:@#bugs",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            Some("bugs"),
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @dev:@#\"Lit Name\"",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            Some("LIT NAME"),
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @dev:@#",
            EditorMode::PomodoroProjectNote,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId, Need::PomodoroName],
        ),
        (
            "Body @:@#bugs",
            EditorMode::PomodoroProjectNote,
            None,
            Some("bugs"),
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "Body @:@#",
            EditorMode::PomodoroProjectNote,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId, Need::PomodoroName],
        ),
        // Non-ASCII text before the marker shifts only the byte offsets.
        (
            "Ünï 日本 @:focus-123@#bugs",
            EditorMode::PomodoroProjectNote,
            None,
            Some("bugs"),
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @dev:focus-123",
            EditorMode::PomodoroTask,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev:focus-123#bugs",
            EditorMode::PomodoroTask,
            Some("dev"),
            Some("bugs"),
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev:focus-123#",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            Some("focus-123"),
            &[Need::PomodoroName],
        ),
        (
            "Body @dev:#bugs",
            EditorMode::Incomplete,
            Some("dev"),
            Some("bugs"),
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @dev:#",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId, Need::PomodoroName],
        ),
        (
            "Body @!dev:focus-123",
            EditorMode::PomodoroTask,
            Some("dev"),
            None,
            Some("focus-123"),
            &[],
        ),
        (
            "Body @!dev:focus-123#bugs",
            EditorMode::PomodoroTask,
            Some("dev"),
            Some("bugs"),
            Some("focus-123"),
            &[],
        ),
        (
            "Body @dev:",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @!dev",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @:focus-123",
            EditorMode::Incomplete,
            None,
            None,
            Some("focus-123"),
            &[Need::Route],
        ),
        (
            "Body @:",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "Body @dev^focus-123@#",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            Some("focus-123"),
            &[Need::PomodoroName],
        ),
        (
            "Body @dev:+",
            EditorMode::Incomplete,
            Some("dev"),
            None,
            None,
            &[Need::PomodoroId],
        ),
        (
            "Body @!",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route, Need::PomodoroId],
        ),
        (
            "Body @",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route],
        ),
        (
            "Body @#",
            EditorMode::Incomplete,
            None,
            None,
            None,
            &[Need::Route],
        ),
        (
            "Body @#Ideas",
            EditorMode::Incomplete,
            None,
            Some("Ideas"),
            None,
            &[Need::Route],
        ),
        (
            "Body @notes#",
            EditorMode::Bullet,
            Some("notes"),
            None,
            None,
            &[Need::Section],
        ),
        (
            "Body @notes#Ideas",
            EditorMode::Bullet,
            Some("notes"),
            Some("Ideas"),
            None,
            &[],
        ),
        (
            "Body @work",
            EditorMode::Task,
            Some("work"),
            None,
            None,
            &[],
        ),
        ("buy milk", EditorMode::Task, None, None, None, &[]),
        // A lone header is a note pull (§12.20): mode `note_pull` with no
        // needs, not an incomplete list.
        (
            "@route",
            EditorMode::NotePull,
            Some("route"),
            None,
            None,
            &[],
        ),
    ];

    for (raw, mode, route, section, block_id, needs) in cases {
        let parse = editor(raw);
        assert_eq!(parse.mode, *mode, "{raw}");
        assert_eq!(parse.route.as_deref(), *route, "{raw}");
        assert_eq!(parse.section.as_deref(), *section, "{raw}");
        assert_eq!(parse.block_id.as_deref(), *block_id, "{raw}");
        assert_eq!(parse.needs, needs.to_vec(), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn editor_reports_unused_project_note_pomodoro_over_the_name() {
    // A `#pomodoro` name with no ` :` task is unused until task bullets
    // can name IDs. The token-level mode stays `project_note`.
    let raw = "Finish it @cash^goog-exit@#bugs";
    let parse = editor(raw);
    assert_eq!(parse.mode, EditorMode::ProjectNote);
    assert_eq!(parse.route.as_deref(), Some("cash"));
    assert_eq!(parse.section.as_deref(), Some("bugs"));
    assert_eq!(parse.block_id.as_deref(), Some("goog-exit"));
    assert!(parse.needs.is_empty());
    assert_eq!(codes(&parse), vec!["unused_project_note_pomodoro"]);
    let diagnostic = &parse.diagnostics[0];
    assert_eq!(diagnostic.severity, Severity::Error);
    assert_eq!(
        diagnostic.message,
        unused_project_note_pomodoro_error("bugs")
    );
    let hash = raw.find('#').expect("hash");
    assert_eq!(diagnostic.range, Some((hash, raw.len())));

    // An empty name is still an incomplete state with a placeholder over
    // `#`, not an error.
    let partial = editor("Finish it @cash^goog-exit@#");
    assert_eq!(partial.mode, EditorMode::Incomplete);
    assert_eq!(partial.needs, vec![Need::PomodoroName]);
    assert!(partial.diagnostics.is_empty());
}

#[test]
fn editor_reports_project_task_ids_with_modes_spans_and_diagnostics() {
    let raw = "Finish the Google exit packet! @cash^goog-exit@#admin\n\
               - Draft the resignation memo :draft-memo\n\
               \x20 - keep it short\n\
               - Collect the equity paperwork ^equity-docs";
    let parse = editor(raw);
    assert_eq!(parse.mode, EditorMode::PomodoroProjectNote);
    assert_eq!(parse.route.as_deref(), Some("cash"));
    assert_eq!(parse.section.as_deref(), Some("admin"));
    assert_eq!(parse.block_id.as_deref(), Some("goog-exit"));
    assert!(parse.needs.is_empty());
    assert!(parse.diagnostics.is_empty());
    assert_eq!(
        parse
            .sub_bullets
            .iter()
            .map(|sub| (sub.body.as_str(), sub.task_id.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                "Draft the resignation memo",
                Some(ProjectTaskId {
                    block_id: "draft-memo".to_string(),
                    link: true,
                })
            ),
            ("keep it short", None),
            (
                "Collect the equity paperwork",
                Some(ProjectTaskId {
                    block_id: "equity-docs".to_string(),
                    link: false,
                })
            ),
        ]
    );
    // `:` spans the sigil as a link marker plus the ID; `^` spans only
    // the ID, exactly like separators elsewhere.
    let memo = raw.find(":draft-memo").expect("memo id");
    let docs = raw.find("^equity-docs").expect("docs id");
    assert!(
        ranges(&parse).contains(&(
            memo,
            memo + 1,
            SpanKind::ProjectTaskLinkMarker
        )),
        "{raw}"
    );
    assert!(
        ranges(&parse).contains(&(
            memo + 1,
            memo + ":draft-memo".len(),
            SpanKind::ProjectTaskBlockId
        )),
        "{raw}"
    );
    assert!(
        ranges(&parse).contains(&(
            docs + 1,
            docs + "^equity-docs".len(),
            SpanKind::ProjectTaskBlockId
        )),
        "{raw}"
    );
    assert!(parse.spans.iter().all(|span| span.start != docs), "{raw}");

    // A `^`-only project note keeps the `project_note` mode.
    let caret_only = editor("Finish it @cash^x@\n- Doc ^docs");
    assert_eq!(caret_only.mode, EditorMode::ProjectNote);
    assert!(caret_only.diagnostics.is_empty());

    // Every rule violation is a diagnostic with the execution message,
    // ranged over the offending token (the `#name` component for the
    // unused-`#pomodoro` rule, the second ID for duplicates).
    let cases: &[(&str, &str, String, &str, bool)] = &[
        (
            "Finish it :foo @cash^x@",
            "misplaced_project_task_id",
            misplaced_parent_task_id_error(":foo"),
            ":foo",
            false,
        ),
        (
            "Finish it @cash^x@\n- Draft\n  - nested :foo",
            "misplaced_project_task_id",
            misplaced_nested_task_id_error(":foo"),
            ":foo",
            false,
        ),
        (
            "Finish it @cash^x@\n- Draft :a_b",
            "invalid_project_task_id",
            invalid_project_task_id_charset_error("a_b"),
            ":a_b",
            false,
        ),
        (
            "Finish it @cash^x@\n- Draft :PRJ",
            "invalid_project_task_id",
            reserved_project_task_id_error("PRJ"),
            ":PRJ",
            false,
        ),
        (
            "Finish it @cash^x@\n- [x] ^foo",
            "move_bullet_checkbox",
            move_bullet_checkbox_error('x'),
            "^foo",
            false,
        ),
        (
            "Finish it @cash^x@\n- [x] Foo :foo",
            "invalid_project_task_id",
            checkbox_project_task_id_error("foo", 'x'),
            ":foo",
            false,
        ),
        (
            "Finish it @cash^x@\n- One :same\n- Two :same",
            "duplicate_project_task_id",
            duplicate_project_task_id_error("same", 2, 3),
            ":same",
            true,
        ),
        (
            "Finish it @cash^x@#bugs\n- Doc ^docs",
            "unused_project_note_pomodoro",
            unused_project_note_pomodoro_error("bugs"),
            "#bugs",
            false,
        ),
    ];
    for (raw, code, message, needle, last) in cases {
        let parse = editor(raw);
        assert_eq!(codes(&parse), vec![*code], "{raw}");
        assert_eq!(parse.diagnostics[0].message, *message, "{raw}");
        assert_eq!(parse.diagnostics[0].severity, Severity::Error, "{raw}");
        let start = if *last {
            raw.rfind(needle).expect("needle")
        } else {
            raw.find(needle).expect("needle")
        };
        assert_eq!(
            parse.diagnostics[0].range,
            Some((start, start + needle.len())),
            "{raw}"
        );
    }

    // A lone `^id` / `:id` bullet is a move, not an empty task: the
    // body stays empty, the move is recorded, and `:` links the mode.
    for (raw, mode, sigil, id) in [
        (
            "Finish it @cash^x@\n- :foo",
            EditorMode::PomodoroProjectNote,
            ':',
            "foo",
        ),
        (
            "Finish it @cash^x@\n- ^foo",
            EditorMode::ProjectNote,
            '^',
            "foo",
        ),
    ] {
        let moved = editor(raw);
        assert!(moved.diagnostics.is_empty(), "{raw}");
        assert_eq!(moved.mode, mode, "{raw}");
        assert_eq!(moved.sub_bullets.len(), 1);
        assert_eq!(moved.sub_bullets[0].body, "");
        let move_bullet =
            moved.sub_bullets[0].move_task.as_ref().expect("move");
        assert_eq!(move_bullet.sigil, sigil);
        assert_eq!(move_bullet.block_id.as_deref(), Some(id));
    }

    // A duplicate keeps the first ID and still upgrades the mode.
    let duplicate = editor("Finish it @cash^x@\n- One :same\n- Two :same");
    assert_eq!(duplicate.mode, EditorMode::PomodoroProjectNote);

    // A lone sigil ending a first-level bullet is unfinished: mode
    // `incomplete` needing `block_id`, a placeholder span over the sigil,
    // and no diagnostic.
    for (raw, sigil) in [
        ("Finish it @cash^x@\n- Draft :", ':'),
        ("Finish it @cash^x@\n- Draft ^", '^'),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.needs, vec![Need::BlockId], "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
        let start = raw.rfind(sigil).expect("sigil");
        assert!(
            ranges(&parse).contains(&(
                start,
                start + 1,
                SpanKind::InteractivePlaceholder
            )),
            "{raw}"
        );
    }

    // Outside a project-note item the lookalike stays literal text.
    let literal = editor("Fix @sase\n- ratio 3 :1");
    assert_eq!(literal.mode, EditorMode::Task);
    assert_eq!(sub_bullet_bodies(&literal.sub_bullets), vec!["ratio 3 :1"]);
    assert!(literal.sub_bullets[0].task_id.is_none());
    assert!(literal.diagnostics.is_empty());
}

#[test]
fn editor_spans_cover_every_marker_shape() {
    let cases: &[(&str, &[SpanKind])] = &[
        (
            "Body @dev+focus-123",
            &[SpanKind::SubBulletRoute, SpanKind::SubBulletBlockId],
        ),
        (
            "Body @dev+",
            &[SpanKind::SubBulletRoute, SpanKind::InteractivePlaceholder],
        ),
        (
            "Body @+focus-123",
            &[SpanKind::InteractivePlaceholder, SpanKind::SubBulletBlockId],
        ),
        ("Body @+", &[SpanKind::InteractivePlaceholder]),
        (
            "Body @dev+focus-123#req",
            &[
                SpanKind::SubBulletRoute,
                SpanKind::SubBulletBlockId,
                SpanKind::Drawer,
            ],
        ),
        (
            "Body @dev+focus-123#",
            &[
                SpanKind::SubBulletRoute,
                SpanKind::SubBulletBlockId,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @dev+#req",
            &[
                SpanKind::SubBulletRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::Drawer,
            ],
        ),
        (
            "Body @dev+#",
            &[
                SpanKind::SubBulletRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @+focus-123#req",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::SubBulletBlockId,
                SpanKind::Drawer,
            ],
        ),
        (
            "Body @+#req",
            &[SpanKind::InteractivePlaceholder, SpanKind::Drawer],
        ),
        (
            "Body @+#",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @dev^focus-123",
            &[SpanKind::TaskBlockIdRoute, SpanKind::TaskBlockId],
        ),
        (
            "Body @dev^",
            &[SpanKind::TaskBlockIdRoute, SpanKind::InteractivePlaceholder],
        ),
        (
            "Body @^focus-123",
            &[SpanKind::InteractivePlaceholder, SpanKind::TaskBlockId],
        ),
        ("Body @^", &[SpanKind::InteractivePlaceholder]),
        (
            "Body @dev^focus-123@",
            &[
                SpanKind::TaskBlockIdRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::TaskBlockId,
                SpanKind::ProjectNoteMarker,
            ],
        ),
        (
            "Body @^focus-123@",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::TaskBlockId,
                SpanKind::ProjectNoteMarker,
            ],
        ),
        (
            "Body @dev^@",
            &[
                SpanKind::TaskBlockIdRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::ProjectNoteMarker,
            ],
        ),
        (
            "Body @dev:focus-123",
            &[SpanKind::PomodoroRoute, SpanKind::PomodoroBlockId],
        ),
        (
            "Body @dev:focus-123#bugs",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::PomodoroBlockId,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev:focus-123#",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::PomodoroBlockId,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @dev^focus-123@#bugs",
            &[
                SpanKind::TaskBlockIdRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::TaskBlockId,
                SpanKind::ProjectNoteMarker,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev^focus-123@#",
            &[
                SpanKind::TaskBlockIdRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::TaskBlockId,
                SpanKind::ProjectNoteMarker,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @dev:focus-123@",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
            ],
        ),
        (
            "Body @:focus-123@",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
            ],
        ),
        (
            "Body @dev:focus-123@#bugs",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev:focus-123@#",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        // Non-ASCII body bytes shift every span by bytes, not chars.
        (
            "café @dev:focus-123@",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::ProjectNoteSeparator,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
            ],
        ),
        // Incomplete sealed offers keep route/ID/seal spans; a name keeps its
        // own span (or a trailing placeholder while it is still empty).
        (
            "Body @:focus-123@#bugs",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @:focus-123@#",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::PomodoroBlockId,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @dev:@",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::ProjectNoteOfferMarker,
            ],
        ),
        (
            "Body @dev:@#bugs",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev:@#",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @:@#bugs",
            &[
                SpanKind::InteractivePlaceholder,
                SpanKind::ProjectNoteOfferMarker,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev:#bugs",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::PomodoroName,
            ],
        ),
        (
            "Body @dev:#",
            &[
                SpanKind::PomodoroRoute,
                SpanKind::InteractivePlaceholder,
                SpanKind::InteractivePlaceholder,
            ],
        ),
        (
            "Body @!dev:focus-123",
            &[SpanKind::PomodoroRoute, SpanKind::PomodoroBlockId],
        ),
        (
            "Body @dev:",
            &[SpanKind::PomodoroRoute, SpanKind::InteractivePlaceholder],
        ),
        ("Body @!dev", &[SpanKind::PomodoroRoute]),
        (
            "Body @:focus-123",
            &[SpanKind::InteractivePlaceholder, SpanKind::PomodoroBlockId],
        ),
        ("Body @:", &[SpanKind::InteractivePlaceholder]),
        ("Body @!", &[SpanKind::InteractivePlaceholder]),
        ("Body @", &[SpanKind::InteractivePlaceholder]),
        ("Body @#", &[SpanKind::InteractivePlaceholder]),
        (
            "Body @#Ideas",
            &[SpanKind::InteractivePlaceholder, SpanKind::Section],
        ),
        (
            "Body @notes#",
            &[SpanKind::Route, SpanKind::InteractivePlaceholder],
        ),
        ("Body @notes#Ideas", &[SpanKind::Route, SpanKind::Section]),
        ("Body @work", &[SpanKind::Route]),
        ("buy milk", &[]),
    ];

    for (raw, kinds) in cases {
        let parse = editor(raw);
        assert_eq!(span_kinds(&parse), kinds.to_vec(), "{raw}");
        for span in &parse.spans {
            assert!(raw.is_char_boundary(span.start), "{raw}");
            assert!(raw.is_char_boundary(span.end), "{raw}");
            assert!(span.start < span.end, "{raw}");
        }
        for pair in parse.spans.windows(2) {
            assert!(pair[0].end <= pair[1].start, "{raw}");
        }
    }
}

#[test]
fn editor_agrees_with_execution_for_resolved_captures() {
    let inputs = [
        "buy milk",
        "buy milk @groceries",
        "@Groceries Buy Milk",
        "a @b @C",
        "@Work buy milk @home",
        "Email @home soon",
        // "@route" alone is an empty list now and refuses to execute, so
        // it cannot appear among resolved captures.
        "@bad! body @Good",
        "Do thing @Dev^Foo-Bar",
        "@Dev^Foo-Bar Do thing %s2",
        "Do thing @Dev^Foo-Bar %p2 %s1",
        "Do thing @Dev:Foo-Bar",
        "@Dev:Foo-Bar Do thing %s2",
        "Do thing @!Dev:Foo-Bar %s2",
        "Do thing @Dev:Foo-Bar#bugs",
        "@Dev:Foo-Bar#bugs Do thing %s2",
        "Do thing @!Dev:Foo-Bar#bugs %s2",
        "Do work @sase:deep-fix#c++",
        "@sase:deep-fix#c++ Do work",
        "Do work @sase:deep-fix#bob+sase",
        "Called today @Cash+Goog-Exit",
        "Called today %c @Cash+Goog-Exit",
        "Called today @Cash+Goog-Exit %s1",
        "Postgres 17 minimum @foo+bar#requirements",
        "@foo+bar#requirements Postgres 17 minimum",
        "Postgres 17 minimum @foo+bar#requirements %s1",
        "Postgres 17 minimum %c @foo+bar#requirements",
        "Postgres 17 minimum @foo+bar#q-and-a",
        "Postgres 17 minimum @foo+bar#non-goals",
        "Finish the Google exit packet! @cash^goog-exit@#admin\n- Draft the resignation memo :draft-memo\n  - keep it short\n- Collect the equity paperwork ^equity-docs",
        "Finish it\n- Draft :d @cash^x@",
        "Fix @sase\n- ratio 3 :1",
        "@Cash+Goog-Exit",
        "@Cash+Goog-Exit!",
        "Called today @Cash+Goog-Exit#bugs",
        "Called today @Cash+Goog-Exit#deep-work",
        "Some note @foo#bar",
        "@foo#bar Some note",
        "Some note @foo#",
        "@foo# Some note",
        "body %p2 %s1 %c @groceries",
        "body @groceries %c %p3 %s4",
        "Jot @notes#time:box",
        "take s:1 pill",
        "save % now",
        "body 50%",
        "remembered to bump the timeout %n",
        "paste the failing output %c #fix",
        "paste the failing output #fix %c",
        "Finish it @cash^goog-exit@",
        "x",
        "x1",
        "x1,3",
        "x3,1",
        "x!2",
        "x1,3!2",
        "x1!2",
        "x0",
        "x0!2",
        "@r:id=x",
        "@r:id=x1!2",
        "^r:id=x",
        "^r:id=x1",
        "Text @r:id=x",
        "Text @r:id=X",
        "Text @r:id=x!1",
        "+",
        "-",
        "++",
        "--",
        "+5",
        "-2",
        "++3",
        "--2",
        "  ++3  ",
        "++03",
        "=",
        "=3",
        "=-",
        "=-2",
        "=3-",
        "=2-1",
        "=0",
        "=03",
        "  =3  ",
        "=bugs",
        "=3bugs",
        "=-2bugs",
        "=#deep-work",
        "=#c++",
        "=3#c++",
        "=+#c++",
        "=bugs",
        "=xx",
        "=xa",
        "=xmas",
        "=bugs3",
        "=fix2+",
        "=bugs+2",
        "=bob+decks",
        "=bob+2fa",
    ];

    for raw in inputs {
        let executed = parse_capture_text_with_options(
            raw,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .unwrap_or_else(|error| panic!("{raw}: {error}"));
        let parse = editor(raw);
        assert_eq!(parse.body, executed.body, "{raw}");
        assert_eq!(parse.route, executed.route, "{raw}");
        let expected_mode = match &executed.kind {
            CaptureKind::Task | CaptureKind::TaskWithBlockId { .. } => {
                EditorMode::Task
            }
            CaptureKind::Transfer { destination, .. } => match destination.kind
            {
                super::super::transfer::TransferDestinationKind::Note => {
                    EditorMode::TaskMove
                }
                _ => EditorMode::TaskMerge,
            },
            CaptureKind::Bullet { .. } => EditorMode::Bullet,
            CaptureKind::Pomodoro { .. } => EditorMode::PomodoroTask,
            CaptureKind::SubBullet { .. } => EditorMode::SubBullet,
            CaptureKind::PomodoroNote => EditorMode::PomodoroNote,
            CaptureKind::ProjectNote { .. } => {
                if executed.sub_bullets.iter().any(|sub| {
                    sub.task_id.as_ref().is_some_and(|task| task.link)
                }) {
                    EditorMode::PomodoroProjectNote
                } else {
                    EditorMode::ProjectNote
                }
            }
            CaptureKind::TaskToggle { .. } => EditorMode::TaskToggle,
            CaptureKind::TaskTag { .. } => EditorMode::TaskTag,
            CaptureKind::TaskSaseBlock { .. } => EditorMode::TaskSaseBlock,
            CaptureKind::PomodoroAdjust { .. } => EditorMode::PomodoroAdjust,
            CaptureKind::PomodoroShift { .. } => EditorMode::PomodoroShift,
            CaptureKind::PomodoroSplit { .. } => EditorMode::PomodoroSplit,
            CaptureKind::PomodoroMerge { .. } => EditorMode::PomodoroMerge,
            CaptureKind::PomodoroLink { .. } => EditorMode::PomodoroLink,
            CaptureKind::PomodoroClose { .. } => EditorMode::PomodoroClose,
            CaptureKind::PomodoroPast { .. } => EditorMode::PomodoroPast,
            CaptureKind::PomodoroStart { .. } => EditorMode::PomodoroStart,
            CaptureKind::TaskComplete { .. } => EditorMode::TaskComplete,
            CaptureKind::Ref(_) => EditorMode::Ref,
            // Record claims need a route policy; routing-off execution
            // never produces one, so this arm only satisfies the match.
            CaptureKind::RecordNote { .. } => EditorMode::RecordNote,
            CaptureKind::RecordUpdate { .. } => EditorMode::RecordUpdate,
            CaptureKind::NotebookNote { .. } => EditorMode::NotebookNote,
            CaptureKind::NotebookSubNote { .. } => EditorMode::NotebookSubNote,
            CaptureKind::NotebookCreate { .. } => EditorMode::NotebookCreate,
            CaptureKind::NotePull { .. } => EditorMode::NotePull,
        };
        assert_eq!(parse.mode, expected_mode, "{raw}");
        assert_eq!(
            parse
                .sub_bullets
                .iter()
                .map(|sub| (sub.body.as_str(), sub.task_id.clone()))
                .collect::<Vec<_>>(),
            executed
                .sub_bullets
                .iter()
                .map(|sub| (sub.body.as_str(), sub.task_id.clone()))
                .collect::<Vec<_>>(),
            "{raw}"
        );
        if let CaptureKind::TaskWithBlockId { block_id } = &executed.kind {
            assert_eq!(parse.block_id.as_deref(), Some(block_id.as_str()));
        }
        if let CaptureKind::Pomodoro {
            block_id,
            pomodoro_name,
            ..
        } = &executed.kind
        {
            assert_eq!(parse.block_id.as_deref(), Some(block_id.as_str()));
            assert_eq!(
                parse.section.as_deref(),
                pomodoro_name.as_deref(),
                "{raw}"
            );
        }
        if let CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId(block_id),
            section,
        } = &executed.kind
        {
            assert_eq!(parse.block_id.as_deref(), Some(block_id.as_str()));
            assert_eq!(
                parse.section.as_deref(),
                section.as_ref().map(|selector| selector.text.as_str()),
                "{raw}"
            );
        }
        if let CaptureKind::Bullet {
            section_prefix,
            block_id,
            ..
        } = &executed.kind
        {
            assert_eq!(parse.section, *section_prefix, "{raw}");
            assert_eq!(parse.block_id, *block_id, "{raw}");
        }
        if let CaptureKind::ProjectNote {
            block_id,
            pomodoro_name,
            ..
        } = &executed.kind
        {
            assert_eq!(parse.block_id.as_deref(), Some(block_id.as_str()));
            assert_eq!(
                parse.section.as_deref(),
                pomodoro_name.as_deref(),
                "{raw}"
            );
        }
        // The close `raw` keeps the typed `=`, so parse and execution
        // agree on link forms as well as whole-item closes. Compare the
        // full selection, not only `raw`.
        if let CaptureKind::Pomodoro { close, .. } = &executed.kind {
            match close {
                Some(expected) => {
                    let actual =
                        parse.pomodoro_close.as_ref().expect("close spec");
                    assert_eq!(actual.raw, expected.raw, "{raw}");
                    assert_eq!(
                        actual.in_progress, expected.in_progress,
                        "{raw}"
                    );
                    assert_eq!(actual.complete, expected.complete, "{raw}");
                }
                None => assert!(parse.pomodoro_close.is_none(), "{raw}"),
            }
        }
        if let CaptureKind::PomodoroClose { spec } = &executed.kind {
            let actual = parse.pomodoro_close.as_ref().expect("close spec");
            assert_eq!(actual.raw, spec.raw, "{raw}");
            assert_eq!(actual.in_progress, spec.in_progress, "{raw}");
            assert_eq!(actual.complete, spec.complete, "{raw}");
        }
        if let CaptureKind::PomodoroStart {
            spec,
            pomodoro_name,
            ..
        } = &executed.kind
        {
            let actual = parse.pomodoro_start.as_ref().expect("start spec");
            assert_eq!(actual.raw, spec.raw, "{raw}");
            assert_eq!(actual.duration_units, spec.duration_units, "{raw}");
            assert_eq!(actual.offset_units, spec.offset_units, "{raw}");
            assert_eq!(
                parse.section.as_deref(),
                pomodoro_name.as_deref(),
                "{raw}"
            );
        }
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn editor_reports_pomodoro_close_modes_spans_specs_and_diagnostics() {
    // Exact whole-item closes: mode, span, and additive spec.
    for raw in ["x", "  x  "] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroClose, "{raw}");
        assert_eq!(parse.body, raw.trim(), "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        let close = parse.pomodoro_close.as_ref().expect("close spec");
        assert_eq!(close.raw, raw.trim(), "{raw}");
        assert!(
            ranges(&parse).contains(&(
                raw.find('x').expect("x"),
                raw.find('x').expect("x") + 1,
                SpanKind::PomodoroClose
            )),
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    // Close suffixes keep their link/task mode with a `pomodoro_close`
    // span and spec.
    for (raw, mode, body) in [
        ("@r:id=x", EditorMode::PomodoroLink, ""),
        ("^r:id=x", EditorMode::PomodoroLink, ""),
        ("Text @r:id=x", EditorMode::PomodoroTask, "Text"),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, mode, "{raw}");
        assert_eq!(parse.body, body, "{raw}");
        assert!(parse.pomodoro_close.is_some(), "{raw}");
        assert!(parse.pomodoro_start.is_none(), "{raw}");
        assert!(
            span_kinds(&parse).contains(&SpanKind::PomodoroClose),
            "{raw}"
        );
        assert!(
            !span_kinds(&parse).contains(&SpanKind::PomodoroStart),
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    // Selection-bearing closes report the additive spec and the list
    // spans.
    for (raw, in_progress, complete) in [
        ("x1", Some(vec![1u32]), Vec::new()),
        ("x1,3!2", Some(vec![1u32, 3]), vec![2]),
        ("x!2", None, vec![2]),
        ("x0", Some(Vec::new()), Vec::new()),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroClose, "{raw}");
        let close = parse.pomodoro_close.as_ref().expect("close spec");
        assert_eq!(close.raw, raw, "{raw}");
        assert_eq!(close.in_progress, in_progress, "{raw}");
        assert_eq!(close.complete, complete, "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    let selected = editor("x1,3!2");
    assert_eq!(
        ranges(&selected),
        vec![
            (0, 1, SpanKind::PomodoroClose),
            (1, 4, SpanKind::PomodoroCloseInProgress),
            (4, 6, SpanKind::PomodoroCloseComplete),
        ],
        "x1,3!2"
    );
    // A drop list reports its spec and a `pomodoro_close_drop` span, in
    // either `!`/`~` order.
    for (raw, in_progress, complete, drop) in [
        ("x~2", None, Vec::new(), vec![2u32]),
        ("x1~2", Some(vec![1u32]), Vec::new(), vec![2]),
        ("x1!2~3", Some(vec![1u32]), vec![2], vec![3]),
        ("x1~3!2", Some(vec![1u32]), vec![2], vec![3]),
        ("x!2~3", None, vec![2], vec![3]),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroClose, "{raw}");
        let close = parse.pomodoro_close.as_ref().expect("close spec");
        assert_eq!(close.raw, raw, "{raw}");
        assert_eq!(close.in_progress, in_progress, "{raw}");
        assert_eq!(close.complete, complete, "{raw}");
        assert_eq!(close.drop, drop, "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    let dropped = editor("x1,3!2~4");
    assert_eq!(
        ranges(&dropped),
        vec![
            (0, 1, SpanKind::PomodoroClose),
            (1, 4, SpanKind::PomodoroCloseInProgress),
            (4, 6, SpanKind::PomodoroCloseComplete),
            (6, 8, SpanKind::PomodoroCloseDrop),
        ],
        "x1,3!2~4"
    );
    let dropped_first = editor("x1~4!2");
    assert_eq!(
        ranges(&dropped_first),
        vec![
            (0, 1, SpanKind::PomodoroClose),
            (1, 2, SpanKind::PomodoroCloseInProgress),
            (2, 4, SpanKind::PomodoroCloseDrop),
            (4, 6, SpanKind::PomodoroCloseComplete),
        ],
        "x1~4!2"
    );
    // A dangling `~` is an editing state with the partial spec.
    let pending_drop = editor("x1~");
    assert_eq!(pending_drop.mode, EditorMode::Incomplete, "x1~");
    assert_eq!(pending_drop.needs, vec![Need::PomodoroCloseTask], "x1~");
    let partial_drop =
        pending_drop.pomodoro_close.as_ref().expect("partial spec");
    assert_eq!(partial_drop.in_progress, Some(vec![1]), "x1~");
    assert_eq!(partial_drop.drop, Vec::<u32>::new(), "x1~");
    assert_eq!(
        ranges(&pending_drop),
        vec![
            (0, 1, SpanKind::PomodoroClose),
            (1, 2, SpanKind::PomodoroCloseInProgress),
            (2, 3, SpanKind::InteractivePlaceholder),
        ],
        "x1~"
    );
    assert!(pending_drop.diagnostics.is_empty(), "x1~");
    // A dangling separator is an editing state with the partial spec.
    let pending = editor("x1,");
    assert_eq!(pending.mode, EditorMode::Incomplete, "x1,");
    assert_eq!(pending.needs, vec![Need::PomodoroCloseTask], "x1,");
    let partial = pending.pomodoro_close.as_ref().expect("partial spec");
    assert_eq!(partial.in_progress, Some(vec![1]), "x1,");
    assert_eq!(
        ranges(&pending),
        vec![
            (0, 1, SpanKind::PomodoroClose),
            (1, 2, SpanKind::PomodoroCloseInProgress),
            (2, 3, SpanKind::InteractivePlaceholder),
        ],
        "x1,"
    );
    assert!(pending.diagnostics.is_empty(), "x1,");
    // A malformed selection reports `invalid_pomodoro_close` with no spec.
    let duplicate = editor("x1,1");
    assert_eq!(duplicate.mode, EditorMode::PomodoroClose, "x1,1");
    assert_eq!(codes(&duplicate), vec!["invalid_pomodoro_close"], "x1,1");
    assert_eq!(duplicate.diagnostics[0].range, Some((3, 4)), "x1,1");
    assert!(duplicate.pomodoro_close.is_none(), "x1,1");
    // An inline entry on the close line is a valid close with its log.
    let shape = editor("x more");
    assert_eq!(shape.mode, EditorMode::PomodoroClose, "x more");
    assert!(shape.diagnostics.is_empty(), "x more");
    assert_eq!(shape.body, "x", "x more");
    let spec = shape.pomodoro_close.expect("x more spec");
    assert_eq!(spec.raw, "x", "x more");
    assert_eq!(spec.log.len(), 1, "x more");
    assert_eq!(spec.log[0].index, Some(1), "x more");
    assert_eq!(spec.log[0].text, "more", "x more");
    // An unnumbered bullet is a valid close with a positional entry: no
    // index span and no diagnostics.
    let child = editor("x\n- child");
    assert_eq!(child.mode, EditorMode::PomodoroClose, "x child");
    assert!(child.diagnostics.is_empty(), "x child");
    let child_spec = child.pomodoro_close.expect("x child spec");
    assert_eq!(child_spec.log.len(), 1, "x child");
    assert_eq!(child_spec.log[0].index, None, "x child");
    assert_eq!(child_spec.log[0].text, "child", "x child");
    let named = editor("@r:id#n=x");
    assert_eq!(codes(&named), vec!["invalid_pomodoro_close"], "@r:id#n=x");
    assert_eq!(named.diagnostics[0].range, Some((5, 7)), "@r:id#n=x");
    let caret_named = editor("^r:id#n=x");
    assert_eq!(caret_named.mode, EditorMode::PomodoroLink, "^r:id#n=x");
    assert_eq!(
        codes(&caret_named),
        vec!["invalid_pomodoro_close"],
        "^r:id#n=x"
    );
    assert_eq!(caret_named.diagnostics[0].range, Some((5, 7)), "^r:id#n=x");
    let scheduled = editor("Text @r:id=x %s2");
    assert_eq!(
        codes(&scheduled),
        vec!["invalid_pomodoro_close"],
        "Text @r:id=x %s2"
    );
    assert_eq!(
        scheduled.diagnostics[0].range,
        Some((13, 16)),
        "Text @r:id=x %s2"
    );
    // Prose lookalikes stay ordinary tasks with no diagnostics.
    // `=3` is now a whole-item start, not prose, and `x!` is a valid
    // wildcard close, not prose.
    for raw in [
        "== foo", "==foo", "Plan x", "= foo", "=- foo", "xx", "xa", "x-ray",
        "X", "X2",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
        assert!(parse.pomodoro_close.is_none(), "{raw}");
        assert!(parse.pomodoro_start.is_none(), "{raw}");
    }
    let defaulted = editor("x!");
    assert_eq!(defaulted.mode, EditorMode::PomodoroClose, "x!");
    assert!(defaulted.needs.is_empty(), "x!");
    assert!(defaulted.diagnostics.is_empty(), "x!");
    assert_eq!(
        defaulted.pomodoro_close.as_ref().expect("spec").complete,
        Vec::<u32>::new(),
        "x!"
    );
    assert!(
        defaulted
            .pomodoro_close
            .as_ref()
            .expect("spec")
            .complete_all
    );
    let dangling = editor("x~");
    assert_eq!(dangling.mode, EditorMode::Incomplete, "x~");
    assert_eq!(dangling.needs, vec![Need::PomodoroCloseTask], "x~");
    assert!(dangling.diagnostics.is_empty(), "x~");
    // A multi-item draft mixes an adjustment, a close, and a task.
    let mixed = parse_for_editor("+5\n\nx\n\nCall bank @Cash+");
    assert_eq!(mixed.items.len(), 3, "mixed");
    assert_eq!(mixed.items[0].mode, EditorMode::PomodoroAdjust, "mixed");
    assert_eq!(mixed.items[1].mode, EditorMode::PomodoroClose, "mixed");
    assert!(mixed.items[1].pomodoro_close.is_some(), "mixed close spec");
}

#[test]
fn editor_reports_pomodoro_start_modes_spans_specs_and_diagnostics() {
    // Exact whole-item starts: mode, span, and additive spec.
    for (raw, suffix, duration, offset) in [
        ("=", "", 5, 0),
        ("=3", "3", 3, 0),
        ("=-", "-", 5, 1),
        ("=-2", "-2", 5, 2),
        ("=3-", "3-", 3, 1),
        ("=2-1", "2-1", 2, 1),
        ("=0", "0", 0, 0),
        ("=03", "03", 3, 0),
        ("  =3  ", "3", 3, 0),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(parse.body, raw.trim(), "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        let start = parse.pomodoro_start.as_ref().expect("start spec");
        assert_eq!(start.raw, suffix, "{raw}");
        assert_eq!(start.duration_units, duration, "{raw}");
        assert_eq!(start.offset_units, offset, "{raw}");
        let token_start = raw.find('=').expect("=");
        assert!(
            ranges(&parse).contains(&(
                token_start,
                token_start + raw.trim_start().trim_end().len(),
                SpanKind::PomodoroStart
            )),
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
        assert!(parse.pomodoro_close.is_none(), "{raw}");
    }
    // Counted tokens with extra text report `invalid_pomodoro_start`
    // on the extra text, never a task.
    let shape = editor("=3 more");
    assert_eq!(shape.mode, EditorMode::PomodoroStart, "=3 more");
    assert_eq!(codes(&shape), vec!["invalid_pomodoro_start"], "=3 more");
    assert_eq!(shape.diagnostics[0].range, Some((3, 7)), "=3 more");
    assert!(shape.pomodoro_start.is_none(), "=3 more");
    let glued = editor("=3x");
    assert_eq!(codes(&glued), vec!["invalid_pomodoro_close"], "=3x");
    assert_eq!(glued.mode, EditorMode::PomodoroClose, "=3x");
    assert_eq!(glued.diagnostics[0].range, Some((0, 3)), "=3x");
    assert!(
        glued.diagnostics[0].message.contains("`3x`")
            && glued.diagnostics[0].message.contains("=3#x"),
        "=3x: {}",
        glued.diagnostics[0].message
    );
    // Exact tokens with child lines report on the child line.
    let child = editor("=\n- child");
    assert_eq!(child.mode, EditorMode::PomodoroStart, "= child");
    assert_eq!(codes(&child), vec!["invalid_pomodoro_start"], "= child");
    assert!(child.pomodoro_start.is_none(), "= child");
    // Overflow reports on the token.
    let overflow = editor("=99999999999999999999999");
    assert_eq!(overflow.mode, EditorMode::PomodoroStart, "overflow");
    assert_eq!(codes(&overflow), vec!["invalid_pomodoro_start"], "overflow");
    assert_eq!(overflow.diagnostics[0].range, Some((0, 24)), "overflow");
    // Bare tokens with prose, close shapes, and mid-body tokens stay
    // ordinary tasks.
    for raw in [
        "= foo",
        "=- foo",
        "== foo",
        "==foo",
        "Plan =3",
        "Plan ==3",
        "a=3",
        "Plan =bugs",
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
        assert!(parse.pomodoro_start.is_none(), "{raw}");
    }
    // A `@@` declaration never applies to start items.
    let declared = parse_for_editor("@@work\nFirst task\n\n=3\n");
    assert_eq!(declared.items[1].mode, EditorMode::PomodoroStart);
    assert!(declared.items[1].route.is_none());
    assert!(declared.items[1].pomodoro_start.is_some());
}

#[test]
fn editor_reports_retired_doubled_start_forms_over_the_token() {
    for raw in [
        "==",
        "==3",
        "==#deep-work",
        "==3bugs~2",
        "==3bugs",
        "==#",
        "==~",
        "==3bugs",
        "==3 more",
        "==~2,",
    ] {
        let parse = editor(raw);
        let token = raw.split_whitespace().next().unwrap_or(raw);
        let rewrite = token.strip_prefix('=').expect("doubled token");
        assert_eq!(parse.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(codes(&parse), vec!["invalid_pomodoro_start"], "{raw}");
        assert_eq!(parse.diagnostics[0].range, Some((0, token.len())), "{raw}");
        assert_eq!(parse.diagnostics[0].message,
            format!("`{token}` is retired: `=` restarts or swaps the running Pomodoro by itself; write `{rewrite}`"),
            "{raw}");
        assert_eq!(
            ranges(&parse),
            vec![(0, token.len(), SpanKind::PomodoroStart)],
            "{raw}"
        );
        assert!(parse.pomodoro_start.is_none(), "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
    }

    for (raw, rewrite) in
        [("==x", "x"), ("==X1", "x1"), ("==*", "x*"), ("==!2", "x!2")]
    {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(codes(&parse), vec!["invalid_pomodoro_start"], "{raw}");
        assert_eq!(parse.diagnostics[0].range, Some((0, raw.len())), "{raw}");
        assert_eq!(
            parse.diagnostics[0].message,
            format!("`{raw}` is not a close: close the running Pomodoro with `{rewrite}`"),
            "{raw}"
        );
    }

    // Lookalikes, bare starts with prose, and highlight text stay tasks.
    for raw in ["== foo", "==foo", "==xyz", "=== ", "==important== thing"] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Task, "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
        assert!(parse.pomodoro_start.is_none(), "{raw}");
    }
}

#[test]
fn editor_reports_named_pomodoro_start_modes_spans_and_diagnostics() {
    // Hash remains for names that need it, with the `#` in no span.
    for (raw, section, suffix, duration, offset, prefix_end, name_end) in [
        ("=#deep-work", "deep-work", "", 5, 0, 1, 11),
        ("=3#deep-work", "deep-work", "3", 3, 0, 2, 12),
        ("=-2#deep-work", "deep-work", "-2", 5, 2, 3, 13),
        ("=3#2fa", "2fa", "3", 3, 0, 2, 6),
        ("  =3#deep-work  ", "deep-work", "3", 3, 0, 2, 12),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(parse.body, raw.trim(), "{raw}");
        assert_eq!(parse.section.as_deref(), Some(section), "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        let start = parse.pomodoro_start.as_ref().expect("start spec");
        assert_eq!(start.raw, suffix, "{raw}");
        assert_eq!(start.duration_units, duration, "{raw}");
        assert_eq!(start.offset_units, offset, "{raw}");
        let token_start = raw.find('=').expect("=");
        assert_eq!(
            ranges(&parse),
            vec![
                (
                    token_start,
                    token_start + prefix_end,
                    SpanKind::PomodoroStart
                ),
                (
                    token_start + prefix_end + 1,
                    token_start + name_end,
                    SpanKind::PomodoroName
                ),
            ],
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
        assert!(parse.pomodoro_close.is_none(), "{raw}");
    }
    // Bare names skip the `#` gap: `pomodoro_start` covers `=`, then the
    // name starts at byte 1.
    for (raw, section, name_end) in [
        ("=bugs", "bugs", 5),
        ("=xx", "xx", 3),
        ("=xa", "xa", 3),
        ("=xmas", "xmas", 5),
        ("  =bugs  ", "bugs", 5),
    ] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroStart, "{raw}");
        assert_eq!(parse.body, raw.trim(), "{raw}");
        assert_eq!(parse.section.as_deref(), Some(section), "{raw}");
        assert!(parse.needs.is_empty(), "{raw}");
        let start = parse.pomodoro_start.as_ref().expect("start spec");
        assert_eq!(start.raw, "", "{raw}");
        assert_eq!(start.duration_units, 5, "{raw}");
        let token_start = raw.find('=').expect("=");
        assert_eq!(
            ranges(&parse),
            vec![
                (token_start, token_start + 1, SpanKind::PomodoroStart),
                (
                    token_start + 1,
                    token_start + name_end,
                    SpanKind::PomodoroName
                ),
            ],
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    let timed = editor("=bugs3");
    assert_eq!(timed.mode, EditorMode::PomodoroStart, "=bugs3");
    assert_eq!(timed.section.as_deref(), Some("bugs"), "=bugs3");
    assert_eq!(
        timed.pomodoro_start.as_ref().expect("spec").duration_units,
        3,
        "=bugs3"
    );
    assert_eq!(
        ranges(&timed),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (1, 5, SpanKind::PomodoroName),
            (5, 6, SpanKind::PomodoroStart),
        ],
        "=bugs3"
    );
    let trailing = editor("=bugs3");
    assert_eq!(trailing.section.as_deref(), Some("bugs"));
    assert_eq!(
        ranges(&trailing),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (1, 5, SpanKind::PomodoroName),
            (5, 6, SpanKind::PomodoroStart),
        ]
    );
    let dropped = editor("=bugs~2");
    assert_eq!(
        ranges(&dropped),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (1, 5, SpanKind::PomodoroName),
            (5, 7, SpanKind::PomodoroStartDrop),
        ],
        "=bugs~2"
    );
    let shape = editor("=deep work");
    assert_eq!(codes(&shape), vec!["invalid_pomodoro_start"], "=deep work");
    assert!(
        shape.diagnostics[0].message.contains("`=deep-work`"),
        "{}",
        shape.diagnostics[0].message
    );
    let retired = editor("=bugs@3");
    assert_eq!(codes(&retired), vec!["invalid_pomodoro_start"], "=bugs@3");
    assert!(
        retired.diagnostics[0].message.contains("write `=bugs3`"),
        "{}",
        retired.diagnostics[0].message
    );
    let dashed = editor("=3deep-work");
    assert_eq!(
        codes(&dashed),
        vec!["invalid_pomodoro_start"],
        "=3deep-work"
    );
    assert!(
        dashed.diagnostics[0].message.contains("=3#deep-work"),
        "{}",
        dashed.diagnostics[0].message
    );
    // `=<X>#` with an empty name is an editing state, never a mistake.
    for (raw, suffix, duration, offset) in
        [("=#", "", 5, 0), ("=3#", "3", 3, 0), ("  =#  ", "", 5, 0)]
    {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.body, raw.trim(), "{raw}");
        assert_eq!(parse.needs, vec![Need::PomodoroName], "{raw}");
        assert!(parse.section.is_none(), "{raw}");
        let start = parse.pomodoro_start.as_ref().expect("partial spec");
        assert_eq!(start.raw, suffix, "{raw}");
        assert_eq!(start.duration_units, duration, "{raw}");
        assert_eq!(start.offset_units, offset, "{raw}");
        let token_start = raw.find('=').expect("=");
        assert_eq!(
            ranges(&parse),
            vec![
                (
                    token_start,
                    token_start + 1 + suffix.len(),
                    SpanKind::PomodoroStart
                ),
                (
                    token_start + 1 + suffix.len(),
                    token_start + 2 + suffix.len(),
                    SpanKind::InteractivePlaceholder
                ),
            ],
            "{raw}"
        );
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    // E2 names report `invalid_pomodoro_start` over the name.
    let bad_name = editor("=#2?");
    assert_eq!(bad_name.mode, EditorMode::PomodoroStart, "=#2?");
    assert_eq!(codes(&bad_name), vec!["invalid_pomodoro_start"], "=#2?");
    assert_eq!(
        bad_name.diagnostics[0].message,
        "Pomodoro name `2?` in `=#2?` may contain only A-Z, a-z, 0-9 or `& ' ( ) + , . / -`; write spaces as `-`",
        "=#2?"
    );
    assert_eq!(bad_name.diagnostics[0].range, Some((2, 4)), "=#2?");
    assert!(bad_name.pomodoro_start.is_none(), "=#2?");
    assert_eq!(
        ranges(&bad_name),
        vec![
            (0, 1, SpanKind::PomodoroStart),
            (2, 4, SpanKind::PomodoroName),
        ],
        "=#2?"
    );
    // Hash before a bare-spellable name is now a teaching error.
    let retired_hash = editor("=#bugs");
    assert_eq!(
        codes(&retired_hash),
        vec!["invalid_pomodoro_start"],
        "=#bugs"
    );
    assert!(
        retired_hash.diagnostics[0]
            .message
            .contains("write `=bugs`"),
        "{}",
        retired_hash.diagnostics[0].message
    );
    // E4 extra text reports over the extra text, with the join hint when
    // every extra word is a valid name component.
    let shape = editor("=deep work");
    assert_eq!(shape.mode, EditorMode::PomodoroStart, "=deep work");
    assert_eq!(codes(&shape), vec!["invalid_pomodoro_start"], "=deep work");
    assert!(
        shape.diagnostics[0].message.contains("=deep-work"),
        "{}",
        shape.diagnostics[0].message
    );
    assert_eq!(shape.diagnostics[0].range, Some((6, 10)), "=deep work");
    assert!(shape.pomodoro_start.is_none(), "=deep work");
    // E4 without the hint when the extra text is not name-shaped.
    let marked = editor("=bugs +2 %s1");
    assert_eq!(codes(&marked), vec!["invalid_pomodoro_start"], "marked");
    assert!(
        !marked.diagnostics[0].message.contains("join the words"),
        "marked"
    );
    // A missing name with extra text gets the no-space E4 over the word.
    let nospace = editor("=# bugs");
    assert_eq!(codes(&nospace), vec!["invalid_pomodoro_start"], "=# bugs");
    assert_eq!(
        nospace.diagnostics[0].message,
        "write the Pomodoro name right after `#`, with no space: `=#bugs`",
        "=# bugs"
    );
    assert_eq!(nospace.diagnostics[0].range, Some((3, 7)), "=# bugs");
    // A named token with child lines reports on the child line.
    let child = editor("=bugs\n- child");
    assert_eq!(child.mode, EditorMode::PomodoroStart, "named child");
    assert_eq!(codes(&child), vec!["invalid_pomodoro_start"], "named child");
    assert_eq!(child.diagnostics[0].range, Some((6, 13)), "named child");
    assert!(child.pomodoro_start.is_none(), "named child");
    // Overflow reports on `=<X>`.
    let overflow = editor("=99999999999999999999999bugs");
    assert_eq!(codes(&overflow), vec!["invalid_pomodoro_start"], "overflow");
    assert_eq!(
        overflow.diagnostics[0].message, POMODORO_START_OVERFLOW_ERROR,
        "overflow"
    );
    assert_eq!(overflow.diagnostics[0].range, Some((0, 24)), "overflow");
    assert!(overflow.pomodoro_start.is_none(), "overflow");
    // `x#…` is a close near miss: the `x` span plus an
    // `invalid_pomodoro_close` diagnostic over `#name`.
    let close_hash = editor("x#bugs");
    assert_eq!(close_hash.mode, EditorMode::PomodoroClose, "x#bugs");
    assert_eq!(codes(&close_hash), vec!["invalid_pomodoro_close"], "x#bugs");
    assert_eq!(
        close_hash.diagnostics[0].message,
        "`x` always closes the running Pomodoro; remove `#bugs`, or write `x =bugs` to close it and then start that Pomodoro; `=bugs` swaps it in without closing the running session",
        "x#bugs"
    );
    assert_eq!(close_hash.diagnostics[0].range, Some((1, 6)), "x#bugs");
    assert_eq!(
        ranges(&close_hash),
        vec![(0, 1, SpanKind::PomodoroClose)],
        "x#bugs"
    );
    assert!(close_hash.pomodoro_close.is_none(), "x#bugs");
    let bare_hash = editor("x#");
    assert_eq!(
        bare_hash.diagnostics[0].message,
        "`x` always closes the running Pomodoro; remove `#`",
        "x#"
    );
    assert_eq!(bare_hash.diagnostics[0].range, Some((1, 2)), "x#");
    // A `@@` declaration never applies to incomplete named starts.
    let declared = parse_for_editor("@@work\nFirst task\n\n=#\n");
    assert_eq!(declared.items[1].mode, EditorMode::Incomplete);
    assert_eq!(declared.items[1].needs, vec![Need::PomodoroName]);
    assert!(declared.items[1].route.is_none());
    assert!(declared.items[1].pomodoro_start.is_some());
    // A separated marker belongs to the whole-item start and is refused;
    // the attached `=#NAME` spelling remains a named Pomodoro start.
    let separated = editor("= #foo");
    assert_eq!(separated.mode, EditorMode::PomodoroStart);
    assert_eq!(codes(&separated), vec!["type_marker_not_applicable"]);
    let attached = editor("Plan =#foo");
    assert_eq!(attached.mode, EditorMode::Task);
    assert!(attached.pomodoro_start.is_none());
}

#[test]
fn interactive_markers_are_the_only_divergence_from_execution() {
    // `bob capture` keeps these literal because no route resolves; the
    // interactive grammar reports what the picker still owes instead.
    for raw in [
        "Body @",
        "Body @#",
        "Body @#Ideas",
        "Body @:",
        "Body @:focus-123",
    ] {
        let executed = parse_capture_text_with_options(
            raw,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(executed.kind, CaptureKind::Task, "{raw}");
        assert_eq!(executed.route, None, "{raw}");
        assert_eq!(executed.body, raw, "{raw}");

        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.body, "Body", "{raw}");
        assert_eq!(parse.needs.first(), Some(&Need::Route), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }

    // These reach `bob capture`'s strict marker validation and fail it,
    // yet they are ordinary mid-typing states for an editor.
    for raw in [
        "Body @^",
        "Body @dev^",
        "Body @^focus-123",
        "Body @+",
        "Body @dev+",
        "Body @+focus-123",
        "Body @dev+id#",
        "Body @dev+#req",
        "Body @+#req",
        "Body @+#",
        "Body @dev:",
        "Body @dev:id#",
        "Body @dev:#bugs",
        "Body @!",
        "Body @!dev",
    ] {
        parse_capture_text_with_options(
            raw,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .expect_err(raw);

        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.body, "Body", "{raw}");
        assert!(!parse.needs.is_empty(), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
}

#[test]
fn pomodoro_start_suffix_reports_spec_and_non_overlapping_spans() {
    let parse = editor("Do work @sase:outline#deep=-2");
    assert_eq!(parse.mode, EditorMode::PomodoroTask);
    assert_eq!(parse.section.as_deref(), Some("deep"));
    assert_eq!(parse.block_id.as_deref(), Some("outline"));
    assert!(parse.diagnostics.is_empty());
    let start = parse.pomodoro_start.as_ref().expect("start spec");
    assert_eq!(start.raw, "-2");
    assert_eq!(start.duration_units, 5);
    assert_eq!(start.offset_units, 2);
    assert_eq!(
        ranges(&parse),
        vec![
            (8, 13, SpanKind::PomodoroRoute),
            (14, 21, SpanKind::PomodoroBlockId),
            (22, 26, SpanKind::PomodoroName),
            (26, 29, SpanKind::PomodoroStart),
        ]
    );

    let block_only = editor("Do work @sase:outline=3");
    let block_start = block_only.pomodoro_start.as_ref().expect("block start");
    assert_eq!(block_start.raw, "3");
    assert_eq!(block_start.duration_units, 3);
    assert_eq!(block_start.offset_units, 0);
    assert_eq!(
        ranges(&block_only),
        vec![
            (8, 13, SpanKind::PomodoroRoute),
            (14, 21, SpanKind::PomodoroBlockId),
            (21, 23, SpanKind::PomodoroStart),
        ]
    );

    let empty = editor("Do work @sase:outline=");
    let empty_start = empty.pomodoro_start.as_ref().expect("empty start");
    assert_eq!(empty_start.raw, "");
    assert_eq!(empty_start.duration_units, 5);
    assert_eq!(empty_start.offset_units, 0);

    // The suffix survives on incomplete markers too: the block ID is
    // still missing, but the typed start is already structured data.
    let incomplete = editor("Do work @sase:=3");
    assert_eq!(incomplete.mode, EditorMode::Incomplete);
    assert_eq!(incomplete.needs, vec![Need::PomodoroId]);
    let incomplete_start = incomplete
        .pomodoro_start
        .as_ref()
        .expect("incomplete start");
    assert_eq!(incomplete_start.raw, "3");
    assert!(incomplete.diagnostics.is_empty());

    let invalid = editor("Do work @sase:outline=3deep-work");
    assert!(invalid.pomodoro_start.is_none());
    assert_eq!(codes(&invalid), vec!["invalid_pomodoro_start"]);

    let plain = editor("Do work @sase:outline");
    assert!(plain.pomodoro_start.is_none());
    assert!(!span_kinds(&plain).contains(&SpanKind::PomodoroStart));
}

#[test]
fn caret_close_conflicts_agree_with_execution() {
    use super::super::parse_capture_text_with_options;
    // Invalid link closes with item conflicts report the conflict in both
    // execution and the editor: a conflict wins over the lexical diagnostic.
    for raw in ["^r:id=x1,1 %s2", "^r:id=x1, %s2"] {
        let execution = parse_capture_text_with_options(
            raw,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .expect_err(raw);
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::PomodoroLink, "{raw}");
        let diagnostic = parse.diagnostics.first().expect("diagnostic");
        assert_eq!(diagnostic.message, execution, "{raw}");
        assert!(
            execution.contains("cannot be combined with %s"),
            "{raw}: {execution}"
        );
    }
    let child = "^r:id=x1,1\n- detail";
    let execution = parse_capture_text_with_options(
        child,
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect_err(child);
    let parse = editor(child);
    let diagnostic = parse.diagnostics.first().expect("diagnostic");
    assert_eq!(diagnostic.message, execution, "{child}");
    assert!(
        execution.contains("authored child bullets"),
        "{child}: {execution}"
    );
}

#[test]
fn editor_keeps_equals_wording_off_caret_tokens_without_plus() {
    use super::super::markers::*;
    for raw in ["Do thing @dev^foo=3", "Do thing @dev^foo=x"] {
        let parse = editor(raw);
        assert_eq!(codes(&parse), vec!["invalid_task_block_id"], "{raw}");
        assert_eq!(parse.diagnostics[0].message, TASK_BLOCK_ID_ERROR, "{raw}");
    }
    let parse = editor("Finish it @cash^goog-exit@=3");
    assert_eq!(
        codes(&parse),
        vec!["invalid_project_note_marker"],
        "{parse:?}"
    );
    assert_eq!(
        parse.diagnostics[0].message,
        POMODORO_START_PROJECT_NOTE_ERROR
    );
    let parse = editor("Finish it @cash^goog-exit@#bugs=x");
    assert_eq!(
        codes(&parse),
        vec!["invalid_project_note_marker"],
        "{parse:?}"
    );
    assert_eq!(
        parse.diagnostics[0].message,
        POMODORO_CLOSE_PROJECT_NOTE_ERROR
    );
}

#[test]
fn editor_rejects_checkbox_only_project_task_ids_over_the_id_token() {
    // A checkbox before a lone move token refuses the move, not the
    // old empty-body error: the line is move-shaped first.
    for (raw, status) in [
        ("Finish it @cash^x@\n- [x] ^foo", 'x'),
        ("Finish it @cash^x@\n- [ ] ^foo", ' '),
    ] {
        let parse = editor(raw);
        assert_eq!(codes(&parse), vec!["move_bullet_checkbox"], "{raw}");
        assert_eq!(
            parse.diagnostics[0].message,
            move_bullet_checkbox_error(status),
            "{raw}"
        );
        let needle = raw.rsplit(' ').next().expect("id token");
        let start = raw.rfind(needle).expect("needle");
        assert_eq!(
            parse.diagnostics[0].range,
            Some((start, start + needle.len())),
            "{raw}"
        );
    }
}

#[test]
fn editor_reports_task_link_queries_as_incomplete() {
    // Every claimed shape reports the Design's incomplete outcome: empty
    // body, no route/section/block ID, no diagnostics, and one need.
    for raw in [":", ":dee", "  :dee", ":déjà"] {
        let parse = editor(raw);
        assert_eq!(parse.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parse.body, "", "{raw}");
        assert_eq!(parse.needs, vec![Need::TaskLink], "{raw}");
        assert!(parse.route.is_none(), "{raw}");
        assert!(parse.section.is_none(), "{raw}");
        assert!(parse.block_id.is_none(), "{raw}");
        assert!(parse.diagnostics.is_empty(), "{raw}");
    }
    // A batch judges each item alone: the query item stays incomplete
    // while its neighbor stays a task.
    let batch = parse_for_editor("Buy milk\n\n:dee");
    assert_eq!(batch.items.len(), 2, "batch");
    assert_eq!(batch.items[0].mode, EditorMode::Task, "batch");
    assert_eq!(batch.items[1].mode, EditorMode::Incomplete, "batch");
    assert_eq!(batch.items[1].needs, vec![Need::TaskLink], "batch");
    assert_eq!(batch.items[1].body, "", "batch");
    // A `@@` declaration never applies to a query item.
    let declared = parse_for_editor("@@work\n\n:dee");
    assert_eq!(declared.items.len(), 1, "declared");
    assert_eq!(declared.items[0].mode, EditorMode::Incomplete, "declared");
    assert_eq!(declared.items[0].needs, vec![Need::TaskLink], "declared");
    assert!(declared.items[0].route.is_none(), "declared");
    assert!(declared.items[0].diagnostics.is_empty(), "declared");
}

#[test]
fn editor_holds_unused_pomodoro_while_a_colon_id_is_unfinished() {
    let pending = editor("Finish it @cash^x@#admin\n- Draft :");
    assert_eq!(pending.mode, EditorMode::Incomplete);
    assert_eq!(pending.needs, vec![Need::BlockId]);
    assert!(pending.diagnostics.is_empty(), "{pending:?}");

    let lone_caret = editor("Finish it @cash^x@#admin\n- Draft ^");
    assert_eq!(lone_caret.mode, EditorMode::Incomplete);
    assert_eq!(lone_caret.needs, vec![Need::BlockId]);
    assert_eq!(
        codes(&lone_caret),
        vec!["unused_project_note_pomodoro"],
        "{lone_caret:?}"
    );
}

#[test]
fn editor_reports_task_complete_modes_needs_and_diagnostics() {
    // Queries report `incomplete` needing `task_complete`.
    for raw in ["!", "!fix", "!sase:", "!\"Shopping List"] {
        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::Incomplete, "{raw}");
        assert_eq!(parsed.needs, vec![Need::TaskComplete], "{raw}");
        assert!(parsed.diagnostics.is_empty(), "{raw}");
    }

    // Complete tokens report `task_complete` with the block ID.
    let complete = editor("!sase:fix-flaky");
    assert_eq!(complete.mode, EditorMode::TaskComplete);
    assert_eq!(complete.block_id.as_deref(), Some("fix-flaky"));
    assert!(complete.needs.is_empty());
    assert!(complete.diagnostics.is_empty());

    // Claimed invalid items keep `task_complete` with the diagnostic,
    // like a padded `^route:id` keeps `pomodoro_link`.
    for raw in [
        "!sase:fix-flaky more",
        "!sase:fix-flaky=x",
        "!sase:a !sase:b",
    ] {
        let parsed = editor(raw);
        assert_eq!(parsed.mode, EditorMode::TaskComplete, "{raw}");
        assert_eq!(codes(&parsed), vec!["invalid_task_complete"], "{raw}");
    }

    // Prose rows never claim.
    for raw in ["!wow this works", "Wow!", "Buy milk !sase:x", "!!"] {
        let parsed = editor(raw);
        assert_ne!(parsed.mode, EditorMode::TaskComplete, "{raw}");
        assert_ne!(parsed.needs, vec![Need::TaskComplete], "{raw}");
        assert_eq!(codes(&parsed), Vec::<&str>::new(), "{raw}");
    }
}

#[test]
fn editor_reports_pomodoro_past_mode() {
    let parsed = editor("x=3");
    assert_eq!(parsed.mode, EditorMode::PomodoroPast);
    assert_eq!(parsed.section.as_deref(), None);
    assert!(parsed.pomodoro_past.is_some());
    assert!(parsed.diagnostics.is_empty());
    let named = editor("x=fix3");
    assert_eq!(named.mode, EditorMode::PomodoroPast);
    assert_eq!(named.section.as_deref(), Some("FIX"));
    let led = editor("x=3fix");
    assert_eq!(led.mode, EditorMode::PomodoroPast);
    assert_eq!(led.section.as_deref(), Some("FIX"));
}
