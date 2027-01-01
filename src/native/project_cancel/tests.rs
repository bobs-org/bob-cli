use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use chrono::NaiveDate;
use serde::Deserialize;

use super::{
    entry::{
        format_cascade_entry, newest_pristine_cascade, parse_cascade_entry,
        CascadeKind, CascadeLane,
    },
    hold::{is_pending_cascade, pending_cascade_hold_indexes},
    membership::{plan_membership, RefusalCode},
    plan_cascade, plan_restore, CascadeInput, ProjectPreEdit, RestoreInput,
};
use crate::native::{
    capture_task_toggle::set_task_line_status,
    task_cancel::DailyReadState,
    task_status_hooks::{
        fenced_lines, logical_lines, parse_tasks, FileScan, TaskStatusType,
        TasksSettings,
    },
    vault_links::NoteIndex,
};

#[derive(Debug, Deserialize)]
struct Fixture {
    stamp: String,
    today: String,
    daily_path: PathBuf,
    roots: Vec<PathBuf>,
    files: Vec<FixtureFile>,
    entry_vectors: Vec<EntryVector>,
}

#[derive(Debug, Deserialize)]
struct FixtureFile {
    path: PathBuf,
    contents: String,
}

#[derive(Debug, Deserialize)]
struct EntryVector {
    line: String,
    kind: String,
    lane: String,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/project_cancel/vectors.json"
    ))
    .expect("project cancel fixture")
}

fn settings() -> TasksSettings {
    TasksSettings {
        global_filter: "#task".to_string(),
        gmail_folder: crate::native::gmail::config::DEFAULT_FOLDER.to_string(),
        done_statuses: BTreeSet::from(['x', 'X']),
        status_types: BTreeMap::from([
            (' ', TaskStatusType::Todo),
            ('x', TaskStatusType::Done),
            ('X', TaskStatusType::Done),
            ('/', TaskStatusType::InProgress),
            ('*', TaskStatusType::OnHold),
            ('?', TaskStatusType::OnHold),
            ('-', TaskStatusType::Cancelled),
        ]),
        status_definitions: Vec::new(),
        status_settings_error: None,
    }
}

fn files(entries: &[(PathBuf, String)]) -> Vec<FileScan> {
    let settings = settings();
    entries
        .iter()
        .map(|(relative_path, contents)| FileScan {
            path: PathBuf::from("/vault").join(relative_path),
            relative_path: relative_path.clone(),
            contents: contents.clone(),
            tasks: parse_tasks(contents, &settings),
        })
        .collect()
}

fn fixture_files(value: &Fixture) -> Vec<FileScan> {
    files(
        &value
            .files
            .iter()
            .map(|file| (file.path.clone(), file.contents.clone()))
            .collect::<Vec<_>>(),
    )
}

fn index_for(files: &[FileScan]) -> NoteIndex {
    NoteIndex::from_paths(files.iter().map(|file| file.relative_path.clone()))
}

fn cascade_input<'a>(
    value: &Fixture,
    files: &'a [FileScan],
    index: &'a NoteIndex,
    daily_state: DailyReadState,
    stamp: String,
    pre_edit: Option<ProjectPreEdit>,
) -> CascadeInput<'a> {
    let settings = Box::leak(Box::new(settings()));
    CascadeInput {
        files,
        note_index: index,
        roots: value.roots.clone(),
        today: NaiveDate::parse_from_str(&value.today, "%Y-%m-%d").unwrap(),
        stamp,
        close_minute: None,
        tasks_settings: settings,
        note_settings: settings,
        daily_path: value.daily_path.clone(),
        daily_state,
        pre_edit,
    }
}

fn apply_postimages(
    files: &[FileScan],
    postimages: &BTreeMap<PathBuf, String>,
) -> Vec<FileScan> {
    files
        .iter()
        .map(|file| {
            let contents = postimages
                .get(&file.relative_path)
                .cloned()
                .unwrap_or_else(|| file.contents.clone());
            let settings = settings();
            FileScan {
                path: file.path.clone(),
                relative_path: file.relative_path.clone(),
                tasks: parse_tasks(&contents, &settings),
                contents,
            }
        })
        .collect()
}

#[test]
fn cascade_entry_vectors_are_strict_and_round_trip() {
    let value = fixture();
    let index = NoteIndex::from_paths([
        PathBuf::from("projects/parent.md"),
        PathBuf::from("projects/child.md"),
    ]);
    for vector in value.entry_vectors {
        let parsed =
            parse_cascade_entry(&vector.line).expect("valid cascade row");
        assert_eq!(
            parsed.kind,
            if vector.kind == "parent" {
                CascadeKind::Parent
            } else {
                CascadeKind::Resident
            }
        );
        assert_eq!(
            parsed.lane,
            match vector.lane.as_str() {
                "next" => Some(CascadeLane::Next),
                "in_progress" => Some(CascadeLane::InProgress),
                other => panic!("unexpected lane {other}"),
            }
        );
        let project = if vector.kind == "parent" {
            Path::new("projects/parent.md")
        } else {
            Path::new("projects/parent.md")
        };
        let formatted = format_cascade_entry(
            &parsed.stamp,
            parsed.kind,
            project,
            parsed.lane,
            &index,
        );
        assert_eq!(
            formatted,
            vector.line.trim().strip_prefix("- ").unwrap().trim()
        );
    }
    for invalid in [
        "- *2026-12-06 9:15* — 📁 project canceled · [[parent#^prj|parent]]",
        "- *2026-12-06 09:15:00* — 📁 project canceled · [[parent#^prj|parent]]",
        "- *2026-12-06T09:15* — 📁 project canceled · [[parent#^prj|parent]]",
        "- *2026-12-06 09:15* — 📁 project canceled · [[parent#^prj|parent]] trailing",
        "- *2026-12-06 09:15* — project canceled · [[parent#^prj|parent]]",
    ] {
        assert!(parse_cascade_entry(invalid).is_none(), "{invalid}");
    }
}

#[test]
fn cascade_plans_the_full_tree_and_composes_prune_and_outside_recovery() {
    let value = fixture();
    let source_files = fixture_files(&value);
    let index = index_for(&source_files);
    let daily = value
        .files
        .iter()
        .find(|file| file.path == value.daily_path)
        .unwrap()
        .contents
        .clone();
    let plan = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Present(daily),
        value.stamp.clone(),
        None,
    ))
    .expect("cascade plan");

    assert_eq!(plan.task_count, 10);
    assert_eq!(plan.next_count, 1);
    assert_eq!(plan.in_progress_count, 1);
    assert_eq!(plan.note_count, 3);
    assert_eq!(
        plan.subprojects,
        [
            PathBuf::from("projects/child.md"),
            PathBuf::from("projects/grandchild.md")
        ]
    );
    assert_eq!(plan.pomodoro_links_removed, 1);
    assert!(plan.dependents_unblocked > 0);
    assert!(plan.rows.iter().any(|row| row.gmail));
    assert!(plan.rows.iter().any(|row| row.reference));
    assert_eq!(
        plan.rows
            .iter()
            .filter(|row| row.project && row.block_id.as_deref() == Some("prj"))
            .count(),
        2
    );
    assert!(!plan
        .rows
        .iter()
        .any(|row| row.block_id.as_deref() == Some("event")));

    let parent = &plan.postimages[Path::new("projects/parent.md")];
    assert!(parent.contains("- [-] #task Draft copy"));
    assert!(parent.contains("*2026-12-06 09:15* — 📁 project canceled · [[parent#^prj|parent]] · was Next"));
    assert!(parent.contains("- [-] #task #ref Build feature"));
    assert!(!parent.contains("#prj_is_blocked"));
    assert!(parent.contains("- [ ] Keep this requirement"));
    assert!(parent.contains("- [-] #task Recurring resident"));
    assert!(parent.contains("- [-] #task Wrapper ![[other-note]]"));
    let child = &plan.postimages[Path::new("projects/child.md")];
    assert!(
        child.contains("📁 parent project canceled · [[parent#^prj|parent]]")
    );
    assert!(child.contains("📁 project canceled · [[child#^prj|child]]"));
    assert!(!plan
        .postimages
        .contains_key(Path::new("projects/done-child.md")));
    assert!(!plan
        .postimages
        .contains_key(Path::new("projects/done-grandchild.md")));
    assert!(!plan.postimages.contains_key(Path::new("other-note.md")));
    let daily = &plan.postimages[&value.daily_path];
    assert!(!daily.contains("[[projects/parent#^draft]]"));
    assert!(
        daily.contains(
            "  - Draft copy\n    - Note nested under the project task link"
        ),
        "project-cancel Pomodoro postimage:\n{daily}"
    );
    assert!(daily.contains("Keep this authored note"));
    let outside = &plan.postimages[Path::new("outside.md")];
    assert!(outside.starts_with("- [ ] #task External dependent"));
}

#[test]
fn restore_reopens_top_down_rederives_blocked_and_is_idempotent() {
    assert_restore_rederives_blocked(false);
}

/// Sync flips each cascaded project's frontmatter to `status: canceled`,
/// and on reopen it flips back to `wip` only after the restore pass. The
/// restore must still derive project blocking as reconcile will see it.
#[test]
fn restore_rederives_project_blocking_before_the_status_flip() {
    assert_restore_rederives_blocked(true);
}

fn assert_restore_rederives_blocked(status_canceled: bool) {
    let value = fixture();
    let source_files = fixture_files(&value);
    let index = index_for(&source_files);
    let daily = value
        .files
        .iter()
        .find(|file| file.path == value.daily_path)
        .unwrap()
        .contents
        .clone();
    let cascade = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Present(daily),
        value.stamp.clone(),
        None,
    ))
    .expect("cascade");
    let mut postimages = cascade.postimages.clone();
    if status_canceled {
        for path in [
            "projects/parent.md",
            "projects/child.md",
            "projects/grandchild.md",
        ] {
            let path = PathBuf::from(path);
            let current = postimages.get(&path).cloned().unwrap_or_else(|| {
                source_files
                    .iter()
                    .find(|file| file.relative_path == path)
                    .unwrap()
                    .contents
                    .clone()
            });
            assert!(current.contains("status: wip\n"), "{current}");
            postimages.insert(
                path,
                current.replacen("status: wip\n", "status: canceled\n", 1),
            );
        }
    }
    let mut restored_input_files = apply_postimages(&source_files, &postimages);
    let parent_index = restored_input_files
        .iter()
        .position(|file| file.relative_path == Path::new("projects/parent.md"))
        .unwrap();
    let root_prj = restored_input_files[parent_index]
        .tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("prj"))
        .unwrap()
        .line_index;
    let root_line = restored_input_files[parent_index]
        .contents
        .split_inclusive('\n')
        .nth(root_prj)
        .unwrap()
        .trim_end_matches(['\r', '\n']);
    let reopened = set_task_line_status(root_line, ' ')
        .unwrap()
        .replace(" [cancelled:: 2026-12-06]", "");
    let mut segments = restored_input_files[parent_index]
        .contents
        .split_inclusive('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let ending = if segments[root_prj].ends_with("\r\n") {
        "\r\n"
    } else if segments[root_prj].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    segments[root_prj] = format!("{reopened}{ending}");
    restored_input_files[parent_index].contents = segments.concat();
    restored_input_files[parent_index].tasks =
        parse_tasks(&restored_input_files[parent_index].contents, &settings());

    let task_settings = Box::leak(Box::new(settings()));
    let plan = plan_restore(RestoreInput {
        files: &restored_input_files,
        note_index: &index,
        today: NaiveDate::parse_from_str(&value.today, "%Y-%m-%d").unwrap(),
        tasks_settings: task_settings,
    });
    assert_eq!(plan.rows.len(), 10);
    assert_eq!(plan.still_blocked, 10);
    let parent = &plan.postimages[Path::new("projects/parent.md")];
    assert!(parent.contains("- [?] #task Draft copy"));
    assert!(parent.contains("#prj_is_blocked ^draft"));
    assert!(!parent.contains("CANCEL LOG"));
    let child = &plan.postimages[Path::new("projects/child.md")];
    assert!(child.contains("- [?] #task Child project"));
    assert!(child.contains("#prj_is_blocked"));
    assert!(child.contains("#prj_is_blocked ^child-work"));
    let grandchild = &plan.postimages[Path::new("projects/grandchild.md")];
    assert!(grandchild.contains("#prj_is_blocked ^prj"));
    assert!(grandchild.contains("#prj_is_blocked ^deep-work"));

    let after = apply_postimages(&restored_input_files, &plan.postimages);
    let second = plan_restore(RestoreInput {
        files: &after,
        note_index: &index,
        today: NaiveDate::parse_from_str(&value.today, "%Y-%m-%d").unwrap(),
        tasks_settings: task_settings,
    });
    assert!(second.postimages.is_empty());
    assert!(second.rows.is_empty());
}

#[test]
fn a_rescued_row_loses_only_its_pristine_residue() {
    let value = fixture();
    let source_files = fixture_files(&value);
    let index = index_for(&source_files);
    let daily = value
        .files
        .iter()
        .find(|file| file.path == value.daily_path)
        .unwrap()
        .contents
        .clone();
    let cascade = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Present(daily),
        value.stamp.clone(),
        None,
    ))
    .unwrap();
    let mut rescued_files =
        apply_postimages(&source_files, &cascade.postimages);
    let parent_index = rescued_files
        .iter()
        .position(|file| file.relative_path == Path::new("projects/parent.md"))
        .unwrap();
    rescued_files[parent_index].contents = rescued_files[parent_index]
        .contents
        .replace("- [-] #task Draft copy", "- [ ] #task Draft copy");
    rescued_files[parent_index].tasks =
        parse_tasks(&rescued_files[parent_index].contents, &settings());
    let task_settings = Box::leak(Box::new(settings()));
    let plan = plan_restore(RestoreInput {
        files: &rescued_files,
        note_index: &index,
        today: NaiveDate::parse_from_str(&value.today, "%Y-%m-%d").unwrap(),
        tasks_settings: task_settings,
    });
    assert_eq!(plan.cleared.len(), 1);
    assert_eq!(plan.cleared[0].block_id.as_deref(), Some("draft"));
    let parent = &plan.postimages[Path::new("projects/parent.md")];
    assert!(parent.contains("- [ ] #task Draft copy [id:: draft-id] ^draft"));
    assert!(!task_block(parent, "Draft copy").contains("CANCEL LOG"));
}

#[test]
fn membership_refuses_every_unsafe_tree_shape() {
    assert_refusal(
        vec![(
            PathBuf::from("root.md"),
            project(
                "- [-] #task Root ^prj\n- [ ] #task Duplicate ^prj\n",
                None,
            ),
        )],
        "root.md",
        RefusalCode::MalformedProjectTask,
    );
    assert_refusal(
        vec![
            (
                PathBuf::from("root.md"),
                project("- [-] #task Root ^prj\n", None),
            ),
            (
                PathBuf::from("child.md"),
                project("- [ ] #task no anchor\n", Some("root")),
            ),
        ],
        "root.md",
        RefusalCode::MissingProjectTask,
    );
    assert_refusal(
        vec![
            (
                PathBuf::from("root.md"),
                project("- [-] #task Root ^prj\n", Some("child")),
            ),
            (
                PathBuf::from("child.md"),
                project("- [ ] #task Child ^prj\n", Some("root")),
            ),
        ],
        "root.md",
        RefusalCode::ProjectCycle,
    );
    let mut deep = vec![(
        PathBuf::from("p0.md"),
        project("- [-] #task P0 ^prj\n", None),
    )];
    for depth in 1..=17 {
        deep.push((
            PathBuf::from(format!("p{depth}.md")),
            project(
                &format!("- [ ] #task P{depth} ^prj\n"),
                Some(&format!("p{}", depth - 1)),
            ),
        ));
    }
    assert_refusal(deep, "p0.md", RefusalCode::TooDeep);
    assert_refusal(
        vec![
            (
                PathBuf::from("projects/parent.md"),
                project("- [-] #task Root ^prj\n", None),
            ),
            (
                PathBuf::from("areas/parent.md"),
                "---\ntype: [[area]]\n---\n".to_string(),
            ),
            (
                PathBuf::from("projects/child.md"),
                project("- [ ] #task Child ^prj\n", Some("parent")),
            ),
        ],
        "projects/parent.md",
        RefusalCode::AmbiguousParent,
    );
    assert_refusal(
        vec![(
            PathBuf::from("root.md"),
            project("- [-] #task Root [repeat:: weekly] ^prj\n", None),
        )],
        "root.md",
        RefusalCode::RecurringRoot,
    );
}

#[test]
fn cascade_refuses_bad_stamp_and_unreadable_daily_note() {
    let value = fixture();
    let source_files = fixture_files(&value);
    let index = index_for(&source_files);
    let bad_stamp = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Absent,
        "2026-12-06 9:15".to_string(),
        None,
    ))
    .unwrap_err();
    assert_eq!(bad_stamp.code, RefusalCode::InvalidStamp);
    let failed_daily = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Failed("denied".to_string()),
        value.stamp.clone(),
        None,
    ))
    .unwrap_err();
    assert_eq!(failed_daily.code, RefusalCode::DailyRead);
}

fn assert_refusal(
    entries: Vec<(PathBuf, String)>,
    root: &str,
    expected: RefusalCode,
) {
    let files = files(&entries);
    let index = index_for(&files);
    let result =
        plan_membership(&files, &[PathBuf::from(root)], &index).unwrap_err();
    assert_eq!(result.code, expected, "{}", result.message);
}

fn project(body: &str, parent: Option<&str>) -> String {
    let parent = parent
        .map(|parent| format!("parent: [[{parent}]]\n"))
        .unwrap_or_default();
    format!("---\ntype: [[project]]\nstatus: wip\n{parent}---\n{body}")
}

#[test]
fn pending_cascade_holds_parent_and_non_terminal_descendants() {
    let value = fixture();
    let files = fixture_files(&value);
    let index = index_for(&files);
    let parent = files
        .iter()
        .find(|file| file.relative_path == Path::new("projects/parent.md"))
        .expect("parent");
    assert!(is_pending_cascade(parent));
    let held = pending_cascade_hold_indexes(&files, &index);
    let held_paths = held
        .iter()
        .map(|&index| files[index].relative_path.as_path())
        .collect::<BTreeSet<_>>();
    assert!(held_paths.contains(Path::new("projects/parent.md")));
    assert!(held_paths.contains(Path::new("projects/child.md")));
    assert!(held_paths.contains(Path::new("projects/grandchild.md")));
    assert!(!held_paths.contains(Path::new("projects/done-child.md")));
    assert!(!held_paths.contains(Path::new("projects/done-grandchild.md")));
    assert!(!held_paths.contains(Path::new("outside.md")));
}

#[test]
fn newest_pristine_cascade_accepts_untouched_rows_and_rejects_edits() {
    let value = fixture();
    let source_files = fixture_files(&value);
    let index = index_for(&source_files);
    let daily = value
        .files
        .iter()
        .find(|file| file.path == value.daily_path)
        .unwrap()
        .contents
        .clone();
    let cascade = plan_cascade(cascade_input(
        &value,
        &source_files,
        &index,
        DailyReadState::Present(daily),
        value.stamp.clone(),
        None,
    ))
    .expect("cascade");
    let parent = &cascade.postimages[Path::new("projects/parent.md")];
    let settings = settings();
    let tasks = parse_tasks(parent, &settings);
    let lines = logical_lines(parent);
    let fenced = fenced_lines(&lines, 0..lines.len());
    let draft = tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("draft"))
        .expect("draft");
    let pristine = newest_pristine_cascade(
        &lines,
        &fenced,
        draft.line_index,
        draft.status,
        draft.block_id.as_deref(),
        Path::new("projects/parent.md"),
        parent,
        &index,
    )
    .expect("pristine cascade");
    assert_eq!(pristine.entry.kind, CascadeKind::Resident);
    assert_eq!(pristine.entry.alias, "parent");

    let edited = parent.replace(
        "📁 project canceled · [[parent#^prj|parent]] · was Next",
        "📁 project canceled · [[parent#^prj|parent]] · was Next (note)",
    );
    let edited_tasks = parse_tasks(&edited, &settings);
    let edited_lines = logical_lines(&edited);
    let edited_fenced = fenced_lines(&edited_lines, 0..edited_lines.len());
    let edited_draft = edited_tasks
        .iter()
        .find(|task| task.block_id.as_deref() == Some("draft"))
        .expect("edited draft");
    assert!(newest_pristine_cascade(
        &edited_lines,
        &edited_fenced,
        edited_draft.line_index,
        edited_draft.status,
        edited_draft.block_id.as_deref(),
        Path::new("projects/parent.md"),
        &edited,
        &index,
    )
    .is_none());
}

fn task_block<'a>(contents: &'a str, title: &str) -> &'a str {
    let start = contents.find(title).expect("task title");
    let start = contents[..start].rfind("- [").expect("task line");
    let end = contents[start + 1..]
        .find("\n- [")
        .map(|offset| start + 1 + offset)
        .unwrap_or(contents.len());
    &contents[start..end]
}

#[test]
fn idea_notes_join_their_project_in_the_closure_and_the_hold() {
    let idea = |owner: &str| {
        format!(
            "---\nparent: [[{owner}]]\ntype: [[idea_note]]\n---\n\
             - [?] #task Parked ^parked\n"
        )
    };
    let pending =
        project("- [-] #task P [cancelled:: 2026-12-06] ^prj\n", None);
    let files = files(&[
        ("p.md".into(), pending),
        ("p_ideas.md".into(), idea("p")),
        ("kid.md".into(), project("- [ ] #task K ^prj\n", Some("p"))),
        ("kid_ideas.md".into(), idea("kid")),
        ("other.md".into(), project("- [ ] #task O ^prj\n", None)),
        ("other_ideas.md".into(), idea("other")),
        // An archived copy is nobody's storage.
        ("done/p_old.md".into(), idea("p")),
    ]);
    let index = index_for(&files);
    let held = pending_cascade_hold_indexes(&files, &index)
        .into_iter()
        .map(|at| files[at].relative_path.to_str().expect("path"))
        .collect::<BTreeSet<_>>();
    let all = ["kid.md", "kid_ideas.md", "p.md", "p_ideas.md"];
    assert_eq!(held, BTreeSet::from(all));

    let closure =
        plan_membership(&files, &["p.md".into()], &index).expect("closure");
    let notes = closure
        .projects
        .iter()
        .map(|project| (project.path.clone(), project.idea_notes.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        notes,
        [
            ("p.md".into(), vec!["p_ideas.md".into()]),
            ("kid.md".into(), vec!["kid_ideas.md".into()]),
        ]
    );
}
