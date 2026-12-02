//! Preview request-context guards: one `capture --dry-run` shares a
//! single Tasks settings read, a single theme Catalog, a single note
//! catalog walk, and a single link-resolver index across the planner and
//! the budget's before/after close vaults.

use super::*;
use crate::native::env::TestEnvGuard;

fn preview_request(vault: &Path, raw_text: &str) -> CaptureRequest {
    CaptureRequest {
        bob_dir: vault.to_path_buf(),
        dry_run: true,
        forced_clip: None,
        forced_destination_flags: Vec::new(),
        forced_route: None,
        forced_section: None,
        forced_sub_bullet_target: None,
        forced_drawer: None,
        inbox_routes: Vec::new(),
        move_in: None,
        mail_close: None,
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
