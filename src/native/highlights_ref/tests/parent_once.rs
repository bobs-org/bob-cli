//! Reading-task parents resolve lazily, once per scan: an archived ref that
//! does not reopen never reads parents (so it records no parent
//! dependency), a reopen still lands in its open source parent or falls
//! back to the inbox, and one `ScanContext` scans parent candidates at most
//! once however many PDFs it plans.
use super::*;

const READ_MARKER: &str = "- status: read\n- parent: obsidian\n";
const WIP_MARKER: &str = "- status: wip\n- parent: obsidian\n";
const AREA_NOTE: &str = "---\ntype: \"[[area]]\"\n---\n\n# Obsidian\n";

fn note_opts() -> SyncOptions {
    SyncOptions {
        dry_run: false,
        write_pdf: false,
        prefer: None,
        ignore_unannotated_sidecar: false,
        book_birth: None,
        birth_minute: None,
    }
}

/// Birth `lib/<stem>.pdf` as read under `obsidian`, then archive its
/// closed reading task into `done/obsidian_done.md` the way the done
/// archiver does: the line leaves the parent and keeps its residence
/// through the archive's `parent:`.
fn seed_archived_ref(config: &Config, stem: &str) -> PathBuf {
    let bob = &config.bob_dir;
    let parent = bob.join("obsidian.md");
    if !parent.exists() {
        write_test_file(&parent, AREA_NOTE);
    }
    let pdf = bob.join(format!("lib/{stem}.pdf"));
    write_pdf_with_marker(&pdf, READ_MARKER, false);
    let plan =
        plan_single_pdf_sync(config, &pdf, note_opts()).expect("birth plan");
    execute_pdf_sync_inner(config, &plan, &mut RunWriteState::default(), None)
        .expect("birth write");

    let block = format!("^ref-{stem}");
    let parent_text = fs::read_to_string(&parent).expect("read parent");
    let task = parent_text
        .lines()
        .find(|line| line.split_whitespace().any(|word| word == block))
        .unwrap_or_else(|| panic!("born task for {stem}:\n{parent_text}"))
        .to_string();
    assert!(task.starts_with("- [x]"), "read births close: {task}");
    let kept: String = parent_text
        .lines()
        .filter(|line| !line.split_whitespace().any(|word| word == block))
        .map(|line| format!("{line}\n"))
        .collect();
    write_test_file(&parent, &kept);
    let archive = bob.join("done/obsidian_done.md");
    let mut archived = fs::read_to_string(&archive)
        .unwrap_or_else(|_| "---\nparent: \"[[obsidian]]\"\n---\n\n".into());
    archived.push_str(&task);
    archived.push('\n');
    write_test_file(&archive, &archived);
    pdf
}

fn archived_vault(
    name: &str,
    stems: &[String],
) -> (TestDir, Config, Vec<PathBuf>) {
    let bob = temp_bob_dir(name);
    let config = test_config_for_bob_dir(bob.to_path_buf());
    let pdfs = stems
        .iter()
        .map(|stem| seed_archived_ref(&config, stem))
        .collect();
    (bob, config, pdfs)
}

fn reopen(pdf: &Path) {
    write_pdf_with_marker(pdf, WIP_MARKER, true);
}

fn reading_kind(plan: &PdfSyncPlan) -> ReadingTaskKind {
    plan.reading_task_plan
        .as_ref()
        .expect("v2 reading plan")
        .kind
        .clone()
}

fn reopen_destination(plan: &PdfSyncPlan) -> (String, bool) {
    let reading = plan.reading_task_plan.as_ref().expect("v2 reading plan");
    assert_eq!(reading.kind, ReadingTaskKind::Reopen);
    match &reading.action {
        ReadingTaskAction::Insert {
            destination_route,
            warning_child,
            ..
        } => (destination_route.clone(), warning_child.is_some()),
        other => panic!("reopen inserts, got {other:?}"),
    }
}

/// Plan `pdfs` in `ctx`, returning the plans and how many parent-candidate
/// scans planning ran on this thread, through the cache or around it.
fn plan_all(
    config: &Config,
    pdfs: &[PathBuf],
    ctx: &ScanContext,
) -> (Vec<PdfSyncPlan>, usize) {
    let before = crate::native::parent_notes::candidate_scans_on_this_thread();
    let plans = pdfs
        .iter()
        .map(|pdf| plan_pdf_sync(config, pdf, note_opts(), ctx).expect("plan"))
        .collect();
    let scans =
        crate::native::parent_notes::candidate_scans_on_this_thread() - before;
    (plans, scans)
}

#[test]
fn archived_terminal_without_reopen_never_reads_parents() {
    let (_bob, config, pdfs) =
        archived_vault("parent-once-quiet", &["quiet".to_string()]);
    let ctx = ScanContext::build(&config);
    let (plans, scans) = plan_all(&config, &pdfs, &ctx);
    let plan = &plans[0];
    assert_eq!(reading_kind(plan), ReadingTaskKind::ClosedTerminal);
    assert!(
        !plan.observations.consulted_parent_targets,
        "a ref that does not reopen must not depend on parent notes"
    );
    assert_eq!(scans, 0, "planning must not scan parent candidates");
    assert_eq!(ctx.parent_candidate_scans(), 0);
}

#[test]
fn reopen_resolves_an_open_source_parent() {
    let (_bob, config, pdfs) =
        archived_vault("parent-once-open", &["again".to_string()]);
    reopen(&pdfs[0]);
    let ctx = ScanContext::build(&config);
    let plan =
        plan_pdf_sync(&config, &pdfs[0], note_opts(), &ctx).expect("plan");
    assert_eq!(reopen_destination(&plan), ("obsidian".to_string(), false));
    assert!(plan.observations.consulted_parent_targets);
    assert_eq!(ctx.parent_candidate_scans(), 1);
}

#[test]
fn reopen_falls_back_to_the_inbox_when_the_source_parent_is_closed() {
    let (_bob, config, pdfs) =
        archived_vault("parent-once-closed", &["again".to_string()]);
    write_test_file(
        &config.bob_dir.join("obsidian.md"),
        "---\ntype: \"[[project]]\"\nstatus: done\n---\n\n# Obsidian\n",
    );
    reopen(&pdfs[0]);
    let ctx = ScanContext::build(&config);
    let plan =
        plan_pdf_sync(&config, &pdfs[0], note_opts(), &ctx).expect("plan");
    assert_eq!(reopen_destination(&plan), ("mac_inbox".to_string(), true));
    assert!(plan.observations.consulted_parent_targets);
}

#[test]
fn reopen_falls_back_to_the_inbox_when_the_source_parent_is_missing() {
    let (_bob, config, pdfs) =
        archived_vault("parent-once-missing", &["again".to_string()]);
    fs::remove_file(config.bob_dir.join("obsidian.md")).expect("drop parent");
    reopen(&pdfs[0]);
    let ctx = ScanContext::build(&config);
    let plan =
        plan_pdf_sync(&config, &pdfs[0], note_opts(), &ctx).expect("plan");
    assert_eq!(reopen_destination(&plan), ("mac_inbox".to_string(), true));
    // The done archive no longer pairs with a live source, so the archived
    // task has no residence to resolve: the locator index, not a parent
    // read, decides this fallback.
    assert!(!plan.observations.consulted_parent_targets);
    assert_eq!(ctx.parent_candidate_scans(), 0);
}

/// Scaling guard in the spirit of capture latency budgets: planning more
/// archived PDFs in one scan must not scan parent candidates more often.
/// Half of each set reopens (and so resolves a parent); half stays quiet.
#[test]
fn one_scan_scans_parent_candidates_at_most_once_at_any_size() {
    const N: usize = 2;
    for count in [N, 4 * N] {
        let stems = (0..count)
            .map(|index| format!("archived-{index}"))
            .collect::<Vec<_>>();
        let (_bob, config, pdfs) =
            archived_vault(&format!("parent-once-scale-{count}"), &stems);
        for pdf in pdfs.iter().step_by(2) {
            reopen(pdf);
        }
        let ctx = ScanContext::build(&config);
        let (plans, scans) = plan_all(&config, &pdfs, &ctx);
        let reopened = plans
            .iter()
            .filter(|plan| reading_kind(plan) == ReadingTaskKind::Reopen)
            .count();
        assert_eq!(reopened, count / 2, "half of {count} PDFs reopen");
        assert!(
            scans <= 1,
            "{count} archived PDFs scanned parent candidates {scans} times"
        );
        assert!(ctx.parent_candidate_scans() <= 1);
    }
}
