//! Record-note agent signing on capture surfaces.
//!
//! The signer resolves lazily: drafts without record items never load the
//! agent config, and one request (including every record item in the
//! batch and every replan) loads it exactly once, so a batch touching two
//! records signs both with one name. Tests list the test-only
//! `BOB_TEST_AGENT_NAME` and set or remove it explicitly, so ambient
//! `SASE_AGENT_NAME` in the runner never leaks in. `HOSTNAME` pins the host
//! label that qualifies the signer.
use super::*;

use std::ffi::OsStr;

use crate::native::agent_signature::test_agent_config_load_count;

const ALBUM: &str = concat!(
    "---\n",
    "type: [[album]]\n",
    "parent: \"[[body]]\"\n",
    "summary: Places to eat.\n",
    "record:\n",
    "  noun: restaurant\n",
    "  label: Restaurant\n",
    "  dated_notes: true\n",
    "  fields:\n",
    "    category: {}\n",
    "---\n\n",
    "# Restaurants\n",
);

const NINJA: &str = concat!(
    "---\n",
    "parent: \"[[eat]]\"\n",
    "type: \"[[restaurant]]\"\n",
    "title: \"Ninja Sushi\"\n",
    "category: Sushi\n",
    "created: 2026-10-06\n",
    "---\n\n",
    "## Notes\n",
    "- *2026-10-06 09:00* — First visit.\n",
);

struct Fixture {
    _temp: tempfile::TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(vault.join("eat")).expect("eat folder");
    std::fs::write(
        vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    )
    .expect("area");
    std::fs::write(vault.join("eat.md"), ALBUM).expect("album");
    std::fs::write(vault.join("eat/ninja_sushi.md"), NINJA)
        .expect("existing record");
    let config = temp.path().join("config.yml");
    std::fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .expect("config");
    Fixture {
        _temp: temp,
        vault,
        config,
    }
}

fn request(vault: &Path, raw_text: &str) -> CaptureRequest {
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

fn env_guard(
    fixture: &Fixture,
    agent: Option<&str>,
) -> crate::native::env::TestEnvGuard {
    crate::native::env::TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(fixture.config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-07 13:40:00"))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("BOB_TEST_AGENT_NAME", agent.map(OsStr::new)),
        ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
    ])
}

/// Plan one request the way `bob capture` does: one request scope around
/// every plan, so repeated plans share the request's facts.
fn plan_in_scope(
    vault: &Path,
    raw_text: &str,
    plans: usize,
) -> PlannedCaptureBatch {
    let _scope = super::super::request_context::RequestScope::enter();
    let request = request(vault, raw_text);
    let mut last = None;
    for _ in 0..plans {
        last = Some(plan_capture_batch(&request, None).expect("plan capture"));
    }
    last.expect("at least one plan")
}

fn staged(batch: &PlannedCaptureBatch, path: &Path) -> String {
    batch
        .text_files
        .iter()
        .find(|file| file.target == path)
        .map(|file| file.updated_target.clone())
        .unwrap_or_else(|| panic!("{} is staged", path.display()))
}

#[test]
fn non_record_draft_never_loads_the_agent_config() {
    let fixture = fixture();
    let _env = env_guard(&fixture, Some("research.91.grk"));
    let before = test_agent_config_load_count(&fixture.config);
    let batch = plan_in_scope(&fixture.vault, "Buy milk", 1);
    assert_eq!(
        test_agent_config_load_count(&fixture.config),
        before,
        "a task draft must not read the agent config"
    );
    assert!(batch.agent.is_none());

    let parsed =
        crate::native::capture_record::resolve_record_intents(&[], None);
    assert!(parsed.is_empty());
    assert_eq!(
        test_agent_config_load_count(&fixture.config),
        before,
        "parse without record intents must not read the agent config"
    );
}

#[test]
fn task_note_capture_resolves_and_reports_the_signer_lazily() {
    let fixture = fixture();
    std::fs::write(
        fixture.vault.join("work.md"),
        "- [ ] #task Parent ^parent\n",
    )
    .expect("task note");
    let _env = env_guard(&fixture, Some("research.91.grk"));
    let before = test_agent_config_load_count(&fixture.config);

    let batch = plan_in_scope(&fixture.vault, "Call Alice @work+parent", 1);

    assert_eq!(test_agent_config_load_count(&fixture.config) - before, 1);
    let agent = batch
        .agent
        .as_ref()
        .expect("signed task note reports agent");
    assert_eq!(agent.name, "apollo-test.research.91.grk");
    assert_eq!(agent.source, "BOB_TEST_AGENT_NAME");
    let updated = staged(&batch, &fixture.vault.join("work.md"));
    assert!(
        updated.contains(
            "- *2026-10-07 13:40 · 🤖 apollo-test.research.91.grk* — Call Alice\n"
        ),
        "{updated}"
    );
}

#[test]
fn already_stamped_task_note_does_not_load_agent_config() {
    let fixture = fixture();
    std::fs::write(
        fixture.vault.join("work.md"),
        concat!(
            "- [ ] #task Parent ^parent\n",
            "  - *2026-10-07 13:40* — Already stamped\n",
        ),
    )
    .expect("task note");
    let _env = env_guard(&fixture, Some("research.91.grk"));
    let before = test_agent_config_load_count(&fixture.config);

    let batch = plan_in_scope(
        &fixture.vault,
        "@work+parent\n- *2026-10-07 13:40* — Already stamped",
        1,
    );

    assert_eq!(test_agent_config_load_count(&fixture.config), before);
    assert!(batch.agent.is_none());
}

#[test]
fn two_record_batch_and_replans_load_the_agent_config_once() {
    let fixture = fixture();
    let _env = env_guard(&fixture, Some("research.91.grk"));
    let before = test_agent_config_load_count(&fixture.config);
    let batch = plan_in_scope(
        &fixture.vault,
        concat!(
            "Ramen Nagi @eat/\n- First bowl",
            "\n\n",
            "@eat/ninja_sushi\n- Went back",
        ),
        2,
    );
    assert_eq!(
        test_agent_config_load_count(&fixture.config) - before,
        1,
        "one request reads the agent config once, across items and replans"
    );
    let agent = batch.agent.as_ref().expect("batch reports its signer");
    assert_eq!(agent.name, "apollo-test.research.91.grk");
    assert_eq!(agent.source, "BOB_TEST_AGENT_NAME");
    let created = staged(&batch, &fixture.vault.join("eat/ramen_nagi.md"));
    assert!(
        created.contains(
            "- *2026-10-07 13:40 · 🤖 apollo-test.research.91.grk* — First bowl\n"
        ),
        "{created}"
    );
    let updated = staged(&batch, &fixture.vault.join("eat/ninja_sushi.md"));
    assert!(
        updated.contains(
            "- *2026-10-07 13:40 · 🤖 apollo-test.research.91.grk* — Went back\n"
        ),
        "{updated}"
    );
    assert!(
        updated.contains("- *2026-10-06 09:00* — First visit.\n"),
        "existing notes are never backfilled:\n{updated}"
    );
}

#[test]
fn record_draft_without_signer_reports_no_agent_and_keeps_bytes() {
    let fixture = fixture();
    let _env = env_guard(&fixture, None);
    let batch =
        plan_in_scope(&fixture.vault, "@eat/ninja_sushi\n- Went back", 1);
    assert!(batch.agent.is_none());
    assert!(batch.warnings.is_empty(), "{:?}", batch.warnings);
    let updated = staged(&batch, &fixture.vault.join("eat/ninja_sushi.md"));
    assert!(
        updated.contains("- *2026-10-07 13:40* — Went back\n"),
        "{updated}"
    );
    assert!(!updated.contains('🤖'), "{updated}");
}

#[test]
fn parse_preview_resolves_the_signer_once_per_request() {
    let fixture = fixture();
    let _env = env_guard(&fixture, Some("research.91.grk"));
    let _scope = super::super::request_context::RequestScope::enter();
    let before = test_agent_config_load_count(&fixture.config);
    let first = crate::native::agent_signature::resolve_agent_for_request();
    let second = crate::native::agent_signature::resolve_agent_for_request();
    assert_eq!(first, second);
    assert_eq!(
        first.0.as_ref().map(|agent| agent.name.as_str()),
        Some("apollo-test.research.91.grk")
    );
    assert_eq!(test_agent_config_load_count(&fixture.config) - before, 1);
}
