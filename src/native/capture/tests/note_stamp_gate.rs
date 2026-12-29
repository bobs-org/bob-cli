//! The note-stamp birth-minute gate on capture
//! (`docs/capture.md#task-note-stamps`): a plain human note filed on an
//! existing task in the minute its `created_at` records keeps no lead;
//! every other minute, a legacy task, a backdate, and an agent run keep
//! today's stamp. `BOB_NOW` pins the draft's one clock at 2026-12-14
//! 19:15 UTC.
use super::*;

use std::ffi::OsStr;

const BORN: &str = "[created_at:: 2026-12-14T19:15] [created::2026-12-14]";

pub(super) struct Fixture {
    _temp: tempfile::TempDir,
    pub(super) vault: PathBuf,
    config: PathBuf,
}

pub(super) fn fixture(work: &str) -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(&vault).expect("vault");
    std::fs::write(vault.join("work.md"), work).expect("work note");
    let config = temp.path().join("config.yml");
    std::fs::write(&config, "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n")
        .expect("config");
    Fixture {
        _temp: temp,
        vault,
        config,
    }
}

pub(super) fn env_guard(
    fixture: &Fixture,
    now: &str,
    agent: Option<&str>,
) -> crate::native::env::TestEnvGuard {
    crate::native::env::TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(fixture.config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(now))),
        ("TZ", Some(OsStr::new("UTC0"))),
        ("BOB_TEST_AGENT_NAME", agent.map(OsStr::new)),
        ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
    ])
}

pub(super) fn request(vault: &Path, raw_text: &str) -> CaptureRequest {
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

/// The staged `work.md` after planning `raw_text` at `now`.
fn staged_work(
    work: &str,
    raw_text: &str,
    now: &str,
    agent: Option<&str>,
) -> String {
    let fixture = fixture(work);
    let _env = env_guard(&fixture, now, agent);
    let _scope = super::super::request_context::RequestScope::enter();
    let batch = plan_capture_batch(&request(&fixture.vault, raw_text), None)
        .expect("plan capture");
    let path = fixture.vault.join("work.md");
    batch
        .text_files
        .iter()
        .find(|file| file.target == path)
        .map(|file| file.updated_target.clone())
        .expect("work.md is staged")
}

fn dentist() -> String {
    format!("- [ ] #task Call the dentist {BORN} ^dentist\n")
}

#[test]
fn a_note_in_the_birth_minute_stays_plain() {
    let updated = staged_work(
        &dentist(),
        "Ping Alice @work+dentist",
        "2026-12-14 19:15:42",
        None,
    );
    assert_eq!(
        updated,
        format!("{}\t- Ping Alice\n", dentist()),
        "{updated}"
    );
}

#[test]
fn the_next_minute_and_a_legacy_task_are_stamped() {
    let next = staged_work(
        &dentist(),
        "Ping Alice @work+dentist",
        "2026-12-14 19:16:00",
        None,
    );
    assert!(
        next.ends_with("\t- *2026-12-14 19:16* — Ping Alice\n"),
        "{next}"
    );

    let legacy = staged_work(
        "- [ ] #task Call the dentist [created::2026-12-14] ^dentist\n",
        "Ping Alice @work+dentist",
        "2026-12-14 19:15:00",
        None,
    );
    assert!(
        legacy.ends_with("\t- *2026-12-14 19:15* — Ping Alice\n"),
        "{legacy}"
    );
}

#[test]
fn the_same_clock_time_on_another_day_is_stamped() {
    let updated = staged_work(
        "- [ ] #task Call the dentist [created_at:: 2026-12-13T19:15] [created::2026-12-13] ^dentist\n",
        "Ping Alice @work+dentist",
        "2026-12-14 19:15:00",
        None,
    );
    assert!(
        updated.ends_with("\t- *2026-12-14 19:15* — Ping Alice\n"),
        "{updated}"
    );
}

#[test]
fn backdates_and_agent_signers_keep_their_leads_in_the_birth_minute() {
    let backdated = staged_work(
        &dentist(),
        "@work+dentist\n- 2026-12-01: Talked to Bob\n- Ping Alice",
        "2026-12-14 19:15:00",
        None,
    );
    assert!(
        backdated.contains("\t- *2026-12-01 00:00* — Talked to Bob\n"),
        "{backdated}"
    );
    assert!(backdated.contains("\t- Ping Alice\n"), "{backdated}");

    let signed = staged_work(
        &dentist(),
        "Ping Alice @work+dentist",
        "2026-12-14 19:15:00",
        Some("research.91.grk"),
    );
    assert!(
        signed.ends_with(
            "\t- *2026-12-14 19:15 · 🤖 apollo-test.research.91.grk* — Ping Alice\n"
        ),
        "{signed}"
    );
}

#[test]
fn a_prj_notes_section_reads_the_prj_line_birth() {
    let project = format!(
        concat!(
            "---\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "---\n\n",
            "- [ ] #task #prj Project {} ^prj\n\n",
            "## Notes\n\n",
            "## Tasks\n\n",
            "- [ ] #task Existing task [created::2026-12-10] ^child\n",
        ),
        BORN
    );
    let quiet = staged_work(
        &project,
        "@work+prj#notes\n- Ping Alice",
        "2026-12-14 19:15:00",
        None,
    );
    assert!(quiet.contains("## Notes\n\n- Ping Alice\n"), "{quiet}");

    let later = staged_work(
        &project,
        "@work+prj#notes\n- Ping Alice",
        "2026-12-14 19:16:00",
        None,
    );
    assert!(
        later.contains("## Notes\n\n- *2026-12-14 19:16* — Ping Alice\n"),
        "{later}"
    );
}
