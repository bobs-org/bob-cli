//! Edit, schedule, and frontmatter unit tests.
use super::*;

#[test]
fn project_changes_replace_status_append_missing_status_and_add_hide_tag() {
    let contents =
        "---\ntype: [[project]]\nstatus: waiting\n---\n- [ ] #task Ship ^prj\n";
    let output = apply_changes(
        contents,
        &[
            ProjectChange::Status {
                from: "waiting".to_string(),
                to: TargetProjectStatus::Canceled,
            },
            ProjectChange::AddHideTag {
                reason: AddHideReason::NonHiddenOpenTasks,
            },
        ],
    );
    assert_eq!(
        output,
        "---\ntype: [[project]]\nstatus: canceled\n---\n- [ ] #task Ship #hide ^prj\n"
    );

    let output = apply_changes(
        "---\ntype: [[project]]\n---\n- [x] #task Ship #hide ^prj\n",
        &[ProjectChange::Status {
            from: "wip".to_string(),
            to: TargetProjectStatus::Done,
        }],
    );
    assert_eq!(
        output,
        "---\ntype: [[project]]\nstatus: done\n---\n- [x] #task Ship #hide ^prj\n"
    );
}

#[test]
fn project_changes_keep_inline_prj_scheduled_when_removing_hide() {
    let output = apply_changes(
        "---\ntype: [[project]]\n---\n- [ ] #task Ship #hide [scheduled::2026-06-01] ^prj\n",
        &[ProjectChange::RemoveHideTag],
    );
    assert_eq!(
        output,
        "---\ntype: [[project]]\n---\n- [ ] #task Ship [scheduled::2026-06-01] ^prj\n"
    );
}

#[test]
fn project_changes_hoist_frontmatter_scheduled_onto_prj_and_delete_the_key() {
    let output = apply_changes(
        "---\ntype: [[project]]\nstatus: wip\nscheduled: 2026-07-11\ncreated: 2026-07-01\n---\n- [ ] #task Ship #hide [scheduled:: 2026-06-01] ^prj\n",
        &[ProjectChange::HoistScheduled {
            scheduled: "2026-07-11".to_string(),
        }],
    );
    assert_eq!(
        output,
        "---\ntype: [[project]]\nstatus: wip\ncreated: 2026-07-01\n---\n- [ ] #task Ship #hide [scheduled:: 2026-07-11] ^prj\n"
    );
}

#[test]
fn project_changes_hoist_scheduled_preserves_crlf_and_unrelated_yaml() {
    let output = apply_changes(
        "---\r\ntype: [[project]]\r\nstatus: wip\r\nscheduled: 2026-07-11\r\n---\r\n- [ ] #task Ship ^prj\r\n",
        &[ProjectChange::HoistScheduled {
            scheduled: "2026-07-11".to_string(),
        }],
    );
    assert_eq!(
        output,
        "---\r\ntype: [[project]]\r\nstatus: wip\r\n---\r\n- [ ] #task Ship [scheduled:: 2026-07-11] ^prj\r\n"
    );
}

#[test]
fn project_changes_hoist_skips_fenced_prj_example() {
    let output = apply_changes(
        "---\ntype: [[project]]\nstatus: wip\nscheduled: 2026-07-11\n---\n```md\n- [ ] #task Example ^prj\n```\n- [ ] #task Ship ^prj\n",
        &[ProjectChange::HoistScheduled {
            scheduled: "2026-07-11".to_string(),
        }],
    );
    assert_eq!(
        output,
        "---\ntype: [[project]]\nstatus: wip\n---\n```md\n- [ ] #task Example ^prj\n```\n- [ ] #task Ship [scheduled:: 2026-07-11] ^prj\n"
    );
}

#[test]
fn project_blocked_tag_uses_metadata_position_and_is_idempotent() {
    // PDT9: tag lands after fields and `#hide`, before `^id`.
    // PDT8: already tagged stays a single token.
    let line = "- [ ] #task Work [scheduled:: 2026-10-12] ^work";
    let tagged = normalize_prj_is_blocked_tag(line, true);
    assert_eq!(
        tagged,
        "- [ ] #task Work [scheduled:: 2026-10-12] #prj_is_blocked ^work"
    );
    assert_eq!(normalize_prj_is_blocked_tag(&tagged, true), tagged);
    assert_eq!(normalize_prj_is_blocked_tag(&tagged, false), line);
}

#[test]
fn project_blocked_tag_normalizer_deduplicates_only_the_exact_tag() {
    // PDT12: token-bounded matching; `#prj_is_blocked_extra` is not the tag.
    let line = "- [ ] #task Work #prj_is_blocked #prj_is_blocked_extra ^work";
    assert_eq!(
        normalize_prj_is_blocked_tag(line, true),
        "- [ ] #task Work #prj_is_blocked_extra #prj_is_blocked ^work"
    );
    assert_eq!(
        normalize_prj_is_blocked_tag(line, false),
        "- [ ] #task Work #prj_is_blocked_extra ^work"
    );
}

#[test]
fn project_blocked_tag_preserves_crlf() {
    // PDT10: tag rewrite keeps the note's line ending.
    let line = "- [ ] #task Work [scheduled:: 2026-10-12] ^work\r";
    let tagged = normalize_prj_is_blocked_tag(line, true);
    assert_eq!(
        tagged,
        "- [ ] #task Work [scheduled:: 2026-10-12] #prj_is_blocked ^work\r"
    );
    assert_eq!(normalize_prj_is_blocked_tag(&tagged, false), line);
}

#[test]
fn project_changes_remove_prj_hide_tag_with_crlf() {
    let output = apply_changes(
        "---\r\ntype: [[project]]\r\n---\r\n- [ ] #task Ship #hide ^prj\r\n",
        &[ProjectChange::RemoveHideTag],
    );
    assert_eq!(
        output,
        "---\r\ntype: [[project]]\r\n---\r\n- [ ] #task Ship ^prj\r\n"
    );
}

#[test]
fn project_changes_preserve_crlf_when_appending_status() {
    let output = apply_changes(
        "---\r\ntype: [[project]]\r\n---\r\n- [x] #task Ship #hide ^prj\r\n",
        &[ProjectChange::Status {
            from: "wip".to_string(),
            to: TargetProjectStatus::Done,
        }],
    );
    assert_eq!(
        output,
        "---\r\ntype: [[project]]\r\nstatus: done\r\n---\r\n- [x] #task Ship #hide ^prj\r\n"
    );
}

#[test]
fn project_schedule_accepts_quoted_dates_and_rejects_bad_dates() {
    for scalar in ["2026-07-11", "\"2026-07-11\"", "'2026-07-11'"] {
        let contents = format!(
            "---\ntype: [[project]]\nscheduled: {scalar}\n---\n- [ ] #task Ship ^prj\n"
        );
        let project = parse_clean_project("Valid.md", &contents);
        assert_eq!(
            project.scheduled,
            Some(ProjectSchedule {
                raw: "2026-07-11".to_string(),
                date: NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
            })
        );
    }

    for (scalar, expected) in [
        ("", "YYYY-MM-DD"),
        ("2026-7-11", "YYYY-MM-DD"),
        ("2026-02-30", "not a valid calendar date"),
    ] {
        let contents = format!(
            "---\ntype: [[project]]\nscheduled: {scalar}\n---\n- [ ] #task Ship ^prj\n"
        );
        let mut issues = Vec::new();
        let project =
            parse_project(Path::new("Invalid.md"), &contents, &mut issues)
                .expect("project");
        assert!(project.scheduled.is_none());
        assert_eq!(issues[0].line_number, Some(3));
        assert!(issues[0].message.contains(expected), "{issues:?}");
    }
}

#[test]
fn frontmatter_keys_must_start_at_column_zero() {
    let mut issues = Vec::new();
    let project = parse_project(
        Path::new("Indented.md"),
        "---\ntype: [[project]]\nnotes: |\n  scheduled: nope\n---\n- [ ] #task Ship ^prj\n",
        &mut issues,
    )
    .expect("project");
    assert!(issues.is_empty());
    assert!(project.scheduled.is_none());
    let frontmatter =
        parse_frontmatter("---\nnotes: |\n  status: done\n---\n").unwrap();
    assert_eq!(frontmatter_value(&frontmatter, "status"), None);
}

#[test]
fn terminal_projects_do_not_reconcile_task_schedules() {
    let project = parse_clean_project(
        "Done.md",
        "---\ntype: [[project]]\nstatus: done\nscheduled: 2026-07-10\n---\n\n- [x] #task Finished #hide ^prj\n",
    );
    let plan = plan_project_sync_at(
        &project,
        false,
        NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
    );
    assert!(!plan.changes.iter().any(|change| matches!(
        change,
        ProjectChange::ReconcileTaskSchedules { .. }
    )));
}

#[test]
fn scheduled_tasks_precede_prj_surfacing_at_local_date_boundary() {
    let future = parse_clean_project(
        "Future.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship ^prj\n- [ ] #task Work\n",
    );
    let today = NaiveDate::from_ymd_opt(2026, 7, 10).unwrap();
    assert_eq!(
        plan_project_sync_at(&future, false, today).changes,
        vec![
            ProjectChange::HoistScheduled {
                scheduled: "2026-07-11".to_string(),
            },
            ProjectChange::ReconcileTaskSchedules {
                scheduled: "2026-07-11".to_string(),
                policy: TaskSchedulePolicy::for_schedule(
                    NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                    today,
                ),
                scheduled_task_count: 1,
                removed_hide_count: 0,
                prj_hide_changed: true,
            },
        ]
    );

    // Today/past schedules follow the normal surfacing rule: the
    // closed-task hide is reconciled and the `^prj` surfaces through
    // the ordinary remove event.
    for due_today in [
        NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
        NaiveDate::from_ymd_opt(2026, 7, 12).unwrap(),
    ] {
        let due = parse_clean_project(
            "Due.md",
            "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship #hide ^prj\n- [x] #task Done #hide\n",
        );
        assert_eq!(
            plan_project_sync_at(&due, false, due_today).changes,
            vec![
                ProjectChange::HoistScheduled {
                    scheduled: "2026-07-11".to_string(),
                },
                ProjectChange::ReconcileTaskSchedules {
                    scheduled: "2026-07-11".to_string(),
                    policy: TaskSchedulePolicy::for_schedule(
                        NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                        due_today,
                    ),
                    scheduled_task_count: 0,
                    removed_hide_count: 1,
                    prj_hide_changed: false,
                },
                ProjectChange::RemoveHideTag,
            ]
        );
    }

    // The old sole-`^prj` special case unhides through the normal rule.
    let sole_prj = parse_clean_project(
        "Sole.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship #hide ^prj\n",
    );
    assert_eq!(
        plan_project_sync_at(
            &sole_prj,
            false,
            NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
        )
        .changes,
        vec![
            ProjectChange::HoistScheduled {
                scheduled: "2026-07-11".to_string(),
            },
            ProjectChange::RemoveHideTag,
        ]
    );
}

#[test]
fn scheduled_project_does_not_stamp_or_unhide_a_requirement() {
    let contents = "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n\
- [ ] #task Ship ^prj\n\
\t- [ ] #hide keep this req\n";
    let project = parse_clean_project("Alpha.md", contents);
    let today = NaiveDate::from_ymd_opt(2026, 7, 10).unwrap();
    let plan = plan_project_sync_at(&project, false, today);
    assert!(plan.changes.iter().any(|change| matches!(
        change,
        ProjectChange::ReconcileTaskSchedules { .. }
    )));
    let updated = apply_changes(contents, &plan.changes);
    let req_line = updated
        .lines()
        .find(|line| line.contains("keep this req"))
        .expect("req line");
    assert!(req_line.contains("#hide"), "{req_line}");
    assert!(!req_line.contains("[scheduled::]"), "{req_line}");
}

#[test]
fn due_scheduled_projects_follow_the_normal_surfacing_rule() {
    // The `sase_sites` shape: past date, hidden `^prj`, only closed
    // tasks → the `^prj` surfaces.
    for today in [
        NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
        NaiveDate::from_ymd_opt(2026, 8, 8).unwrap(),
    ] {
        let sites = parse_clean_project(
            "Sites.md",
            "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship #hide ^prj\n- [x] #task Done\n",
        );
        assert!(
            plan_project_sync_at(&sites, false, today)
                .changes
                .contains(&ProjectChange::RemoveHideTag),
            "past/today schedule with only closed tasks must surface"
        );
    }

    // Future dates still force exactly one `#hide` and skip surfacing.
    let future = parse_clean_project(
        "Future.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship ^prj\n",
    );
    let plan = plan_project_sync_at(
        &future,
        false,
        NaiveDate::from_ymd_opt(2026, 7, 10).unwrap(),
    );
    assert!(
        plan.changes.iter().any(|change| matches!(
            change,
            ProjectChange::ReconcileTaskSchedules {
                prj_hide_changed: true,
                ..
            }
        )),
        "future schedule must force #hide, got {plan:?}"
    );
    assert!(
        !plan.changes.iter().any(|change| matches!(
            change,
            ProjectChange::RemoveHideTag | ProjectChange::AddHideTag { .. }
        )),
        "future schedule must not run surfacing, got {plan:?}"
    );

    // Past date with an unhidden open task: a visible `^prj` gains
    // `#hide`; a hidden one keeps it.
    let busy_visible = parse_clean_project(
        "Busy.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship ^prj\n- [ ] #task Work\n",
    );
    assert_eq!(
        plan_project_sync_at(
            &busy_visible,
            false,
            NaiveDate::from_ymd_opt(2026, 7, 12).unwrap(),
        )
        .changes
        .iter()
        .filter(|change| matches!(
            change,
            ProjectChange::AddHideTag { .. } | ProjectChange::RemoveHideTag
        ))
        .collect::<Vec<_>>(),
        vec![&ProjectChange::AddHideTag {
            reason: AddHideReason::NonHiddenOpenTasks,
        }]
    );

    // Past date where the only open task is hidden but reconcile
    // strips its `#hide`: the `^prj` stays hidden.
    let recovering = parse_clean_project(
        "Recovering.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship #hide ^prj\n- [ ] #task Work #hide\n",
    );
    let recovering_plan = plan_project_sync_at(
        &recovering,
        false,
        NaiveDate::from_ymd_opt(2026, 7, 12).unwrap(),
    );
    assert!(
        !recovering_plan.changes.iter().any(|change| matches!(
            change,
            ProjectChange::RemoveHideTag | ProjectChange::AddHideTag { .. }
        )),
        "newly unhidden ordinary task must keep ^prj hidden, got {recovering_plan:?}"
    );

    // Past date with an open sub-project stays hidden.
    let parent = parse_clean_project(
        "Parent.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship parent #hide ^prj\n",
    );
    assert!(
        plan_project_sync_at(
            &parent,
            true,
            NaiveDate::from_ymd_opt(2026, 7, 12).unwrap(),
        )
        .changes
        .iter()
        .all(|change| !matches!(change, ProjectChange::RemoveHideTag)),
        "open sub-project must keep ^prj hidden"
    );
}

#[test]
fn scheduled_tasks_keep_subproject_ledger_planning() {
    let project = parse_clean_project(
        "Parent.md",
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n\n- [ ] #task Ship ^prj\n",
    );
    let plan = plan_project_sync_at(
        &project,
        true,
        NaiveDate::from_ymd_opt(2026, 7, 10).unwrap(),
    );

    // A future schedule normalizes #hide through reconciliation, not through
    // the surfacing AddHideTag path, while open sub-projects still count.
    assert!(plan.changes.iter().any(|change| matches!(
        change,
        ProjectChange::ReconcileTaskSchedules {
            policy: TaskSchedulePolicy { future: true, .. },
            prj_hide_changed: true,
            ..
        }
    )));
    assert!(!plan.changes.iter().any(|change| matches!(
        change,
        ProjectChange::AddHideTag { .. } | ProjectChange::RemoveHideTag
    )));
}

#[test]
fn task_schedule_edits_cover_contract_and_preserve_markdown() {
    let contents = "---\r\ntype: [[project]]\r\nscheduled: 2026-07-11\r\n---\r\n- [ ] #task Ship [p:: 1] [scheduled:: stale] ^prj\r\n  1. [ ] #task Nested missing #hide ^nested\r\n> - [*] #task Equal (scheduled:: 2026-07-11) #hide\r\n- [/] #task Later [scheduled:: 2026-07-12] #hideaway #hide\r\n- [?] #task Earlier [scheduled:: 2026-07-10] #hide #hide\r\n- [x] #task Done #hide\r\n- [X] #task Done upper #hide\r\n- [-] #task Canceled #hidden #hide\r\n- [!] #task Custom #hide\r\n- [ ] #task Duplicate [scheduled:: 2026-07-09] (scheduled:: 2026-07-12) #hide\r\n- [ ] Nested req #hide\r\n```md\r\n- [ ] fenced example #hide\r\n```\r\nThis mentions - [ ] checkbox prose\r\n";
    let future = apply_changes(
        contents,
        &[
            ProjectChange::HoistScheduled {
                scheduled: "2026-07-11".to_string(),
            },
            ProjectChange::ReconcileTaskSchedules {
                scheduled: "2026-07-11".to_string(),
                policy: TaskSchedulePolicy::for_schedule(
                    NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                    NaiveDate::from_ymd_opt(2026, 7, 10).unwrap(),
                ),
                scheduled_task_count: 2,
                removed_hide_count: 8,
                prj_hide_changed: true,
            },
        ],
    );
    assert_eq!(
        future,
        "---\r\ntype: [[project]]\r\n---\r\n- [ ] #task Ship [p:: 1] [scheduled:: 2026-07-11] #hide ^prj\r\n  1. [ ] #task Nested missing [scheduled:: 2026-07-11] ^nested\r\n> - [*] #task Equal (scheduled:: 2026-07-11)\r\n- [/] #task Later [scheduled:: 2026-07-12] #hideaway\r\n- [?] #task Earlier [scheduled:: 2026-07-11]\r\n- [x] #task Done\r\n- [X] #task Done upper\r\n- [-] #task Canceled #hidden\r\n- [!] #task Custom\r\n- [ ] #task Duplicate [scheduled:: 2026-07-09] (scheduled:: 2026-07-12) #hide\r\n- [ ] Nested req #hide\r\n```md\r\n- [ ] fenced example #hide\r\n```\r\nThis mentions - [ ] checkbox prose\r\n"
    );

    assert_eq!(
        apply_changes(
            &future,
            &[ProjectChange::ReconcileTaskSchedules {
                scheduled: "2026-07-11".to_string(),
                policy: TaskSchedulePolicy::for_schedule(
                    NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                    NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                ),
                scheduled_task_count: 0,
                removed_hide_count: 0,
                prj_hide_changed: false,
            }],
        ),
        future
    );

    // A due-dated sole `^prj` unhides through the normal surfacing
    // rule now, not through schedule reconciliation.
    let sole_prj = "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n- [ ] #task Ship #hide ^prj\n";
    assert_eq!(
        apply_changes(sole_prj, &[ProjectChange::RemoveHideTag]),
        "---\ntype: [[project]]\nscheduled: 2026-07-11\n---\n- [ ] #task Ship ^prj\n"
    );
}

#[test]
fn project_parser_splits_surfacing_and_dash_visibility_counts() {
    let project = parse_clean_project(
        "Counts.md",
        "---\ntype: [[project]]\n---\n- [ ] #task Ship #hide ^prj\n- [ ] #task Ready\n- [?] #task Dependency blocked\n- [ ] #task Future [scheduled:: 2999-01-01]\n- [ ] #task Parenthesized future (scheduled:: 2999-01-02)\n- [ ] #task Hidden #hide\n",
    );
    assert_eq!(project.open_unhidden_count, 4);
    assert_eq!(project.dash_visible_count, 1);
}

#[test]
fn project_changes_space_prj_preserves_crlf() {
    let output = apply_changes(
        "---\r\ntype: [[project]]\r\n---\r\n- [ ] #task Ship ^prj\r\n",
        &[ProjectChange::SpacePrjFromProperties],
    );
    assert_eq!(
        output,
        "---\r\ntype: [[project]]\r\n---\r\n\r\n- [ ] #task Ship ^prj\r\n"
    );
}

#[test]
fn project_changes_space_prj_preserves_bom_and_missing_final_newline() {
    let output = apply_changes(
        "\u{feff}---\ntype: [[project]]\n---\n- [ ] #task Ship ^prj",
        &[ProjectChange::SpacePrjFromProperties],
    );
    assert_eq!(
        output,
        "\u{feff}---\ntype: [[project]]\n---\n\n- [ ] #task Ship ^prj"
    );
}

#[test]
fn project_changes_space_prj_composes_with_hoist_and_hide() {
    let contents = "---\ntype: [[project]]\nstatus: wip\nscheduled: 2026-07-11\n---\n- [ ] #task Ship ^prj\n- [ ] #task Work\n";
    let today = NaiveDate::from_ymd_opt(2026, 7, 10).unwrap();
    let project = parse_clean_project("Combined.md", contents);
    let plan = plan_project_sync_at(&project, false, today);
    assert_eq!(
        plan.changes,
        vec![
            ProjectChange::HoistScheduled {
                scheduled: "2026-07-11".to_string(),
            },
            ProjectChange::ReconcileTaskSchedules {
                scheduled: "2026-07-11".to_string(),
                policy: TaskSchedulePolicy::for_schedule(
                    NaiveDate::from_ymd_opt(2026, 7, 11).unwrap(),
                    today,
                ),
                scheduled_task_count: 1,
                removed_hide_count: 0,
                prj_hide_changed: true,
            },
            ProjectChange::SpacePrjFromProperties,
        ]
    );
    assert_eq!(
        apply_changes(contents, &plan.changes),
        "---\ntype: [[project]]\nstatus: wip\n---\n\n- [ ] #task Ship [scheduled:: 2026-07-11] #hide ^prj\n- [ ] #task Work [scheduled:: 2026-07-11]\n"
    );
}
