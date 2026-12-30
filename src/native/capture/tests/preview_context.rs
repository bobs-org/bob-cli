//! Preview request-context guards: one `capture --dry-run` shares a
//! single Tasks settings read, a single theme Catalog, a single note
//! catalog walk, and a single link-resolver index across the planner and
//! the budget's before/after close vaults.

use super::*;
use crate::native::env::TestEnvGuard;

pub(super) fn preview_request(vault: &Path, raw_text: &str) -> CaptureRequest {
    CaptureRequest {
        bob_dir: vault.to_path_buf(),
        dry_run: true,
        copy_text: false,
        forced_clip: None,
        forced_destination_flags: Vec::new(),
        forced_route: None,
        forced_section: None,
        forced_sub_bullet_target: None,
        forced_drawer: None,
        inbox_routes: Vec::new(),
        move_in: None,
        mail_close: None,
        agent_todos: None,
        expect_clip_sha256: None,
        no_clip: true,
        no_ref: true,
        pull_in: None,
        jump_offer: None,
        complete_offers: Vec::new(),
        cancel_offers: Vec::new(),
        offer_verdicts: Vec::new(),
        carry: Vec::new(),
        refuse_override: false,
        require_inbox_route_choice: false,
        require_pull_in_choice: false,
        expect_past_windows: None,
        expect_took_zero: None,
        took: None,
        took_raw: None,
        argv: false,
        template_origin: None,
        raw_text: raw_text.to_string(),
        req_choice: false,
        req_selection: None,
        gap_note: None,
        selection: crate::native::task_complete::SuccessorSelection::None,
    }
}

fn preview_vault(
    with_themes: bool,
) -> (tempfile::TempDir, PathBuf, PathBuf, TestEnvGuard) {
    let temp = tempfile::tempdir().expect("temp vault");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(&vault).expect("vault dir");
    let settings = vault.join(".obsidian/plugins/obsidian-tasks-plugin");
    std::fs::create_dir_all(&settings).expect("tasks settings dir");
    std::fs::write(
        settings.join("data.json"),
        r##"{"globalFilter":"#task","statusSettings":{"coreStatuses":[{"symbol":" ","name":"Todo","type":"TODO"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses":[]}}"##,
    )
    .expect("tasks settings");
    let day_file = vault.join("20261024.md");
    std::fs::write(&day_file, "## Pomodoros\n- [ ] (**0800-0830**) BUILD\n")
        .expect("day file");
    std::fs::write(vault.join("sase.md"), "- [ ] #task Work ^foo\n")
        .expect("note");
    let config = temp.path().join("config.yml");
    if with_themes {
        std::fs::write(
            &config,
            "plan:\nthemes:\n  BUILD: yellow\n  PLAN: blue\n",
        )
        .expect("config");
    } else {
        std::fs::write(&config, "plan:\n").expect("config");
    }
    let guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_DAY_FILE", Some(day_file.as_os_str())),
        ("BOB_NOW", Some(std::ffi::OsStr::new("2026-10-24 08:00:00"))),
    ]);
    (temp, vault, day_file, guard)
}

fn plan_and_budget(vault: &Path, raw_text: &str) -> PlannedCaptureBatch {
    let _request_scope = super::super::request_context::RequestScope::enter();
    let request = preview_request(vault, raw_text);
    let mut batch =
        plan_capture_batch(&request, None).expect("plan preview capture");
    crate::native::capture::budget::append_plan_budget(&request, &mut batch)
        .expect("plan budget");
    let _ =
        crate::native::capture::budget::append_theme_refs(&request, &mut batch);
    crate::native::capture::budget::append_unconfigured_theme_warnings(
        &request, &mut batch,
    );
    let _ = crate::native::capture::open_notes::build_open_notes(vault, &batch);
    batch
}

#[test]
fn plain_preview_shares_one_settings_read_and_no_other_loads() {
    let (_temp, vault, _day, _guard) = preview_vault(false);
    let settings_before =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_before =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_before =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    let batch = plan_and_budget(&vault, "buy milk");
    let settings_after =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_after =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_after =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    assert_eq!(
        settings_after - settings_before,
        1,
        "plain preview must read Tasks settings exactly once"
    );
    assert_eq!(
        catalog_after - catalog_before,
        0,
        "plain preview must not load the theme catalog"
    );
    assert_eq!(
        resolver_after - resolver_before,
        0,
        "plain preview with no links must not build the resolver index"
    );
    assert_eq!(
        batch.catalog_walks, 0,
        "plain preview must not walk the note catalog"
    );
    assert!(
        batch.snapshot_read_counts.is_empty(),
        "plain preview must not read snapshot bytes: {:?}",
        batch.snapshot_read_counts
    );
    assert!(
        batch.mark_stats.disk_note_reads.is_empty(),
        "plain preview must not read untouched notes for marks: {:?}",
        batch.mark_stats.disk_note_reads
    );
    assert!(
        batch.mark_stats.agent_reads.is_empty(),
        "plain preview must not read agent notes for marks: {:?}",
        batch.mark_stats.agent_reads
    );
    assert!(
        batch.mark_stats.clock_reads.is_empty(),
        "plain preview must not read clock-policy notes for marks: {:?}",
        batch.mark_stats.clock_reads
    );
    assert_eq!(
        batch.mark_stats.note_scans, 0,
        "plain preview must perform zero mark scans"
    );
}

#[test]
fn typed_preview_shares_one_catalog_load() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let settings_before =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_before =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_before =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    let batch = plan_and_budget(&vault, "#BUILD buy milk");
    let settings_after =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_after =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_after =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    assert_eq!(
        settings_after - settings_before,
        1,
        "typed preview must read Tasks settings exactly once"
    );
    assert!(
        catalog_after - catalog_before <= 1,
        "typed preview must load the theme catalog at most once, got {}",
        catalog_after - catalog_before
    );
    assert_eq!(
        resolver_after - resolver_before,
        0,
        "typed preview with no links must not build the resolver index"
    );
    assert!(
        batch.catalog_walks <= 1,
        "typed preview must walk the note catalog at most once, got {}",
        batch.catalog_walks
    );
}

#[test]
fn start_preview_shares_one_settings_one_catalog_one_resolver() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let settings_before =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_before =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_before =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    let batch = plan_and_budget(&vault, "=BUILD");
    let settings_after =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_after =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_after =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    assert_eq!(
        settings_after - settings_before,
        1,
        "start preview must read Tasks settings exactly once across the planner and both off-clock passes"
    );
    assert!(
        catalog_after - catalog_before <= 1,
        "start preview must load the theme catalog at most once, got {}",
        catalog_after - catalog_before
    );
    assert!(
        resolver_after - resolver_before <= 1,
        "start preview must build the resolver index at most once across before/after vaults, got {}",
        resolver_after - resolver_before
    );
    assert!(
        batch.catalog_walks <= 1,
        "start preview must walk the note catalog at most once, got {}",
        batch.catalog_walks
    );
}

#[test]
fn link_preview_shares_one_resolver_build() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let settings_before =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_before =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_before =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    let batch = plan_and_budget(&vault, "@sase+foo new task");
    let settings_after =
        crate::native::task_status_hooks::test_settings_read_count(&vault);
    let catalog_after =
        crate::native::pomodoro_themes::test_catalog_load_count(&vault);
    let resolver_after =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    assert_eq!(
        settings_after - settings_before,
        1,
        "link preview must read Tasks settings exactly once"
    );
    assert!(
        catalog_after - catalog_before <= 1,
        "link preview must load the theme catalog at most once, got {}",
        catalog_after - catalog_before
    );
    assert!(
        resolver_after - resolver_before <= 1,
        "link preview must build the resolver index at most once, got {}",
        resolver_after - resolver_before
    );
    assert!(
        batch.catalog_walks <= 1,
        "link preview must walk the note catalog at most once, got {}",
        batch.catalog_walks
    );
}

fn owner_resolution(
    vault: &Path,
) -> crate::native::vault_links::LinkResolution {
    crate::native::vault_links::VaultLinkResolver::new(vault)
        .resolve(Path::new("20261024.md"), "owner")
}

fn write_owner_note(vault: &Path) {
    std::fs::create_dir_all(vault.join("areas")).expect("areas dir");
    std::fs::write(vault.join("areas/owner.md"), "# Owner\n")
        .expect("owner note");
}

#[test]
fn outside_request_scope_a_new_resolver_sees_a_note_written_after_the_previous()
{
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let first = crate::native::vault_links::VaultLinkResolver::new(&vault);
    let _ = first.note_index();
    write_owner_note(&vault);
    assert_eq!(
        owner_resolution(&vault),
        crate::native::vault_links::LinkResolution::Found(PathBuf::from(
            "areas/owner.md"
        )),
        "outside a request scope a new resolver must not reuse the previous index"
    );
}

#[test]
fn resolver_after_finished_capture_batch_does_not_reuse_that_batch_index() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let _batch = plan_and_budget(&vault, "@sase+foo new task");
    write_owner_note(&vault);
    assert_eq!(
        owner_resolution(&vault),
        crate::native::vault_links::LinkResolution::Found(PathBuf::from(
            "areas/owner.md"
        )),
        "a resolver built after a finished capture batch must not reuse that batch's index"
    );
}

#[test]
fn nested_request_scope_keeps_the_outer_resolver_index() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let before =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    let outer = super::super::request_context::RequestScope::enter();
    let first = crate::native::vault_links::VaultLinkResolver::new(&vault);
    let _ = first.note_index();
    let after_outer =
        crate::native::vault_links::test_resolver_index_build_count(&vault);
    assert_eq!(after_outer, before + 1, "outer scope builds the index once");
    {
        let _inner = super::super::request_context::RequestScope::enter();
        let nested = crate::native::vault_links::VaultLinkResolver::new(&vault);
        let _ = nested.note_index();
        assert_eq!(
            crate::native::vault_links::test_resolver_index_build_count(&vault),
            after_outer,
            "nested scope must not clear the outer resolver index"
        );
    }
    let after_inner =
        crate::native::vault_links::VaultLinkResolver::new(&vault);
    let _ = after_inner.note_index();
    assert_eq!(
        crate::native::vault_links::test_resolver_index_build_count(&vault),
        after_outer,
        "dropping the inner scope must leave the outer facts in place"
    );
    drop(outer);
    let after_drop = crate::native::vault_links::VaultLinkResolver::new(&vault);
    let _ = after_drop.note_index();
    assert_eq!(
        crate::native::vault_links::test_resolver_index_build_count(&vault),
        after_outer + 1,
        "dropping the outer scope must stop serving the batch index"
    );
}

#[test]
fn outside_request_scope_settings_read_sees_a_write_on_the_same_thread() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let first = crate::native::task_status_hooks::read_tasks_settings(&vault);
    assert_eq!(first.global_filter, "#task");
    let settings = vault.join(".obsidian/plugins/obsidian-tasks-plugin");
    std::fs::write(
        settings.join("data.json"),
        r##"{"globalFilter":"#work","statusSettings":{"coreStatuses":[{"symbol":" ","name":"Todo","type":"TODO"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses":[]}}"##,
    )
    .expect("rewrite tasks settings");
    let second = crate::native::task_status_hooks::read_tasks_settings(&vault);
    assert_eq!(
        second.global_filter, "#work",
        "outside a request scope settings must not reuse a previous read"
    );
}

#[test]
fn settings_after_finished_capture_batch_do_not_reuse_that_batch_cache() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let _batch = plan_and_budget(&vault, "buy milk");
    let settings = vault.join(".obsidian/plugins/obsidian-tasks-plugin");
    std::fs::write(
        settings.join("data.json"),
        r##"{"globalFilter":"#work","statusSettings":{"coreStatuses":[{"symbol":" ","name":"Todo","type":"TODO"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses":[]}}"##,
    )
    .expect("rewrite tasks settings");
    let after = crate::native::task_status_hooks::read_tasks_settings(&vault);
    assert_eq!(
        after.global_filter, "#work",
        "settings read after a finished capture batch must not reuse that batch's cache"
    );
}

#[test]
fn outside_request_scope_catalog_load_sees_a_theme_written_after_the_previous()
{
    let cache_home = tempfile::tempdir().expect("cache home");
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let _cache = crate::native::env::TestEnvGuard::set(&[(
        "XDG_CACHE_HOME",
        Some(cache_home.path().as_os_str()),
    )]);
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 24).unwrap();
    let first =
        crate::native::pomodoro_themes::Catalog::load(&vault, today, false)
            .expect("first catalog load");
    assert!(
        first.get("snack").is_none(),
        "snack must be absent before the history note exists"
    );
    let history = vault.join("2025/20251201.md");
    std::fs::create_dir_all(history.parent().unwrap()).expect("year dir");
    std::fs::write(
        &history,
        "## Pomodoros\n- [x] (**0900-0930** [t:: 30m]) — SNACK\n",
    )
    .expect("history note");
    let second =
        crate::native::pomodoro_themes::Catalog::load(&vault, today, false)
            .expect("second catalog load");
    assert!(
        second.get("snack").is_some(),
        "outside a request scope a catalog load must not reuse the previous catalog"
    );
}

#[test]
fn catalog_after_finished_capture_batch_does_not_reuse_that_batch_catalog() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let (_temp, vault, _day, _guard) = preview_vault(true);
    let _cache = crate::native::env::TestEnvGuard::set(&[(
        "XDG_CACHE_HOME",
        Some(cache_home.path().as_os_str()),
    )]);
    let _batch = plan_and_budget(&vault, "#BUILD buy milk");
    let history = vault.join("2025/20251201.md");
    std::fs::create_dir_all(history.parent().unwrap()).expect("year dir");
    std::fs::write(
        &history,
        "## Pomodoros\n- [x] (**0900-0930** [t:: 30m]) — SNACK\n",
    )
    .expect("history note");
    let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 24).unwrap();
    let after =
        crate::native::pomodoro_themes::Catalog::load(&vault, today, false)
            .expect("catalog after batch");
    assert!(
        after.get("snack").is_some(),
        "a catalog load after a finished capture batch must not reuse that batch's catalog"
    );
}

/// A pasted link list resolves every parent against one read of the vault's
/// parent notes, however many links it holds.
#[test]
fn a_link_list_reads_the_parent_notes_once() {
    let (_temp, vault, _config, _env) = preview_vault(false);
    for route in ["sase", "books"] {
        std::fs::write(
            vault.join(format!("{route}.md")),
            format!("---\ntype: \"[[area]]\"\n---\n# {route}\n"),
        )
        .expect("write area");
    }
    let draft = "https://example.com/1 @sase\n\
                 https://example.com/2 @books\n\
                 https://example.com/3 @sase";
    let mut request = preview_request(&vault, draft);
    request.no_ref = false;

    let before = crate::native::parent_notes::candidate_scans_on_this_thread();
    let planned =
        plan_capture_batch(&request, Some(&UrlRoutingPolicy::default()))
            .expect("the list plans");
    let scans =
        crate::native::parent_notes::candidate_scans_on_this_thread() - before;

    let parents = planned
        .items
        .iter()
        .map(|item| {
            let reference = item.result.r#ref.as_ref().expect("a reference");
            reference.parent.route.as_str()
        })
        .collect::<Vec<_>>();
    assert_eq!(parents, ["sase", "books", "sase"]);
    assert_eq!(scans, 1);
}

#[test]
fn no_relevant_rows_means_no_extra_mark_reads() {
    let (_temp, vault, _day, _guard) = preview_vault(true);
    for draft in ["=BUILD", "buy milk", "@sase+foo plain note"] {
        let batch = plan_and_budget(&vault, draft);
        assert!(
            batch.mark_stats.disk_note_reads.is_empty(),
            "{draft}: unexpected disk note reads {:?}",
            batch.mark_stats.disk_note_reads
        );
        assert!(
            batch.mark_stats.agent_reads.is_empty(),
            "{draft}: unexpected agent reads {:?}",
            batch.mark_stats.agent_reads
        );
        assert!(
            batch.mark_stats.clock_reads.is_empty(),
            "{draft}: unexpected clock reads {:?}",
            batch.mark_stats.clock_reads
        );
        assert_eq!(
            batch.mark_stats.note_scans, 0,
            "{draft}: expected zero mark scans"
        );
    }
}

#[test]
fn repeated_links_keep_mark_reads_and_structural_scans_flat() {
    use crate::native::markdown::test_structure_passes;

    fn run_with_links(
        count: usize,
        draft: &str,
        running: bool,
    ) -> (PlannedCaptureBatch, usize) {
        let temp = tempfile::tempdir().expect("temp vault");
        let vault = temp.path().join("vault");
        let write = |rel: &str, text: &str| {
            let path = vault.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).expect("dirs");
            std::fs::write(path, text).expect("write");
        };
        write(
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            r##"{"globalFilter":"#task","statusSettings":{"coreStatuses":[{"symbol":" ","name":"Todo","type":"TODO"},{"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},{"symbol":"x","name":"Done","type":"DONE"}],"customStatuses":[]}}"##,
        );
        write("area.md", "---\ntype: \"[[area]]\"\noffclock: true\n---\n");
        let tasks: String = (0..count)
            .map(|i| {
                format!("- [/] #task TODO: work {i} [[agents/2026/a1]] ^t{i}\n")
            })
            .collect();
        write(
            "work.md",
            &format!(
                "---\ntype: \"[[project]]\"\nparent: \"[[area]]\"\n---\n## Tasks\n{tasks}"
            ),
        );
        write(
            "agents/2026/a1.md",
            "---\nagent: a1\nrun: r1\norigin: dispatch\ndispatch_host: apollo\nstate: running\nstate_since: 2026-10-24T07:50:00+00:00\nobserved_at: 2026-10-24T07:55:00+00:00\nevidence: 0\n---\n",
        );
        let links: String = (0..count)
            .map(|i| format!("\t- [[work#^t{i}]]\n"))
            .collect();
        let header = if running {
            "- [ ] (**0800-0830** [t:: 30m]) — BUILD\n"
        } else {
            "- [ ] () — BUILD\n"
        };
        let day_file = vault.join("2026/20261024.md");
        write(
            "2026/20261024.md",
            &format!("## Pomodoros\n{header}{links}"),
        );
        let config = temp.path().join("config.yml");
        std::fs::write(
            &config,
            concat!(
                "agents:\n  folder: agents\n  machines:\n",
                "    - name: apollo\n      color: orange\n",
                "themes:\n  BUILD: yellow\n",
            ),
        )
        .expect("config");
        let _guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(day_file.as_os_str())),
            ("BOB_NOW", Some(std::ffi::OsStr::new("2026-10-24 08:25:00"))),
            ("TZ", Some(std::ffi::OsStr::new("UTC0"))),
        ]);
        let before = test_structure_passes();
        let batch = plan_and_budget(&vault, draft);
        let passes = test_structure_passes() - before;
        (batch, passes)
    }

    // Repeat N=3 then 4N=12 links with the same target, agent, and clock-policy notes
    // across both a Pomodoro start (`=BUILD`) and a Pomodoro close (`x`, all carried).
    for (draft, running) in [("=BUILD", false), ("x", true)] {
        let (small, small_passes) = run_with_links(3, draft, running);
        let (large, large_passes) = run_with_links(12, draft, running);

        // Sanity-check that marks were actually attached to all 3 / 12 links.
        let count_marked_ledger = |batch: &PlannedCaptureBatch| {
            batch
                .pomodoro_blocks
                .iter()
                .flat_map(|b| &b.lines)
                .filter(|r| !r.marks.is_empty() && r.link_range.is_some())
                .count()
        };
        assert!(count_marked_ledger(&small) >= 3, "{draft}");
        assert!(count_marked_ledger(&large) >= 12, "{draft}");

        assert_eq!(
            small.mark_stats.disk_note_reads.len(),
            1,
            "{draft}: small disk note reads {:?}",
            small.mark_stats.disk_note_reads
        );
        assert_eq!(
            large.mark_stats.disk_note_reads.len(),
            1,
            "{draft}: large disk note reads {:?}",
            large.mark_stats.disk_note_reads
        );
        assert_eq!(
            small.mark_stats.agent_reads.len(),
            1,
            "{draft}: small agent reads {:?}",
            small.mark_stats.agent_reads
        );
        assert_eq!(
            large.mark_stats.agent_reads.len(),
            1,
            "{draft}: large agent reads {:?}",
            large.mark_stats.agent_reads
        );
        assert_eq!(
            small.mark_stats.clock_reads.len(),
            1,
            "{draft}: small clock reads {:?}",
            small.mark_stats.clock_reads
        );
        assert_eq!(
            large.mark_stats.clock_reads.len(),
            1,
            "{draft}: large clock reads {:?}",
            large.mark_stats.clock_reads
        );
        assert_eq!(
            small.mark_stats.note_scans, large.mark_stats.note_scans,
            "{draft}: mark scans must stay flat from N to 4N"
        );
        assert_eq!(
            small_passes, large_passes,
            "{draft}: whole-preview structural scans must stay flat from N={small_passes} to 4N={large_passes}"
        );
    }
}
