use super::*;
use std::fs;

fn test_config(bob_dir: &Path) -> Config {
    Config::for_vault(bob_dir)
}

fn minimal_plan(pdf: &Path, note_path: &Path) -> PdfSyncPlan {
    PdfSyncPlan {
        pdf: pdf.to_path_buf(),
        note_path: note_path.to_path_buf(),
        sidecar_path: None,
        marker: PdfMarker {
            annotation_id: (0, 0),
            contents: String::new(),
            page_number: 1,
            note_number: 0,
            source_pdf_sha256: "abc".to_string(),
        },
        decision: SyncDecision {
            source: SyncSource::Marker,
            reason: String::new(),
            marker_contributed: false,
            frontmatter_contributed: false,
        },
        rendered_highlights_count: None,
        synced_projection: Projection::new(),
        synced_hash: String::new(),
        rendered_marker: String::new(),
        marker_write_needed: false,
        stale_restore: false,
        replaced_hash: None,
        note: ParsedNote::empty(),
        sidecar: None,
        rendered_highlights: None,
        stable_metadata: PipelineMetadata {
            source_pdf: String::new(),
            source_pdf_sha256: "abc".to_string(),
            ref_type: None,
            highlights_sidecar: None,
            highlights_count: None,
            highlights_synced_at: None,
            created: None,
            audio: None,
            birth_lineage: None,
            source_markdown: None,
            source_chapters: None,
        },
        rendered_body: String::new(),
        stable_rendered_note: String::new(),
        stable_note_action: "none",
        image_assets: Vec::new(),
        annotation_task_candidates: Vec::new(),
        annotation_tasks_created: 0,
        annotation_tasks_skipped: 0,
        annotation_task_relation: None,
        routed_task_note_writes: Vec::new(),
        routed_intents: Vec::new(),
        reading_task_plan: Some(ReadingTaskPlan {
            branch: NoteBranch::V1,
            kind: ReadingTaskKind::V1,
            action: ReadingTaskAction::NoWrite,
            residence: None,
            embed: None,
            status_target: None,
            task_changed: false,
            refuse_status_parent_writes: false,
            diagnostics: Vec::new(),
        }),
        reading_located: None,
        reading_diagnostics: Vec::new(),
        preview_block_id: None,
        v2_residence: None,
        parent_revert: None,
        pdf_task_signal: PdfTaskStatusSignal {
            status: PdfTaskStatus::Missing,
            status_contributed: None,
        },
        status_normalization: StatusNormalization::default(),
        observations: PlanDependencyObservations::default(),
        meeting_birth: None,
        book_birth: None,
        birth_minute: None,
        queues_reading: false,
        reading_link: None,
    }
}

fn routed_intent(dest: PathBuf, owner: PathBuf) -> RoutedInsertionIntent {
    RoutedInsertionIntent {
        path: dest,
        lines: vec!["- [ ] follow up ^ann-1".to_string()],
        candidates: vec![AnnotationTaskCandidate {
            identity: "^ann-1".to_string(),
            task_text: "follow up".to_string(),
            source_block_id: "src".to_string(),
            target: AnnotationTaskTarget::RoutedNote(PathBuf::from("sase.md")),
            source_ref_note_path: PathBuf::from("ref/papers/src.md"),
            processed_id: "ann-1".to_string(),
        }],
        owner,
        is_v2_default: false,
        annotation_task_relation: None,
    }
}

#[test]
fn actual_work_covers_note_and_marker_changes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pdf = temp.path().join("a.pdf");
    let note = temp.path().join("a.md");
    let mut plan = minimal_plan(&pdf, &note);
    assert!(!plan_has_actual_work(&plan));
    plan.stable_note_action = "update";
    assert!(plan_has_actual_work(&plan));
    plan.stable_note_action = "none";
    plan.marker_write_needed = true;
    assert!(plan_has_actual_work(&plan));
}

#[test]
fn actual_work_ignores_identical_assets_and_nowrite_reading() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pdf = temp.path().join("a.pdf");
    let note = temp.path().join("a.md");
    let mut plan = minimal_plan(&pdf, &note);
    plan.image_assets.push(ImageAssetWrite {
        annotation_order: 0,
        source_path: temp.path().join("src.png"),
        dest_path: temp.path().join("dest.png"),
        vault_relative_dest_path: PathBuf::from("dest.png"),
        source_sha256: "x".to_string(),
        block_id: "b".to_string(),
        action: ImageAssetAction::None,
    });
    assert!(
        !plan_has_actual_work(&plan),
        "an already-present identical asset is not work"
    );
    plan.image_assets[0].action = ImageAssetAction::Copy;
    assert!(plan_has_actual_work(&plan));
}

#[test]
fn actual_work_covers_routed_reading_and_annotation_tasks() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pdf = temp.path().join("a.pdf");
    let note = temp.path().join("a.md");
    let dest = temp.path().join("dest.md");
    fs::write(&dest, "# Dest\n").expect("write dest");
    let mut plan = minimal_plan(&pdf, &note);
    plan.routed_intents
        .push(routed_intent(dest.clone(), pdf.clone()));
    assert!(
        plan_has_actual_work(&plan),
        "a routed insertion absent from the destination is work"
    );
    fs::write(&dest, "# Dest\n\n- [ ] follow up ^ann-1\n")
        .expect("write dest with identity");
    assert!(
        !plan_has_actual_work(&plan),
        "a routed insertion already present is not work"
    );
    plan.routed_intents.clear();
    plan.reading_task_plan = Some(ReadingTaskPlan {
        branch: NoteBranch::V2,
        kind: ReadingTaskKind::Birth,
        action: ReadingTaskAction::Insert {
            destination_route: "sase".to_string(),
            destination_label: "SASE".to_string(),
            warning_child: None,
            mark: ' ',
            prefer_block_id: None,
            reading: None,
        },
        residence: None,
        embed: None,
        status_target: None,
        task_changed: false,
        refuse_status_parent_writes: false,
        diagnostics: Vec::new(),
    });
    assert!(plan_has_actual_work(&plan));
    plan.reading_task_plan = Some(ReadingTaskPlan {
        branch: NoteBranch::V1,
        kind: ReadingTaskKind::V1,
        action: ReadingTaskAction::NoWrite,
        residence: None,
        embed: None,
        status_target: None,
        task_changed: false,
        refuse_status_parent_writes: false,
        diagnostics: Vec::new(),
    });
    assert!(!plan_has_actual_work(&plan));
    plan.annotation_tasks_created = 1;
    assert!(plan_has_actual_work(&plan));
}

#[test]
fn stable_repeat_scan_stays_unchanged_without_executing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pdf = temp.path().join("a.pdf");
    let note = temp.path().join("a.md");
    let plan = minimal_plan(&pdf, &note);
    assert!(!plan_has_actual_work(&plan));
    let outcomes = vec![ScanPlanOutcome::Planned(Box::new(plan))];
    let writes = unchanged_write_outcomes_for(&outcomes);
    assert_eq!(writes.len(), 1);
    match &writes[0] {
        ScanWriteOutcome::Written(report) => {
            assert_eq!(report.note_action, "none");
            assert_eq!(report.marker_action, "none");
            assert_eq!(report.image_assets_written, 0);
            assert_eq!(report.routed_note_actions, 0);
        }
        _ => panic!("expected written outcome"),
    }
}

#[test]
fn validation_detects_edits_missing_and_new_inputs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let pdf = bob_dir.join("lib/papers/a.pdf");
    fs::create_dir_all(pdf.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf, "%PDF-1.4 fake").expect("write pdf");
    let note = bob_dir.join("ref/papers/a.md");
    fs::create_dir_all(note.parent().expect("parent")).expect("mkdir");
    fs::write(&note, "# A\n").expect("write note");
    let mut plan = minimal_plan(&pdf, &note);
    // The stored planner hash must match the real bytes on disk;
    // validation now compares against current bytes instead of
    // repopulating both sides from the old plan.
    let real_hash = super::io::sha256_file(&pdf).expect("hash pdf");
    plan.marker.source_pdf_sha256 = real_hash.clone();
    plan.stable_metadata.source_pdf_sha256 = real_hash;
    let outcomes = vec![ScanPlanOutcome::Planned(Box::new(plan))];
    let ctx = ScanContext::build_on(&config, "2026-11-17".to_string());
    let evidence = capture_scan_evidence(
        &config,
        std::slice::from_ref(&pdf),
        &[],
        &outcomes,
        &ctx,
        &ScanScope::Library,
    )
    .expect("capture evidence");
    let prepared = PreparedFullScan {
        config: config.clone(),
        invocation_date: "2026-11-17".to_string(),
        intake: Vec::new(),
        pdfs: vec![pdf.clone()],
        plan_outcomes: outcomes,
        evidence,
        refresh_budget: ScanRefreshBudget::default(),
        scope: ScanScope::Library,
        draft_annotation_candidates: BTreeMap::new(),
        draft_rendered: BTreeMap::new(),
    };
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Unchanged
    ));
    // Same length, different bytes must still invalidate.
    fs::write(&note, "# B\n").expect("edit note same length");
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Refresh { .. } | ScanChange::Rebuild { .. }
    ));
    fs::write(&note, "# A\n").expect("restore note");
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Unchanged
    ));
    fs::remove_file(&note).expect("remove note");
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Refresh { .. }
            | ScanChange::Rebuild { .. }
            | ScanChange::DestinationAsset { .. }
    ));
}

#[test]
fn validation_detects_shared_locator_changes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let pdf = bob_dir.join("lib/papers/a.pdf");
    fs::create_dir_all(pdf.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf, "%PDF-1.4 fake").expect("write pdf");
    let note = bob_dir.join("ref/papers/a.md");
    fs::create_dir_all(note.parent().expect("parent")).expect("mkdir");
    fs::write(&note, "# A\n").expect("write note");
    // Unrelated ref note that the plan does not own but the locator
    // index reads: mutating it must invalidate even an otherwise
    // unchanged plan.
    let other = bob_dir.join("ref/papers/b.md");
    fs::write(&other, "# B\n").expect("write other note");
    let mut plan = minimal_plan(&pdf, &note);
    let real_hash = super::io::sha256_file(&pdf).expect("hash pdf");
    plan.marker.source_pdf_sha256 = real_hash.clone();
    plan.stable_metadata.source_pdf_sha256 = real_hash;
    let outcomes = vec![ScanPlanOutcome::Planned(Box::new(plan))];
    let ctx = ScanContext::build_on(&config, "2026-11-17".to_string());
    let evidence = capture_scan_evidence(
        &config,
        std::slice::from_ref(&pdf),
        &[],
        &outcomes,
        &ctx,
        &ScanScope::Library,
    )
    .expect("capture evidence");
    let prepared = PreparedFullScan {
        config: config.clone(),
        invocation_date: "2026-11-17".to_string(),
        intake: Vec::new(),
        pdfs: vec![pdf.clone()],
        plan_outcomes: outcomes,
        evidence,
        refresh_budget: ScanRefreshBudget::default(),
        scope: ScanScope::Library,
        draft_annotation_candidates: BTreeMap::new(),
        draft_rendered: BTreeMap::new(),
    };
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Unchanged
    ));
    // Add an orphan ref task in the unrelated note: the plan's own
    // files are untouched, so only the shared locator fingerprint can
    // turn this stale.
    fs::write(&other, "# B\n\n- [ ] orphan #ref ^abc123\n")
        .expect("mutate other note with orphan");
    // The orphan lives under `ref_dir`, so the conservative global rule
    // wins over the shared locator fingerprint.
    assert!(matches!(
        classify_prepared_scan(&prepared).expect("classify"),
        ScanChange::Rebuild { .. }
    ));
}

#[test]
fn reset_clears_finalization_without_duplicating() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let pdf = bob_dir.join("lib/papers/a.pdf");
    let note = bob_dir.join("ref/papers/a.md");
    let mut plan = minimal_plan(&pdf, &note);
    let raw_candidates = vec![AnnotationTaskCandidate {
        identity: "^ann-9".to_string(),
        task_text: "follow up".to_string(),
        source_block_id: "src".to_string(),
        target: AnnotationTaskTarget::ReferenceNote,
        source_ref_note_path: note.clone(),
        processed_id: "ann-9".to_string(),
    }];
    plan.annotation_task_candidates = Vec::new();
    plan.annotation_tasks_created = 1;
    plan.annotation_tasks_skipped = 2;
    plan.annotation_task_relation = Some("related".to_string());
    plan.routed_intents
        .push(routed_intent(bob_dir.join("sase.md"), pdf.clone()));
    plan.preview_block_id = Some("ref-stale".to_string());
    plan.rendered_body = "mutated body".to_string();
    plan.stable_rendered_note = "mutated note".to_string();
    plan.stable_note_action = "update";
    let mut drafts_candidates = BTreeMap::new();
    drafts_candidates.insert(pdf.clone(), raw_candidates.clone());
    let mut drafts_rendered = BTreeMap::new();
    drafts_rendered.insert(
        pdf.clone(),
        ("body".to_string(), "note".to_string(), "none"),
    );
    let mut prepared = PreparedFullScan {
        config: config.clone(),
        invocation_date: "2026-11-17".to_string(),
        intake: Vec::new(),
        pdfs: vec![pdf.clone()],
        plan_outcomes: vec![ScanPlanOutcome::Planned(Box::new(plan))],
        evidence: capture_scan_evidence(
            &config,
            std::slice::from_ref(&pdf),
            &[],
            &[],
            &ScanContext::build_on(&config, "2026-11-17".to_string()),
            &ScanScope::Library,
        )
        .expect("capture evidence"),
        refresh_budget: ScanRefreshBudget::default(),
        scope: ScanScope::Library,
        draft_annotation_candidates: drafts_candidates,
        draft_rendered: drafts_rendered,
    };
    reset_prepared_finalization(&mut prepared);
    let ScanPlanOutcome::Planned(plan) = &prepared.plan_outcomes[0] else {
        panic!("expected planned outcome");
    };
    assert_eq!(plan.annotation_task_candidates, raw_candidates);
    assert_eq!(plan.annotation_tasks_created, 0);
    assert_eq!(plan.annotation_tasks_skipped, 0);
    assert_eq!(plan.annotation_task_relation, None);
    assert!(plan.routed_intents.is_empty());
    assert_eq!(plan.preview_block_id, None);
    assert_eq!(plan.rendered_body, "body");
    assert_eq!(plan.stable_rendered_note, "note");
    assert_eq!(plan.stable_note_action, "none");
}

#[test]
fn mutation_predicate_ignores_holds_and_plan_failures() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pdf = temp.path().join("a.pdf");
    let note = temp.path().join("a.md");
    let plan = minimal_plan(&pdf, &note);
    assert!(!plan_has_actual_work(&plan));
    let prepared = PreparedFullScan {
        config: test_config(temp.path()),
        invocation_date: "2026-11-17".to_string(),
        intake: Vec::new(),
        pdfs: vec![pdf.clone()],
        plan_outcomes: vec![
            ScanPlanOutcome::Planned(Box::new(plan)),
            ScanPlanOutcome::Held(ScanHold {
                pdf: pdf.clone(),
                note_path: note.clone(),
                title: "A".to_string(),
                reason: HoldReason::DirtyTargets,
                message: "held".to_string(),
            }),
            ScanPlanOutcome::Failed(ScanFailure::new(
                pdf.clone(),
                CommandError::new("plan failed"),
            )),
        ],
        evidence: ScanInputEvidence {
            pdf_hashes: BTreeMap::new(),
            file_states: BTreeMap::new(),
            lib_pdfs: Vec::new(),
            xlib_members: Vec::new(),
            intake_destinations: Vec::new(),
            owners: BTreeMap::new(),
            markdown_paths: BTreeSet::new(),
            source_store_paths: BTreeSet::new(),
            candidates: BTreeMap::new(),
            observations: BTreeMap::new(),
            index_rest_fingerprint: String::new(),
            planned_pdfs: Vec::new(),
        },
        refresh_budget: ScanRefreshBudget::default(),
        scope: ScanScope::Library,
        draft_annotation_candidates: BTreeMap::new(),
        draft_rendered: BTreeMap::new(),
    };
    assert!(
        prepared_scan_has_actual_work(&prepared),
        "holds and failures still count as reportable work"
    );
    assert!(
        !prepared_scan_needs_mutation(&prepared),
        "holds and failures alone do not take writer locks"
    );
    let writes = unchanged_write_outcomes_for(&prepared.plan_outcomes);
    assert_eq!(
        writes.len(),
        1,
        "lock-free assembly emits one write outcome per Planned PDF"
    );
    match &writes[0] {
            ScanWriteOutcome::Written(report) => {
                assert_eq!(report.note_action, "none");
                assert_eq!(report.marker_action, "none");
            }
            other => panic!(
                "expected Written(none) for the unchanged Planned PDF, got {other:?}"
            ),
        }
}

#[test]
fn intake_affected_pdfs_include_late_audio_library_pdf() {
    let temp = tempfile::tempdir().expect("tempdir");
    let lib = temp.path().join("lib/chat");
    fs::create_dir_all(&lib).expect("mkdir");
    let library_pdf = lib.join("listen.pdf");
    fs::write(&library_pdf, b"%PDF").expect("write pdf");
    let intake = vec![
        IntakeMove {
            source: temp.path().join("xlib/chat/fresh.pdf"),
            destination: lib.join("fresh.pdf"),
            companions: Vec::new(),
        },
        IntakeMove {
            source: temp.path().join("xlib/chat/listen.mp3"),
            destination: lib.join("listen.mp3"),
            companions: Vec::new(),
        },
    ];
    let affected = intake_affected_pdfs(&intake);
    assert_eq!(affected, vec![lib.join("fresh.pdf"), library_pdf],);
}

#[test]
fn combined_asset_collisions_reject_shared_destinations() {
    // Conflicting image assets across the combined intake/library set
    // must be rejected with the existing `output_collision` guard:
    // two different plans writing the same asset destination cannot
    // both execute, whether both are existing, both are intake, or one
    // of each.
    let temp = tempfile::tempdir().expect("tempdir");
    let existing_pdf = temp.path().join("lib/a.pdf");
    let existing_note = temp.path().join("ref/a.md");
    let mut existing = minimal_plan(&existing_pdf, &existing_note);
    existing.image_assets.push(ImageAssetWrite {
        annotation_order: 0,
        source_path: temp.path().join("src-a.png"),
        dest_path: temp.path().join("shared.png"),
        vault_relative_dest_path: PathBuf::from("shared.png"),
        source_sha256: "x".to_string(),
        block_id: "b".to_string(),
        action: ImageAssetAction::Copy,
    });
    let new_pdf = temp.path().join("lib/b.pdf");
    let new_note = temp.path().join("ref/b.md");
    let mut intake_plan = minimal_plan(&new_pdf, &new_note);
    intake_plan.image_assets.push(ImageAssetWrite {
        annotation_order: 0,
        source_path: temp.path().join("src-b.png"),
        dest_path: temp.path().join("shared.png"),
        vault_relative_dest_path: PathBuf::from("shared.png"),
        source_sha256: "y".to_string(),
        block_id: "b".to_string(),
        action: ImageAssetAction::Copy,
    });
    let plans = [&existing, &intake_plan];
    let error = validate_planned_asset_collisions(&plans)
        .expect_err("shared asset destination must collide");
    assert_eq!(error.code, Some("output_collision"));
    // Distinct destinations must pass.
    intake_plan.image_assets[0].dest_path = temp.path().join("other.png");
    let plans_ok = [&existing, &intake_plan];
    validate_planned_asset_collisions(&plans_ok)
        .expect("distinct assets must not collide");
}

fn set_test_invocation_date(date: Option<&'static str>) {
    TEST_INVOCATION_DATE.with(|cell| cell.set(date));
    TEST_INVOCATION_DATE_READS.with(|reads| reads.set(0));
}

fn test_invocation_date_reads() -> usize {
    TEST_INVOCATION_DATE_READS.with(|reads| reads.get())
}

#[test]
fn invocation_date_is_pinned_before_the_first_prepare() {
    set_test_invocation_date(Some("2026-11-17"));
    let first = pin_invocation_date(None);
    TEST_INVOCATION_DATE.with(|cell| cell.set(Some("2026-11-18")));
    let retry = pin_invocation_date(Some(first.clone()));
    assert_eq!(first, "2026-11-17");
    assert_eq!(retry, "2026-11-17");
    assert_eq!(
        test_invocation_date_reads(),
        1,
        "a Some retry must not reread the clock"
    );
    set_test_invocation_date(None);
}

#[test]
fn prepare_retry_wrapper_reads_the_clock_once() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    fs::create_dir_all(bob_dir.join("lib")).expect("lib");
    let config = test_config(bob_dir);
    set_test_invocation_date(Some("2026-11-17"));
    let prepared = prepare_full_scan_with_retry_date(
        &config,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
        1,
        None,
        ScanScope::Library,
    )
    .expect("empty library prepares");
    assert_eq!(prepared.invocation_date, "2026-11-17");
    assert_eq!(
        test_invocation_date_reads(),
        1,
        "None must resolve the clock once for every retry path"
    );
    set_test_invocation_date(None);
}

#[test]
fn pre_snapshot_tracks_text_markdown_and_nested_assets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let pdf = bob_dir.join("lib/chat/live.pdf");
    fs::create_dir_all(pdf.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf, b"%PDF-1.4 fake").expect("pdf");
    let bundle = pdf.with_extension("textbundle");
    let sidecar = bundle.join("text.markdown");
    let source = bundle.join("assets/figure.png");
    fs::create_dir_all(source.parent().expect("assets")).expect("assets");
    fs::write(&sidecar, "Comment: Old content.\n").expect("sidecar");
    fs::write(&source, b"asset-v1").expect("source");
    let dest_dir = bob_dir.join("ref/chat/live.assets");
    fs::create_dir_all(&dest_dir).expect("dest dir");
    let dest = dest_dir.join("fig.png");
    fs::write(&dest, b"dest-v1").expect("dest");
    let mut states = BTreeMap::new();
    let mut owners = BTreeMap::new();
    snapshot_pdf_companion_states(
        &config,
        std::slice::from_ref(&pdf),
        &mut states,
        &mut owners,
    )
    .expect("snapshot");
    assert!(
        states.get(&sidecar).is_some_and(|state| state.exists),
        "text.markdown must be in the pre-planning read set"
    );
    assert!(
        states.get(&source).is_some_and(|state| state.exists),
        "nested source assets must be in the pre-planning read set"
    );
    assert!(
        states.get(&dest).is_some_and(|state| state.exists),
        "destination assets must be in the pre-planning read set"
    );
    let before = states.get(&sidecar).cloned().expect("sidecar state");
    fs::write(&sidecar, "Comment: New content.\n").expect("edit sidecar");
    let mut after = BTreeMap::new();
    let mut after_owners = BTreeMap::new();
    snapshot_pdf_companion_states(
        &config,
        std::slice::from_ref(&pdf),
        &mut after,
        &mut after_owners,
    )
    .expect("resnapshot");
    assert_ne!(
        after.get(&sidecar),
        Some(&before),
        "same-length text.markdown edits must change the snapshot"
    );
}

#[test]
fn pre_snapshot_tracks_image_note_sources() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let bob_dir = temp.path().join("vault");
    let _guard = crate::native::env::TestEnvGuard::set(&[(
        "HOME",
        Some(home.as_os_str()),
    )]);
    let screenshot = home.join("tmp/screenshots/20261018_104022.png");
    fs::create_dir_all(screenshot.parent().expect("parent"))
        .expect("screenshot dir");
    fs::write(&screenshot, b"image-note-source-bytes").expect("screenshot");
    let config = test_config(&bob_dir);
    let pdf = bob_dir.join("lib/papers/example.pdf");
    fs::create_dir_all(pdf.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf, b"%PDF-1.4 fake").expect("pdf");
    fs::write(
        pdf.with_extension("md"),
        "\
## Page 1

~/tmp/screenshots/20261018_104022.png
",
    )
    .expect("sidecar");
    let mut states = BTreeMap::new();
    let mut owners = BTreeMap::new();
    snapshot_pdf_companion_states(
        &config,
        std::slice::from_ref(&pdf),
        &mut states,
        &mut owners,
    )
    .expect("snapshot");
    assert!(
        states.get(&screenshot).is_some_and(|state| state.exists),
        "image-note source must be in the pre-planning read set"
    );
}

#[test]
fn planned_pdfs_keep_audio_out_of_the_pdf_list() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let pdf = bob_dir.join("lib/chat/live.pdf");
    let audio = bob_dir.join("lib/chat/live.mp3");
    fs::create_dir_all(pdf.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf, b"%PDF").expect("pdf");
    fs::write(&audio, b"ID3").expect("audio");
    let members = vec![pdf.clone(), audio.clone()];
    let pdfs = planned_pdfs_from_membership(
        &config,
        SyncOptions {
            dry_run: false,
            write_pdf: false,
            prefer: None,
            ignore_unannotated_sidecar: false,
            book_birth: None,
            birth_minute: None,
        },
        &[],
        &members,
        &[],
    )
    .expect("pdfs");
    assert_eq!(pdfs, vec![pdf]);
}

#[test]
fn read_set_changed_detects_markdown_sidecar_bytes() {
    let mut pre = BTreeMap::new();
    let path = PathBuf::from("/tmp/live.textbundle/text.markdown");
    pre.insert(
        path.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("old".to_string()),
        },
    );
    let mut post = pre.clone();
    assert_eq!(read_set_changed(&pre, &post, &[], &[]), None);
    post.insert(
        path.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("new".to_string()),
        },
    );
    assert_eq!(
        read_set_changed(&pre, &post, &[], &[]),
        Some(format!("input changed: {}", path.display()))
    );
}

#[test]
fn dest_asset_byte_change_is_not_retryable() {
    let dest_root = PathBuf::from("/tmp/ref/chat/live.assets");
    let dest = dest_root.join("fig.png");
    let mut pre = BTreeMap::new();
    pre.insert(
        dest.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("old".to_string()),
        },
    );
    let mut post = pre.clone();
    post.insert(
        dest.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("new".to_string()),
        },
    );
    let reason =
        read_set_changed(&pre, &post, &[], std::slice::from_ref(&dest_root))
            .expect("dest change");
    assert!(
            reason.contains("destination asset changed"),
            "dest vandalism must be classified as a destination-asset change: {reason}"
        );
    let error =
        destination_asset_changed_error(&format!("{reason} during planning"));
    assert_eq!(error.code, Some("scan_failed"));
    assert!(error.message.contains("scan inputs changed"));
    assert!(
        !is_inputs_changed_during_planning(&error),
        "dest-asset changes must fail closed without a source retry"
    );
    let source = scan_inputs_changed_error(
        "input changed: /tmp/text.markdown during planning",
    );
    assert_eq!(source.code, Some("inputs_changed"));
    assert!(is_inputs_changed_during_planning(&source));
}

fn located_task(
    path: &str,
    line_index: usize,
) -> crate::native::ref_tasks::LocatedRefTask {
    crate::native::ref_tasks::LocatedRefTask {
        path: path.to_string(),
        line_index,
        line: format!("- [ ] read {path}"),
        mark: ' ',
        block_id: Some("ref-a".to_string()),
        archived: false,
        residence: Some("sase".to_string()),
        closed_on: None,
        in_capture_target: true,
        queued: None,
    }
}

fn classify_pair(
    config: &Config,
    pdfs: &[PathBuf],
    old: &ScanInputEvidence,
    new: &ScanInputEvidence,
) -> ScanChange {
    let dest_roots = dest_asset_roots(config, pdfs);
    classify_scan_change(old, new, config, &dest_roots, &[], false)
}

fn write_two_pdfs(bob_dir: &Path) -> (Config, PathBuf, PathBuf) {
    let config = test_config(bob_dir);
    let pdf_a = bob_dir.join("lib/papers/a.pdf");
    let pdf_b = bob_dir.join("lib/papers/b.pdf");
    fs::create_dir_all(pdf_a.parent().expect("parent")).expect("mkdir");
    fs::write(&pdf_a, b"%PDF-1.4 a").expect("pdf a");
    fs::write(&pdf_b, b"%PDF-1.4 b").expect("pdf b");
    fs::create_dir_all(bob_dir.join("ref/papers")).expect("ref");
    fs::write(bob_dir.join("ref/papers/a.md"), "# A\n").expect("note a");
    fs::write(bob_dir.join("ref/papers/b.md"), "# B\n").expect("note b");
    fs::write(pdf_a.with_extension("md"), "sidecar a\n").expect("sidecar a");
    fs::write(pdf_b.with_extension("md"), "sidecar b\n").expect("sidecar b");
    (config, pdf_a, pdf_b)
}

fn xlib_membership_walks() -> usize {
    XLIB_MEMBERSHIP_WALKS.with(|walks| walks.get())
}

fn reset_xlib_membership_walks() {
    XLIB_MEMBERSHIP_WALKS.with(|walks| walks.set(0));
}

#[test]
fn scoped_evidence_skips_xlib_membership_and_survives_unreadable_xlib() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let xlib_pdf = bob_dir.join("xlib/papers/queued.pdf");
    fs::create_dir_all(xlib_pdf.parent().expect("xlib parent")).expect("xlib");
    fs::write(&xlib_pdf, b"%PDF-1.4 queued").expect("xlib pdf");
    let scope = ScanScope::Pdfs(vec![pdf_a.clone()]);
    reset_xlib_membership_walks();
    let evidence = capture_pre_scan_evidence(
        &config,
        std::slice::from_ref(&pdf_a),
        &[],
        &scope,
    )
    .expect("scoped pre-evidence");
    assert_eq!(
        xlib_membership_walks(),
        0,
        "scoped capture must not enumerate xlib"
    );
    assert_eq!(evidence.lib_pdfs, vec![pdf_a.clone()]);
    assert!(
        evidence.xlib_members.is_empty(),
        "scoped membership must leave xlib empty"
    );
    assert!(
        !evidence.pdf_hashes.contains_key(&pdf_b),
        "unselected library PDF bytes must not be hashed"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            xlib_pdf.parent().expect("xlib parent"),
            fs::Permissions::from_mode(0o000),
        )
        .expect("chmod xlib");
        if fs::read_dir(xlib_pdf.parent().expect("xlib parent")).is_ok() {
            let _ = fs::set_permissions(
                xlib_pdf.parent().expect("xlib parent"),
                fs::Permissions::from_mode(0o755),
            );
            return;
        }
        reset_xlib_membership_walks();
        capture_pre_scan_evidence(
            &config,
            std::slice::from_ref(&pdf_a),
            &[],
            &scope,
        )
        .expect("scoped capture must ignore unreadable xlib");
        assert_eq!(xlib_membership_walks(), 0);
        let full = capture_pre_scan_evidence(
            &config,
            &[pdf_a.clone(), pdf_b.clone()],
            &[],
            &ScanScope::Library,
        );
        assert!(
            full.is_err(),
            "full capture must still detect unreadable xlib"
        );
        assert!(xlib_membership_walks() >= 1);
        let _ = fs::set_permissions(
            xlib_pdf.parent().expect("xlib parent"),
            fs::Permissions::from_mode(0o755),
        );
    }
}

#[test]
fn companion_and_shared_target_owner_sets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let dest = bob_dir.join("sase.md");
    fs::write(&dest, "# SASE\n").expect("shared dest");
    let note_a = bob_dir.join("ref/papers/a.md");
    let note_b = bob_dir.join("ref/papers/b.md");
    let mut plan_a = minimal_plan(&pdf_a, &note_a);
    let mut plan_b = minimal_plan(&pdf_b, &note_b);
    plan_a
        .routed_intents
        .push(routed_intent(dest.clone(), pdf_a.clone()));
    plan_b
        .routed_intents
        .push(routed_intent(dest.clone(), pdf_b.clone()));
    let ctx = ScanContext::build_on(&config, "2026-11-17".to_string());
    let evidence = capture_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &[
            ScanPlanOutcome::Planned(Box::new(plan_a)),
            ScanPlanOutcome::Planned(Box::new(plan_b)),
        ],
        &ctx,
        &ScanScope::Library,
    )
    .expect("capture");
    let sidecar_a = pdf_a.with_extension("md");
    assert_eq!(
        evidence.owners.get(&sidecar_a),
        Some(&BTreeSet::from([pdf_a.clone()])),
        "each sidecar is owned only by its PDF"
    );
    assert_eq!(
        evidence.owners.get(&dest),
        Some(&BTreeSet::from([pdf_a.clone(), pdf_b.clone()])),
        "shared targets keep every owner"
    );
    assert!(
        !evidence
            .owners
            .get(&bob_dir.join("ref/papers/a.md"))
            .is_some_and(|owners| owners.contains(&pdf_b)),
        "PDF B does not own PDF A's ref note"
    );
}

#[test]
fn classifier_selects_own_pdf_and_source_changes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    let mut new = old.clone();
    let sidecar_a = pdf_a.with_extension("md");
    new.file_states.insert(
        sidecar_a.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("sidecar-changed".to_string()),
        },
    );
    match classify_pair(&config, &[pdf_a.clone(), pdf_b.clone()], &old, &new) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a.clone()]));
        }
        other => panic!("expected refresh of PDF A, got {other:?}"),
    }
    let mut new = old.clone();
    new.pdf_hashes
        .insert(pdf_b.clone(), "pdf-b-changed".to_string());
    match classify_pair(&config, &[pdf_a.clone(), pdf_b.clone()], &old, &new) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_b]));
        }
        other => panic!("expected refresh of PDF B, got {other:?}"),
    }
}

#[test]
fn classifier_selects_unowned_and_root_markdown_consumers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let daily = bob_dir.join("2026/day.md");
    fs::create_dir_all(daily.parent().expect("parent")).expect("day dir");
    fs::write(&daily, "# day\n").expect("daily");
    let root = bob_dir.join("sase.md");
    fs::write(&root, "# SASE\n").expect("root");
    let mut old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    old.markdown_paths.insert(daily.clone());
    old.markdown_paths.insert(root.clone());
    old.file_states.insert(
        daily.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-old".to_string()),
        },
    );
    old.file_states.insert(
        root.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("root-old".to_string()),
        },
    );
    old.observations.insert(
        pdf_a.clone(),
        PlanDependencyObservations {
            consulted_vault_links: true,
            ..PlanDependencyObservations::default()
        },
    );
    old.observations.insert(
        pdf_b.clone(),
        PlanDependencyObservations {
            consulted_parent_targets: true,
            ..PlanDependencyObservations::default()
        },
    );
    let mut unowned = old.clone();
    unowned.file_states.insert(
        daily.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-new".to_string()),
        },
    );
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &old,
        &unowned,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a.clone()]));
        }
        other => panic!("expected vault-link consumer, got {other:?}"),
    }
    let mut root_change = old.clone();
    root_change.file_states.insert(
        root,
        EvidenceFileState {
            exists: true,
            sha256: Some("root-new".to_string()),
        },
    );
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &old,
        &root_change,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a, pdf_b]));
        }
        other => {
            panic!("expected parent plus link consumers, got {other:?}")
        }
    }
}

#[test]
fn classifier_unions_owned_and_shared_dependencies() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let shared = bob_dir.join("area.md");
    fs::write(&shared, "# area\n").expect("area");
    let mut old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    old.markdown_paths.insert(shared.clone());
    old.file_states.insert(
        shared.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("area-old".to_string()),
        },
    );
    old.owners
        .entry(shared.clone())
        .or_default()
        .insert(pdf_a.clone());
    old.observations.insert(
        pdf_b.clone(),
        PlanDependencyObservations {
            consulted_vault_links: true,
            ..PlanDependencyObservations::default()
        },
    );
    let mut new = old.clone();
    new.file_states.insert(
        shared,
        EvidenceFileState {
            exists: true,
            sha256: Some("area-new".to_string()),
        },
    );
    match classify_pair(&config, &[pdf_a.clone(), pdf_b.clone()], &old, &new) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a, pdf_b]));
        }
        other => panic!("expected owned-plus-shared union, got {other:?}"),
    }
}

#[test]
fn classifier_selects_per_pdf_locator_line_shifts() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let mut old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    old.candidates
        .insert(pdf_a.clone(), vec![located_task("sase.md", 3)]);
    old.candidates
        .insert(pdf_b.clone(), vec![located_task("inbox.md", 1)]);
    let mut shifted = old.clone();
    shifted
        .candidates
        .insert(pdf_a.clone(), vec![located_task("sase.md", 8)]);
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &old,
        &shifted,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a.clone()]));
        }
        other => {
            panic!("expected candidate line shift of A, got {other:?}")
        }
    }
    let mut rest = old.clone();
    rest.index_rest_fingerprint = "follow-up-changed".to_string();
    match classify_pair(&config, &[pdf_a, pdf_b], &old, &rest) {
        ScanChange::Refresh { pdfs, reason } => {
            assert!(
                pdfs.is_empty(),
                "unrelated index data is finalization-only"
            );
            assert_eq!(reason, "reading-task locator changed");
        }
        other => panic!("expected empty refresh, got {other:?}"),
    }
}

#[test]
fn classifier_rebuilds_on_global_membership_config_ref_and_source() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let pdfs = [pdf_a.clone(), pdf_b.clone()];
    let old =
        capture_pre_scan_evidence(&config, &pdfs, &[], &ScanScope::Library)
            .expect("pre");

    let mut membership = old.clone();
    membership.lib_pdfs.push(bob_dir.join("lib/papers/c.pdf"));
    assert!(matches!(
        classify_pair(&config, &pdfs, &old, &membership),
        ScanChange::Rebuild { .. }
    ));

    let mut config_change = old.clone();
    let config_path = super::bob_config::config_path();
    config_change.file_states.insert(
        config_path,
        EvidenceFileState {
            exists: true,
            sha256: Some("config-new".to_string()),
        },
    );
    assert!(matches!(
        classify_pair(&config, &pdfs, &old, &config_change),
        ScanChange::Rebuild { .. }
    ));

    let mut ref_note = old.clone();
    let note_a = bob_dir.join("ref/papers/a.md");
    ref_note.file_states.insert(
        note_a,
        EvidenceFileState {
            exists: true,
            sha256: Some("ref-changed".to_string()),
        },
    );
    assert!(matches!(
        classify_pair(&config, &pdfs, &old, &ref_note),
        ScanChange::Rebuild { .. }
    ));

    let mut source = old.clone();
    let store = bob_dir.join(".bob/ref-sources/web/a--abc/source.md");
    source.source_store_paths.insert(store.clone());
    source.file_states.insert(
        store,
        EvidenceFileState {
            exists: true,
            sha256: Some("source".to_string()),
        },
    );
    assert!(matches!(
        classify_pair(&config, &pdfs, &old, &source),
        ScanChange::Rebuild { .. }
    ));
}

#[test]
fn classifier_dest_asset_precedes_other_mismatches() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let dest_dir = bob_dir.join("ref/papers/a.assets");
    fs::create_dir_all(&dest_dir).expect("assets");
    let dest = dest_dir.join("fig.png");
    fs::write(&dest, b"dest-v1").expect("dest");
    let old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    let mut new = old.clone();
    new.file_states.insert(
        dest.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("dest-vandalized".to_string()),
        },
    );
    new.lib_pdfs.push(bob_dir.join("lib/papers/c.pdf"));
    new.file_states.insert(
        pdf_a.with_extension("md"),
        EvidenceFileState {
            exists: true,
            sha256: Some("sidecar-too".to_string()),
        },
    );
    match classify_pair(&config, &[pdf_a, pdf_b], &old, &new) {
        ScanChange::DestinationAsset { reason } => {
            assert!(
                reason.contains("destination asset changed"),
                "dest-asset must win over global/owned churn: {reason}"
            );
            assert!(reason.contains(&dest.display().to_string()));
        }
        other => panic!("expected dest-asset failure, got {other:?}"),
    }
}

#[test]
fn markdown_snapshot_includes_vault_links_excluded_dirs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    let excluded = bob_dir.join("_templates/snippet.md");
    fs::create_dir_all(excluded.parent().expect("parent")).expect("mkdir");
    fs::write(&excluded, "# template\n").expect("template");
    let states = snapshot_vault_md_states(&config, &ScanScope::Library)
        .expect("snapshot");
    assert!(
            states.get(&excluded).is_some_and(|state| state.exists),
            "notes in directories vault_links reads and the dependency walker excludes must still be snapshotted"
        );
    let (dep_paths, warnings) =
        crate::native::capture_dependency_tasks::vault_note_paths(bob_dir);
    assert!(warnings.is_empty());
    assert!(
        !dep_paths.iter().any(|path| path.ends_with("snippet.md")),
        "the dependency walker must still exclude _templates"
    );
}

#[test]
fn empty_link_set_does_not_consult_vault_links() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let config = test_config(bob_dir);
    fs::create_dir_all(bob_dir.join("lib/papers")).expect("lib");
    fs::create_dir_all(bob_dir.join("ref/papers")).expect("ref");
    let pdf = bob_dir.join("lib/papers/example.pdf");
    let note = bob_dir.join("ref/papers/example.md");
    fs::write(&pdf, b"%PDF-1.4").expect("pdf");
    fs::write(&note, "# Example\n").expect("note");
    let sidecar = SidecarInput {
        path: pdf.with_extension("md"),
        annotations: parse_sidecar_markdown(
            "## Page 1\n\n> quoted text\ncomment\n",
        ),
    };
    let rendered = render_sidecar_highlights(
        &config,
        &pdf,
        &note,
        &ParsedNote::empty(),
        &sidecar,
        false,
    )
    .expect("render");
    assert!(
        !rendered.consulted_vault_links,
        "an empty ID set must not mark the plan as a vault-link consumer"
    );
}

#[test]
fn incomplete_failures_select_on_markdown_and_index_churn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let daily = bob_dir.join("2026/day.md");
    fs::create_dir_all(daily.parent().expect("parent")).expect("day dir");
    fs::write(&daily, "# day\n").expect("daily");
    let mut old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    old.markdown_paths.insert(daily.clone());
    old.file_states.insert(
        daily.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-old".to_string()),
        },
    );
    old.observations
        .insert(pdf_a.clone(), PlanDependencyObservations::unknown());
    old.observations
        .insert(pdf_b.clone(), PlanDependencyObservations::default());
    let mut markdown = old.clone();
    markdown.file_states.insert(
        daily,
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-new".to_string()),
        },
    );
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &old,
        &markdown,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a.clone()]));
        }
        other => {
            panic!("expected incomplete failure on markdown, got {other:?}")
        }
    }
    let mut rest = old.clone();
    rest.index_rest_fingerprint = "follow-up-changed".to_string();
    match classify_pair(&config, &[pdf_a.clone(), pdf_b], &old, &rest) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a]));
        }
        other => {
            panic!("expected incomplete failure on index rest, got {other:?}")
        }
    }
}

#[test]
fn live_union_preserves_prior_and_new_dependencies() {
    let pdf_a = PathBuf::from("/tmp/a.pdf");
    let pdf_b = PathBuf::from("/tmp/b.pdf");
    let shared = PathBuf::from("/tmp/shared.md");
    let mut old = ScanInputEvidence {
        pdf_hashes: BTreeMap::new(),
        file_states: BTreeMap::new(),
        lib_pdfs: Vec::new(),
        xlib_members: Vec::new(),
        intake_destinations: Vec::new(),
        owners: BTreeMap::from([(
            shared.clone(),
            BTreeSet::from([pdf_a.clone()]),
        )]),
        markdown_paths: BTreeSet::new(),
        source_store_paths: BTreeSet::new(),
        candidates: BTreeMap::new(),
        observations: BTreeMap::from([(
            pdf_a.clone(),
            PlanDependencyObservations {
                consulted_vault_links: false,
                consulted_parent_targets: false,
                consulted_lineage: false,
                complete: false,
            },
        )]),
        index_rest_fingerprint: String::new(),
        planned_pdfs: Vec::new(),
    };
    let live = ScanInputEvidence {
        pdf_hashes: BTreeMap::new(),
        file_states: BTreeMap::new(),
        lib_pdfs: Vec::new(),
        xlib_members: Vec::new(),
        intake_destinations: Vec::new(),
        owners: BTreeMap::from([(
            shared.clone(),
            BTreeSet::from([pdf_b.clone()]),
        )]),
        markdown_paths: BTreeSet::new(),
        source_store_paths: BTreeSet::new(),
        candidates: BTreeMap::new(),
        observations: BTreeMap::from([(
            pdf_a.clone(),
            PlanDependencyObservations {
                consulted_vault_links: true,
                consulted_parent_targets: true,
                consulted_lineage: true,
                complete: true,
            },
        )]),
        index_rest_fingerprint: String::new(),
        planned_pdfs: Vec::new(),
    };
    merge_live_dependencies_into_comparison_old(&mut old, &live);
    let owners = old.owners.get(&shared).expect("shared owners");
    assert!(owners.contains(&pdf_a));
    assert!(owners.contains(&pdf_b));
    let obs = old.observations.get(&pdf_a).expect("obs");
    assert!(obs.consulted_vault_links);
    assert!(obs.consulted_parent_targets);
    assert!(obs.consulted_lineage);
    assert!(
        !obs.complete,
        "prior incomplete stays conservative over a complete replacement"
    );
}

#[test]
fn live_vault_link_acquisition_selects_unowned_markdown() {
    // A sidecar edit that makes a plan start consulting vault links must
    // select an unowned Markdown edit arriving during its refresh. Old
    // evidence has no vault-link consumer; live evidence does; the union
    // drives the pre/post comparison.
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let daily = bob_dir.join("2026/day.md");
    fs::create_dir_all(daily.parent().expect("parent")).expect("day dir");
    fs::write(&daily, "# day\n").expect("daily");
    let mut old = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    old.markdown_paths.insert(daily.clone());
    old.file_states.insert(
        daily.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-old".to_string()),
        },
    );
    old.observations
        .insert(pdf_a.clone(), PlanDependencyObservations::default());
    old.observations
        .insert(pdf_b.clone(), PlanDependencyObservations::default());
    let mut live = old.clone();
    live.observations.insert(
        pdf_a.clone(),
        PlanDependencyObservations {
            consulted_vault_links: true,
            ..PlanDependencyObservations::default()
        },
    );
    let mut comparison_old = old.clone();
    merge_live_dependencies_into_comparison_old(&mut comparison_old, &live);
    let mut new = comparison_old.clone();
    new.file_states.insert(
        daily.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("daily-new".to_string()),
        },
    );
    match classify_pair(&config, &[pdf_a.clone(), pdf_b], &comparison_old, &new)
    {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a]));
        }
        other => {
            panic!("live vault-link must select its PDF, got {other:?}")
        }
    }
}

#[test]
fn clean_baseline_drops_obsolete_owners() {
    // After convergence only live owners remain: editing a former target
    // must not replan the PDF.
    let temp = tempfile::tempdir().expect("tempdir");
    let bob_dir = temp.path();
    let (config, pdf_a, pdf_b) = write_two_pdfs(bob_dir);
    let former = bob_dir.join("former.md");
    let current = bob_dir.join("current.md");
    fs::write(&former, "# former\n").expect("former");
    fs::write(&current, "# current\n").expect("current");
    let mut clean = capture_pre_scan_evidence(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &[],
        &ScanScope::Library,
    )
    .expect("pre");
    for path in [&former.clone(), &current.clone()] {
        clean.markdown_paths.insert(path.clone());
        clean.file_states.insert(
            path.clone(),
            EvidenceFileState {
                exists: true,
                sha256: Some("v1".to_string()),
            },
        );
    }
    clean
        .owners
        .entry(current.clone())
        .or_default()
        .insert(pdf_a.clone());
    clean
        .observations
        .insert(pdf_a.clone(), PlanDependencyObservations::default());
    clean
        .observations
        .insert(pdf_b.clone(), PlanDependencyObservations::default());
    let mut edited_former = clean.clone();
    edited_former.file_states.insert(
        former.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("v2".to_string()),
        },
    );
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &clean,
        &edited_former,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert!(
                pdfs.is_empty(),
                "former target must not replan after ownership replacement"
            );
        }
        other => panic!("expected finalization-only, got {other:?}"),
    }
    let mut edited_current = clean.clone();
    edited_current.file_states.insert(
        current.clone(),
        EvidenceFileState {
            exists: true,
            sha256: Some("v2".to_string()),
        },
    );
    match classify_pair(
        &config,
        &[pdf_a.clone(), pdf_b.clone()],
        &clean,
        &edited_current,
    ) {
        ScanChange::Refresh { pdfs, .. } => {
            assert_eq!(pdfs, BTreeSet::from([pdf_a]));
        }
        other => panic!("current target must replan, got {other:?}"),
    }
}

#[test]
fn typed_changes_carry_stale_reasons() {
    let refresh = ScanChange::Refresh {
        pdfs: BTreeSet::new(),
        reason: "input changed: day.md".to_string(),
    };
    assert!(matches!(refresh, ScanChange::Refresh { .. }));
    let rebuild = ScanChange::Rebuild {
        reason: "library membership changed".to_string(),
    };
    assert!(matches!(rebuild, ScanChange::Rebuild { .. }));
    let dest = ScanChange::DestinationAsset {
        reason: "destination asset changed: fig.png".to_string(),
    };
    match dest {
        ScanChange::DestinationAsset { reason } => {
            assert!(reason.contains("destination asset changed"));
            let error = destination_asset_changed_error(&reason);
            assert_eq!(error.code, Some("scan_failed"));
        }
        other => panic!("expected dest-asset change, got {other:?}"),
    }
}
