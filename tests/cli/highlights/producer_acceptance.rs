//! Integrated acceptance tests for producer attribution across hook replay,
//! capture, intake queuing, scan/sync idempotence, rename, reparent,
//! Highlights annotation preservation, recatalog, overwrite/reread, and
//! prospective historical compatibility.
//!
//! Normal CI runs these tests without sibling checkouts or network access.
//! Tests that execute Pandoc/XeLaTeX skip when either tool is unavailable;
//! the recorded hook-input and lifecycle matrix always runs.

use super::fake_clip::FakeClip;
use super::ingest::{create_command, create_fixture, seed_synced_vault};
use crate::support::*;
use fs2::FileExt;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FINAL_AGENT: &str = "research.9n.final";
const FINAL_URL: &str =
    "https://github.com/bobs-org/bob-cli--agents/blob/main/agents/bbugyi200.apollo.research.9n.final/README.md";
const LINKER_AGENT: &str = "research.9n.linker";
const LINKER_URL: &str =
    "https://github.com/bobs-org/bob-cli--agents/blob/main/agents/bbugyi200.apollo.research.9n.linker/README.md";
const SOLO_AGENT: &str = "solo.1";
const SOLO_URL: &str =
    "https://github.com/bobs-org/bob-cli--agents/blob/main/sessions/bbugyi200.apollo.solo.1.md";
const FIXED_NOW: &str = "2026-12-17 15:30:00";

struct AcceptanceHarness {
    temp: TempDir,
    vault: PathBuf,
    pandoc: PathBuf,
    pandoc_fixture: PathBuf,
    sase_stub: PathBuf,
    old_bob_stub: PathBuf,
    adapter_script: PathBuf,
}

impl AcceptanceHarness {
    fn new(prefix: &str) -> Self {
        let temp = TempDir::new(prefix);
        let (vault, _peer) = seed_synced_vault(&temp);
        write_area_note(&vault.join("research_area.md"), "Research");
        write_area_note(&vault.join("mac_inbox.md"), "Mac Inbox");
        git_in(&vault, ["add", "research_area.md", "mac_inbox.md"]);
        git_in(&vault, ["commit", "-q", "-m", "seed second parent area"]);
        git_in(&vault, ["push", "-q", "origin", "master"]);

        let (pandoc_fixture, pandoc) = create_fixture(&temp);
        let sase_stub = write_sase_stub(&temp);
        let old_bob_stub = write_old_bob_stub(&temp);
        let adapter_script = write_adapter_script(&temp);

        Self {
            temp,
            vault,
            pandoc,
            pandoc_fixture,
            sase_stub,
            old_bob_stub,
            adapter_script,
        }
    }

    fn bob(&self) -> Command {
        let mut command = bob_command();
        command
            .env("BOB_DIR", &self.vault)
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                self.temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("BOB_NOW", FIXED_NOW)
            .env("NO_COLOR", "1");
        command
    }

    fn run_recorded_batch(
        &self,
        batch_json: &Value,
        bob_bin: &Path,
        pandoc_cmd: &Path,
    ) -> std::process::Output {
        let run = &batch_json["runs"][0];
        let target = run["file_path"].as_str().expect("recorded file_path");
        let project = run["project"].as_str().expect("recorded project");
        let agent_name = run
            .get("agent_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let agent_url = run
            .get("agent_url")
            .and_then(Value::as_str)
            .filter(|value| value.starts_with("https://"));

        // Mirror `sase.file_hooks.runner`: strip inherited hook env before
        // exporting only the persisted batch fields.
        let mut command = Command::new("sh");
        command.arg(&self.adapter_script).arg(target);
        command.env_remove("SASE_FILE_HOOK_AGENT");
        command.env_remove("SASE_FILE_HOOK_AGENT_URL");
        command.env_remove("SASE_FILE_HOOK_PROJECT");
        command.env("SASE_FILE_HOOK_PROJECT", project);
        if let Some(name) = agent_name {
            command.env("SASE_FILE_HOOK_AGENT", name);
            if let Some(url) = agent_url {
                command.env("SASE_FILE_HOOK_AGENT_URL", url);
            }
        }
        command
            .env("ACCEPTANCE_BOB_BIN", bob_bin)
            .env("ACCEPTANCE_SASE_BIN", &self.sase_stub)
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", TEST_MISSING_CONFIG_FILE)
            .env("BOB_MAX_THREADS", TEST_MAX_THREADS)
            .env("BOB_REF_JOBS_KICK", "off")
            .env("BOB_GMAIL_KICK", "off")
            .env("BOB_WEB_CLIP_ADAPTER", TEST_MISSING_WEB_CLIP_ADAPTER)
            .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.temp.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                self.temp.path().join("vault-sync.json"),
            )
            .env("XDG_STATE_HOME", self.temp.path().join("state"))
            .env("BOB_PANDOC_COMMAND", pandoc_cmd)
            .env("BOB_TEST_RENDERED_PDF", &self.pandoc_fixture)
            .env("BOB_NOW", FIXED_NOW)
            .env("NO_COLOR", "1");
        command.output().expect("execute recorded hook adapter")
    }
}

fn write_sase_stub(temp: &TempDir) -> PathBuf {
    let stub = temp.path().join("sase-stub");
    write_executable(
        &stub,
        &format!(
            r#"#!/bin/sh
if [ "$1" = "agent" ] && [ "$2" = "url" ]; then
  name="$3"
  cwd=""
  shift 3
  while [ $# -gt 0 ]; do
    if [ "$1" = "--cwd" ] || [ "$1" = "-C" ]; then
      cwd="$2"
      shift 2
    else
      shift
    fi
  done
  case "$cwd" in
    *unhosted*) exit 1 ;;
  esac
  if [ "$name" = "{FINAL_AGENT}" ]; then
    printf '%s\n' "{FINAL_URL}"
    exit 0
  fi
  exit 1
fi
exit 2
"#
        ),
    );
    stub
}

fn write_old_bob_stub(temp: &TempDir) -> PathBuf {
    let log = temp.path().join("old-bob-calls.log");
    let stub = temp.path().join("old-bob-stub");
    write_executable(
        &stub,
        &format!(
            r#"#!/bin/sh
LOG={log}
if [ "$1" = "ref" ] && [ "$2" = "show" ]; then
  printf '{{"ok":false,"schema_version":1,"command":"ref show","error":{{"code":"unknown_reference","message":"none"}}}}\n'
  exit 1
fi
if [ "$1" = "ref" ] && [ "$2" = "create" ] && [ "$3" = "--help" ]; then
  printf 'Create a Highlights-ready PDF\n  -i, --include-id\n  -N, --name <NAME>\n  -P, --parent <PARENT>\n'
  exit 0
fi
if [ "$1" = "ref" ] && [ "$2" = "create" ]; then
  printf '%s\n' "$*" >> "$LOG"
  exit 0
fi
exit 2
"#,
            log = shell_single_quote(path_str(&log)),
        ),
    );
    stub
}

/// Local fixture capture adapter implementing the `bob_research_capture`
/// contract without reading sibling checkouts.
fn write_adapter_script(temp: &TempDir) -> PathBuf {
    let script = temp.path().join("fixture-research-capture.sh");
    write_executable(
        &script,
        r#"#!/bin/sh
set -eu
target="$1"
stem="$(basename "$target" .md)"
dir="$(dirname "$target")"
agent="${SASE_FILE_HOOK_AGENT:-}"
agent_url="${SASE_FILE_HOOK_AGENT_URL:-}"
case "$agent" in
  research.*.linker)
    prefix="${agent%.linker}"
    if [ -f "$dir/${stem}__final.md" ]; then
      lead="${prefix}.final"
      if resolved="$("$ACCEPTANCE_SASE_BIN" agent url "$lead" --cwd "$dir" 2>/dev/null)" && [ -n "$resolved" ]; then
        agent="$lead"
        agent_url="$resolved"
      fi
    fi
    ;;
esac

help_out="$("$ACCEPTANCE_BOB_BIN" ref create --help 2>&1 || true)"
set -- "$ACCEPTANCE_BOB_BIN" ref create "$target" --include-id -N "$stem" -P "$SASE_FILE_HOOK_PROJECT" -f
if [ -n "$agent" ] && printf '%s' "$help_out" | grep -q -- '-g' && printf '%s' "$help_out" | grep -q -- '-u'; then
  set -- "$@" -g "$agent"
  if [ -n "$agent_url" ]; then
    set -- "$@" -u "$agent_url"
  fi
fi
exec "$@"
"#,
    );
    script
}

fn ref_list_row(vault: &Path, stem: &str, temp: &TempDir) -> Value {
    let output = bob_command()
        .args(["ref", "list", "-f", "json"])
        .env("BOB_DIR", vault)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("run bob ref list");
    assert_success(&output);
    let doc: Value = serde_json::from_str(&stdout(&output)).expect("list json");
    doc["refs"]
        .as_array()
        .expect("refs array")
        .iter()
        .find(|row| row["path"] == format!("ref/chat/{stem}.md"))
        .cloned()
        .unwrap_or_else(|| panic!("missing ref/chat/{stem}.md in list:\n{doc}"))
}

fn ref_show_row(vault: &Path, query: &str, temp: &TempDir) -> Value {
    let output = bob_command()
        .args(["ref", "show", query, "-f", "json"])
        .env("BOB_DIR", vault)
        .env("XDG_STATE_HOME", temp.path().join("state"))
        .output()
        .expect("run bob ref show");
    assert_success(&output);
    let doc: Value = serde_json::from_str(&stdout(&output)).expect("show json");
    doc["refs"][0].clone()
}

const VALID_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
    0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00,
    0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xff, 0xff, 0x3f,
    0x00, 0x05, 0xfe, 0x02, 0xfe, 0x0d, 0xef, 0x46, 0xb8, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn yaml_scalar<'a>(note_text: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}: ");
    note_text.lines().find_map(|line| {
        line.strip_prefix(&prefix)
            .map(|value| value.trim().trim_matches('"'))
    })
}

fn read_pdf_marker(pdf_path: &Path) -> String {
    let doc = lopdf::Document::load(pdf_path).unwrap_or_else(|error| {
        panic!("load PDF {}: {error}", pdf_path.display())
    });
    for (_, page_id) in doc.get_pages() {
        let page = doc.get_dictionary(page_id).expect("page dict");
        let Ok(annots_obj) = page.get(b"Annots") else {
            continue;
        };
        let items = match annots_obj {
            lopdf::Object::Array(items) => items.clone(),
            lopdf::Object::Reference(id) => doc
                .get_object(*id)
                .and_then(lopdf::Object::as_array)
                .expect("annots array")
                .clone(),
            _ => continue,
        };
        for annot in items {
            let Ok(annot_id) = annot.as_reference() else {
                continue;
            };
            let Ok(dict) = doc.get_dictionary(annot_id) else {
                continue;
            };
            if dict
                .get(b"Subtype")
                .and_then(lopdf::Object::as_name)
                .is_ok_and(|name| name == b"Text")
            {
                return lopdf::decode_text_string(
                    dict.get(b"Contents").expect("marker contents"),
                )
                .expect("decode marker contents");
            }
        }
    }
    panic!("missing /Text marker annotation in {}", pdf_path.display());
}

fn assert_producer_everywhere(
    vault: &Path,
    temp: &TempDir,
    stem: &str,
    expected_agent: Option<&str>,
    expected_url: Option<&str>,
) {
    let pdf = vault.join(format!("lib/chat/{stem}.pdf"));
    let note = vault.join(format!("ref/chat/{stem}.md"));
    let marker = read_pdf_marker(&pdf);
    let note_text = fs::read_to_string(&note).expect("read note");
    let list_row = ref_list_row(vault, stem, temp);
    let show_row = ref_show_row(vault, &format!("ref/chat/{stem}.md"), temp);

    match expected_agent {
        Some(agent) => {
            assert!(
                marker.contains(&format!("- agent: {agent}")),
                "marker missing agent {agent}:\n{marker}"
            );
            assert_eq!(
                yaml_scalar(&note_text, "agent"),
                Some(agent),
                "frontmatter missing agent {agent}:\n{note_text}"
            );
            assert_eq!(list_row["agent"], agent);
            assert_eq!(show_row["agent"], agent);
        }
        None => {
            assert!(!marker.contains("- agent:"), "{marker}");
            assert!(yaml_scalar(&note_text, "agent").is_none(), "{note_text}");
            assert!(list_row["agent"].is_null(), "{list_row}");
            assert!(show_row["agent"].is_null(), "{show_row}");
        }
    }

    match expected_url {
        Some(url) => {
            assert!(
                marker.contains(&format!("- agent_url: {url}")),
                "marker missing agent_url:\n{marker}"
            );
            assert_eq!(
                yaml_scalar(&note_text, "agent_url"),
                Some(url),
                "frontmatter missing agent_url:\n{note_text}"
            );
            assert_eq!(list_row["agent_url"], url);
            assert_eq!(show_row["agent_url"], url);
        }
        None => {
            assert!(!marker.contains("agent_url:"), "{marker}");
            assert!(
                yaml_scalar(&note_text, "agent_url").is_none(),
                "{note_text}"
            );
            assert!(list_row["agent_url"].is_null(), "{list_row}");
            assert!(show_row["agent_url"].is_null(), "{show_row}");
        }
    }

    // `agent_url` must never leak into `source_url` or `RefRow.urls`.
    assert!(
        yaml_scalar(&note_text, "source_url").is_none(),
        "agent_url must stay separate from source_url:\n{note_text}"
    );
    assert_eq!(list_row["urls"], json!([]), "{list_row}");
    assert_eq!(show_row["urls"], json!([]), "{show_row}");
}

#[test]
fn recorded_hook_chain_covers_linked_direct_solo_unhosted_absent_and_older_bob()
{
    let harness = AcceptanceHarness::new("bob-cli-accept-hook-chain");
    let reports = harness.temp.path().join("research/202612");

    // 1. Linked media publication (.linker commits <stem>.md beside <stem>__final.md).
    let linked_dir = reports.join("linked_media");
    fs::create_dir_all(linked_dir.join("linked_media_assets"))
        .expect("assets dir");
    fs::write(
        linked_dir.join("linked_media_assets/diagram.png"),
        VALID_PNG,
    )
    .expect("write png");
    let linked_md = linked_dir.join("linked_media.md");
    write_file(
        &linked_md,
        "# Linked Media Report\n\n![Diagram](linked_media_assets/diagram.png)\n\nSynthesis summary.\n",
    );
    write_file(
        &linked_dir.join("linked_media__final.md"),
        "# Final Synthesis Draft\n\nLead draft.\n",
    );
    let linked_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": linked_md,
            "agent_name": LINKER_AGENT,
            "agent_url": LINKER_URL,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &linked_batch,
        Path::new(BOB_BIN),
        &harness.pandoc,
    ));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "linked_media",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );

    // 2. Direct final commit (no .linker substitution needed).
    let direct_md = reports.join("direct_final.md");
    write_file(&direct_md, "# Direct Final\n\nBody.\n");
    let direct_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": direct_md,
            "agent_name": FINAL_AGENT,
            "agent_url": FINAL_URL,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &direct_batch,
        Path::new(BOB_BIN),
        &harness.pandoc,
    ));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "direct_final",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );

    // 3. Solo session agent.
    let solo_md = reports.join("solo_report.md");
    write_file(&solo_md, "# Solo Report\n\nBody.\n");
    let solo_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": solo_md,
            "agent_name": SOLO_AGENT,
            "agent_url": SOLO_URL,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &solo_batch,
        Path::new(BOB_BIN),
        &harness.pandoc,
    ));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "solo_report",
        Some(SOLO_AGENT),
        Some(SOLO_URL),
    );

    // 4. Unhosted repository (name-only attribution, null agent_url).
    let unhosted_md = reports.join("unhosted/unhosted_report.md");
    write_file(&unhosted_md, "# Unhosted Report\n\nBody.\n");
    let unhosted_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": unhosted_md,
            "agent_name": "unhosted.1.final",
            "agent_url": Value::Null,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &unhosted_batch,
        Path::new(BOB_BIN),
        &harness.pandoc,
    ));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "unhosted_report",
        Some("unhosted.1.final"),
        None,
    );

    // 5. Absent agent (manual/user commit without agent metadata).
    let absent_md = reports.join("absent_report.md");
    write_file(&absent_md, "# Manual Report\n\nBody.\n");
    let absent_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": absent_md,
            "agent_name": Value::Null,
            "agent_url": Value::Null,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &absent_batch,
        Path::new(BOB_BIN),
        &harness.pandoc,
    ));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "absent_report",
        None,
        None,
    );

    // 6. Older bob binary without -g/-u flags: probe omits attribution cleanly.
    let older_md = reports.join("older_bin.md");
    write_file(&older_md, "# Older Binary Report\n\nBody.\n");
    let older_batch = json!({
        "runs": [{
            "hook_name": "research-highlights",
            "project": "sase",
            "file_path": older_md,
            "agent_name": FINAL_AGENT,
            "agent_url": FINAL_URL,
        }]
    });
    assert_success(&harness.run_recorded_batch(
        &older_batch,
        &harness.old_bob_stub,
        &harness.pandoc,
    ));
    let old_calls =
        fs::read_to_string(harness.temp.path().join("old-bob-calls.log"))
            .expect("read old bob calls");
    assert!(
        !old_calls.contains("-g") && !old_calls.contains("-u"),
        "older binary probe must omit -g/-u:\n{old_calls}"
    );

    // 7. Prospective history decision: pre-existing name-only note and unattributed
    //    PDF (filed before `agent_url` / PDF pills existed) stay untouched across
    //    scans while readers expose the safe name.
    let historical_note =
        harness.vault.join("ref/chat/historical_name_only.md");
    let historical_pdf =
        harness.vault.join("lib/chat/historical_name_only.pdf");
    write_highlights_pdf(
        &historical_pdf,
        "- status: ready\n- parent: sase\n- title: Historical Report\n- id: historical_name_only\n- agent: research.5.final\n- captured: 2026-01-01\n",
    );
    assert_success(
        &harness
            .bob()
            .args(["ref", "sync"])
            .arg(&historical_pdf)
            .output()
            .expect("sync historical name-only note"),
    );
    git_in(&harness.vault, ["add", "-A"]);
    git_in(
        &harness.vault,
        ["commit", "-q", "-m", "seed historical note"],
    );
    git_in(&harness.vault, ["push", "-q", "origin", "master"]);
    let hist_note_before = sha256_file(&historical_note);
    let hist_pdf_before = sha256_file(&historical_pdf);
    assert_success(
        &harness
            .bob()
            .args(["ref", "scan", "--no-hooks"])
            .output()
            .expect("scan with historical note"),
    );
    assert_eq!(sha256_file(&historical_note), hist_note_before);
    assert_eq!(sha256_file(&historical_pdf), hist_pdf_before);
    let hist_row = ref_show_row(
        &harness.vault,
        "ref/chat/historical_name_only.md",
        &harness.temp,
    );
    assert_eq!(hist_row["agent"], "research.5.final");
    assert!(hist_row["agent_url"].is_null(), "{hist_row}");
}

#[test]
fn intake_queue_busy_lock_scan_sync_idempotence_and_overwrite_reread_matrix() {
    let harness = AcceptanceHarness::new("bob-cli-accept-lifecycle");

    // Queue with -k first (keeps PDF in xlib/, writes write-once source store).
    let kept_source = harness.temp.path().join("kept_report.md");
    write_file(&kept_source, "# Kept Report\n\nBody.\n");
    let kept_out = create_command(
        &harness.temp,
        &harness.vault,
        &kept_source,
        &harness.pandoc_fixture,
        &harness.pandoc,
    )
    .args(["-k", "-g", FINAL_AGENT, "-u", FINAL_URL])
    .env("BOB_NOW", FIXED_NOW)
    .output()
    .expect("create with -k");
    assert_success(&kept_out);
    assert!(harness.vault.join("xlib/chat/kept_report.pdf").is_file());
    assert!(!harness.vault.join("lib/chat/kept_report.pdf").exists());

    // Queue a second capture while `scan.lock` is held exclusively (busy-lock retry).
    let scan_lock_path =
        harness.temp.path().join("state/bob-cli/ref/scan.lock");
    fs::create_dir_all(scan_lock_path.parent().expect("scan lock parent"))
        .expect("create scan lock dir");
    let held_scan = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&scan_lock_path)
        .expect("open scan lock");
    held_scan.lock_exclusive().expect("hold scan lock");
    let busy_source = harness.temp.path().join("busy_report.md");
    write_file(&busy_source, "# Busy Report\n\nBody.\n");
    let busy_out = create_command(
        &harness.temp,
        &harness.vault,
        &busy_source,
        &harness.pandoc_fixture,
        &harness.pandoc,
    )
    .args(["-g", FINAL_AGENT, "-u", FINAL_URL])
    .env("BOB_NOW", FIXED_NOW)
    .output()
    .expect("create while scan.lock is held");
    assert_success(&busy_out);
    assert!(
        stdout(&busy_out)
            .contains("queued: xlib/chat/busy_report.pdf (scan busy:"),
        "{}",
        stdout(&busy_out)
    );
    drop(held_scan);

    // Remove hook context and drain both queued items with `bob ref scan`.
    let mut scan_cmd = harness.bob();
    scan_cmd
        .args(["ref", "scan", "--no-hooks"])
        .env_remove("SASE_FILE_HOOK_AGENT")
        .env_remove("SASE_FILE_HOOK_AGENT_URL")
        .env_remove("SASE_FILE_HOOK_PROJECT");
    assert_success(&scan_cmd.output().expect("drain queued items"));
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "kept_report",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );

    // Run `bob ref sync` then repeat both scan and sync to prove idempotence.
    let busy_pdf = harness.vault.join("lib/chat/busy_report.pdf");
    let busy_note = harness.vault.join("ref/chat/busy_report.md");
    assert_success(
        &harness
            .bob()
            .args(["ref", "sync"])
            .arg(&busy_pdf)
            .output()
            .expect("sync busy_report"),
    );
    let note_hash = sha256_file(&busy_note);
    let pdf_hash = sha256_file(&busy_pdf);
    let head_before = stdout(&git_in(&harness.vault, ["rev-parse", "HEAD"]));
    let repeat_scan = harness
        .bob()
        .args(["ref", "scan", "--no-hooks"])
        .output()
        .expect("repeat scan");
    assert_success(&repeat_scan);
    let repeat_stdout = stdout(&repeat_scan);
    assert!(
        repeat_stdout.contains("0 created - 0 updated - 2 unchanged")
            && repeat_stdout.contains("writes: none"),
        "{repeat_stdout}"
    );
    assert_success(
        &harness
            .bob()
            .args(["ref", "sync"])
            .arg(&busy_pdf)
            .output()
            .expect("repeat sync"),
    );
    assert_eq!(sha256_file(&busy_note), note_hash);
    assert_eq!(sha256_file(&busy_pdf), pdf_hash);
    assert_eq!(
        stdout(&git_in(&harness.vault, ["rev-parse", "HEAD"])),
        head_before
    );
    git_in(&harness.vault, ["add", "-A"]);
    git_in(
        &harness.vault,
        ["commit", "-q", "-m", "commit drained refs"],
    );
    git_in(&harness.vault, ["push", "-q", "origin", "master"]);

    // Manual overwrite without flags inherits `(agent, agent_url)`.
    write_file(&busy_source, "# Busy Report\n\nManual layout update.\n");
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&busy_source)
            .args(["-P", "sase", "-N", "busy_report", "-f=overwrite"])
            .env("BOB_PANDOC_COMMAND", &harness.pandoc)
            .env("BOB_TEST_RENDERED_PDF", &harness.pandoc_fixture)
            .output()
            .expect("manual overwrite without flags"),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );

    // Add authored prose so name-only replacement freezes old provenance in `ref_history/`.
    let live_with_prose = format!(
        "{}\nAuthored summary paragraph.\n",
        fs::read_to_string(&busy_note).expect("read live note")
    );
    write_file(&busy_note, &live_with_prose);
    git_in(&harness.vault, ["add", "ref/chat/busy_report.md"]);
    git_in(&harness.vault, ["commit", "-q", "-m", "add authored prose"]);
    git_in(&harness.vault, ["push", "-q", "origin", "master"]);

    write_file(&busy_source, "# Busy Report\n\nName-only replacement.\n");
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&busy_source)
            .args([
                "-P",
                "sase",
                "-N",
                "busy_report",
                "-f=overwrite",
                "-g",
                "research.9n.repaired",
            ])
            .env("BOB_PANDOC_COMMAND", &harness.pandoc)
            .env("BOB_TEST_RENDERED_PDF", &harness.pandoc_fixture)
            .output()
            .expect("name-only replacement overwrite"),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report",
        Some("research.9n.repaired"),
        None,
    );
    let frozen_dir = harness.vault.join("ref_history/chat");
    let frozen_entry = fs::read_dir(&frozen_dir)
        .expect("ref_history dir")
        .map(|entry| entry.expect("history entry").path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("busy_report__"))
        })
        .expect("frozen history note");
    let frozen_text =
        fs::read_to_string(&frozen_entry).expect("read frozen note");
    assert!(
        frozen_text.contains(&format!("agent: {FINAL_AGENT}"))
            && frozen_text.contains(&format!("agent_url: {FINAL_URL}")),
        "frozen archive must keep previous producer pair:\n{frozen_text}"
    );

    // Reread matrix: manual `-f` inherits newest reading (`research.9n.repaired`, None),
    // then explicit `-f -g -u` assigns a new pair to `__v3` while `__v2` stays unchanged.
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&busy_source)
            .args(["-P", "sase", "-N", "busy_report", "-f"])
            .env("BOB_PANDOC_COMMAND", &harness.pandoc)
            .env("BOB_TEST_RENDERED_PDF", &harness.pandoc_fixture)
            .output()
            .expect("manual reread"),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report__v2",
        Some("research.9n.repaired"),
        None,
    );

    let v3_url = "https://github.com/bobs-org/bob-cli--agents/blob/main/agents/bbugyi200.apollo.research.10a.final/README.md";
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&busy_source)
            .args([
                "-P",
                "sase",
                "-N",
                "busy_report",
                "-f",
                "-g",
                "research.10a.final",
                "-u",
                v3_url,
            ])
            .env("BOB_PANDOC_COMMAND", &harness.pandoc)
            .env("BOB_TEST_RENDERED_PDF", &harness.pandoc_fixture)
            .output()
            .expect("explicit reread v3"),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report__v3",
        Some("research.10a.final"),
        Some(v3_url),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "busy_report__v2",
        Some("research.9n.repaired"),
        None,
    );

    // Web capture with an independent `source_url` preserves original `source_url`
    // across rename and reparent alongside independent `agent` and `agent_url`.
    let fake_clip = FakeClip::new(&harness.temp, "web-clip");
    let curl = harness.temp.path().join("curl.sh");
    write_executable(
        &curl,
        r#"#!/bin/sh
dest=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
done
printf '<html><head><title>Article</title></head><body><p>Hello</p></body></html>' > "$dest"
printf '200\ntext/html; charset=utf-8\n\n'
"#,
    );
    let article_url = "https://example.com/2026/12/origin-article";
    assert_success(
        &harness
            .bob()
            .args([
                "ref",
                "create",
                article_url,
                "-P",
                "sase",
                "-N",
                "origin_article",
                "-g",
                FINAL_AGENT,
                "-u",
                FINAL_URL,
            ])
            .env("BOB_WEB_CLIP_ADAPTER", &fake_clip.path)
            .env("BOB_HIGHLIGHTS_CURL", &curl)
            .output()
            .expect("capture web article with producer"),
    );
    assert_success(
        &harness
            .bob()
            .args([
                "ref",
                "rename",
                "origin_article",
                "renamed_article",
                "-f",
                "json",
            ])
            .output()
            .expect("rename web article"),
    );
    assert_success(
        &harness
            .bob()
            .args([
                "ref",
                "reparent",
                "renamed_article",
                "research_area",
                "-f",
                "json",
            ])
            .output()
            .expect("reparent web article"),
    );
    let web_row = ref_show_row(
        &harness.vault,
        "ref/blogs/renamed_article.md",
        &harness.temp,
    );
    assert_eq!(web_row["agent"], FINAL_AGENT);
    assert_eq!(web_row["agent_url"], FINAL_URL);
    assert_eq!(web_row["urls"], json!([article_url]));
    assert_eq!(web_row["parent"], "research_area");
}

fn skip_pandoc_xelatex(test_name: &str) -> bool {
    let pandoc_ok = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    let xelatex_ok = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !pandoc_ok || !xelatex_ok {
        eprintln!("skipping {test_name}: pandoc/xelatex are required");
        return true;
    }
    false
}

fn page_one_credit_uris(pdf_path: &Path) -> Vec<(String, Option<String>)> {
    let doc = lopdf::Document::load(pdf_path).expect("load rendered PDF");
    let Some((_, first_page_id)) = doc.get_pages().into_iter().next() else {
        return Vec::new();
    };
    let page = doc.get_dictionary(first_page_id).expect("first page dict");
    let Ok(annots) = page.get(b"Annots") else {
        return Vec::new();
    };
    let items = match annots {
        lopdf::Object::Array(items) => items.clone(),
        lopdf::Object::Reference(id) => doc
            .get_object(*id)
            .and_then(lopdf::Object::as_array)
            .expect("annots array")
            .clone(),
        _ => return Vec::new(),
    };
    let mut found = Vec::new();
    for item in items {
        let Ok(id) = item.as_reference() else {
            continue;
        };
        let Ok(dict) = doc.get_dictionary(id) else {
            continue;
        };
        let Ok(subtype) = dict.get(b"Subtype").and_then(lopdf::Object::as_name)
        else {
            continue;
        };
        if subtype != b"Link" {
            continue;
        }
        let nm = dict
            .get(b"NM")
            .ok()
            .and_then(|v| lopdf::decode_text_string(v).ok());
        let uri = dict
            .get(b"A")
            .ok()
            .and_then(|v| match v {
                lopdf::Object::Reference(aid) => doc.get_dictionary(*aid).ok(),
                lopdf::Object::Dictionary(d) => Some(d),
                _ => None,
            })
            .and_then(|a| a.get(b"URI").ok())
            .and_then(|u| match u {
                lopdf::Object::String(bytes, _) => {
                    Some(String::from_utf8_lossy(bytes).into_owned())
                }
                _ => None,
            });
        if let Some(uri) = uri {
            found.push((uri, nm));
        }
    }
    found
}

fn save_highlights_annotation(pdf_path: &Path) {
    use lopdf::{dictionary, Document, Object, StringFormat};

    let mut doc =
        Document::load(pdf_path).expect("load PDF for highlight save");
    let page_id = doc
        .get_pages()
        .into_iter()
        .nth(1)
        .map(|(_, id)| id)
        .unwrap_or_else(|| doc.page_iter().next().expect("first page"));
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Highlight",
        "Rect" => vec![
            Object::Integer(72),
            Object::Integer(680),
            Object::Integer(280),
            Object::Integer(700),
        ],
        "QuadPoints" => vec![
            Object::Integer(72),
            Object::Integer(700),
            Object::Integer(280),
            Object::Integer(700),
            Object::Integer(72),
            Object::Integer(680),
            Object::Integer(280),
            Object::Integer(680),
        ],
        "Contents" => Object::String(
            b"Preserved insight from Highlights.".to_vec(),
            StringFormat::Literal,
        ),
    });
    let annots_ref = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|p| p.get(b"Annots").ok())
        .and_then(|o| o.as_reference().ok());
    if let Some(arr_id) = annots_ref {
        let arr = doc
            .get_object_mut(arr_id)
            .expect("annots array object")
            .as_array_mut()
            .expect("annots array");
        arr.push(Object::Reference(annot_id));
    } else {
        let page = doc
            .get_object_mut(page_id)
            .expect("page obj")
            .as_dict_mut()
            .expect("page dict");
        let mut items = page
            .get(b"Annots")
            .ok()
            .and_then(|v| v.as_array().ok())
            .cloned()
            .unwrap_or_default();
        items.push(Object::Reference(annot_id));
        page.set("Annots", Object::Array(items));
    }
    doc.save(pdf_path)
        .expect("save PDF with Highlights annotation");
}

#[test]
fn real_pdf_linked_media_rename_reparent_annotation_scan_and_recatalog() {
    if skip_pandoc_xelatex("real PDF producer acceptance") {
        return;
    }
    let harness = AcceptanceHarness::new("bob-cli-accept-real-pdf");

    let work_dir = harness.temp.path().join("report-src");
    fs::create_dir_all(work_dir.join("media")).expect("media dir");
    fs::write(work_dir.join("media/plot.png"), VALID_PNG).expect("write png");
    let audio = harness.temp.path().join("linked_media.mp3");
    write_file(&audio, "ID3 acceptance audio");

    let body_filler = (0..110)
        .map(|i| {
            format!(
                "Paragraph {i:03} expands this linked report so the later citation moves past page three."
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let report_md = work_dir.join("linked_media.md");
    let md_text = format!(
        concat!(
            "# Linked Research Acceptance Report\n\n",
            "Opening [lead page]({url}).\n\n",
            "![Plot](media/plot.png)\n\n",
            "```rust\nfn verify_credit() -> bool {{ true }}\n```\n\n",
            "{filler}\n\n",
            "## Conclusion\n\n",
            "Late citation [lead page]({url}).\n",
        ),
        url = FINAL_URL,
        filler = body_filler,
    );
    write_file(&report_md, &md_text);

    // 1. Capture with -k, linked audio, and explicit producer pair.
    let create_out = harness
        .bob()
        .args(["ref", "create"])
        .arg(&report_md)
        .args([
            "--include-id",
            "-N",
            "linked_media",
            "-P",
            "sase",
            "-k",
            "--audio",
        ])
        .arg(&audio)
        .args(["-g", FINAL_AGENT, "-u", FINAL_URL])
        .output()
        .expect("real pandoc capture with -k");
    assert_success(&create_out);

    // 2. Drain queued PDF + audio via scan, run sync, and verify idempotence.
    assert_success(
        &harness
            .bob()
            .args(["ref", "scan", "--no-hooks"])
            .output()
            .expect("scan drain"),
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "linked_media",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );
    let pdf_path = harness.vault.join("lib/chat/linked_media.pdf");
    assert!(harness.vault.join("lib/chat/linked_media.mp3").is_file());
    let uris = page_one_credit_uris(&pdf_path);
    assert!(
        uris.iter().any(|(uri, nm)| uri == FINAL_URL
            && nm.as_deref() == Some("BobAgentCredit")),
        "page 1 must keep tagged BobAgentCredit URI annotation: {uris:?}"
    );

    let show_initial =
        ref_show_row(&harness.vault, "ref/chat/linked_media.md", &harness.temp);
    let source_ptr = show_initial["source_markdown"]
        .as_str()
        .expect("source_markdown pointer")
        .to_string();
    let source_digest_before = sha256_file(&harness.vault.join(&source_ptr));
    assert_eq!(
        fs::read(harness.vault.join(&source_ptr)).expect("saved source.md"),
        md_text.as_bytes()
    );

    // 3. Rename while eligible (before Highlights annotation).
    let rename_out = harness
        .bob()
        .args([
            "ref",
            "rename",
            "linked_media",
            "linked_media_renamed",
            "-f",
            "json",
        ])
        .output()
        .expect("rename eligible ref");
    assert_success(&rename_out);
    let renamed_pdf = harness.vault.join("lib/chat/linked_media_renamed.pdf");
    let renamed_note = harness.vault.join("ref/chat/linked_media_renamed.md");
    assert!(renamed_pdf.is_file());
    assert!(harness
        .vault
        .join("lib/chat/linked_media_renamed.mp3")
        .is_file());
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "linked_media_renamed",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );
    let renamed_row = ref_show_row(
        &harness.vault,
        "ref/chat/linked_media_renamed.md",
        &harness.temp,
    );
    assert_eq!(renamed_row["marker_id"], "linked_media_renamed");
    assert_eq!(renamed_row["source_markdown"], source_ptr);
    assert_eq!(
        sha256_file(&harness.vault.join(&source_ptr)),
        source_digest_before
    );

    // 4. Reparent to `research_area`.
    let reparent_out = harness
        .bob()
        .args([
            "ref",
            "reparent",
            "linked_media_renamed",
            "research_area",
            "-f",
            "json",
        ])
        .output()
        .expect("reparent ref");
    assert_success(&reparent_out);
    let sase_text = fs::read_to_string(harness.vault.join("sase.md"))
        .expect("read sase.md");
    let research_text =
        fs::read_to_string(harness.vault.join("research_area.md"))
            .expect("read research_area.md");
    assert!(
        !sase_text.contains("linked_media_renamed"),
        "old parent must lose reading task:\n{sase_text}"
    );
    assert_eq!(
        research_text.matches("linked_media_renamed").count(),
        1,
        "new parent must hold exactly one reading task:\n{research_text}"
    );

    // 5. Simulate Highlights saving an annotation + sidecar Markdown, then rescan.
    save_highlights_annotation(&renamed_pdf);
    write_file(
        &renamed_pdf.with_extension("md"),
        "# Linked Research Acceptance Report\n\n## Page 2\n\n> Preserved insight from Highlights.\n",
    );
    git_in(&harness.vault, ["add", "-A"]);
    git_in(
        &harness.vault,
        ["commit", "-q", "-m", "highlights annotation save"],
    );
    git_in(&harness.vault, ["push", "-q", "origin", "master"]);

    assert_success(
        &harness
            .bob()
            .args(["ref", "scan", "--no-hooks"])
            .output()
            .expect("rescan after highlights save"),
    );
    let synced_note =
        fs::read_to_string(&renamed_note).expect("read synced note");
    assert!(
        synced_note.contains("Preserved insight from Highlights."),
        "annotation must sync into note:\n{synced_note}"
    );
    assert_producer_everywhere(
        &harness.vault,
        &harness.temp,
        "linked_media_renamed",
        Some(FINAL_AGENT),
        Some(FINAL_URL),
    );
    let post_scan_uris = page_one_credit_uris(&renamed_pdf);
    assert!(
        post_scan_uris
            .iter()
            .any(|(uri, nm)| uri == FINAL_URL && nm.as_deref() == Some("BobAgentCredit")),
        "BobAgentCredit annotation survives Highlights save and rescan: {post_scan_uris:?}"
    );

    // 6. Strip `links` from `code.json` to exercise `bob ref recatalog` and
    //    prove body citation pages stay accurate (opening=1, late>=4).
    let code_path = harness
        .vault
        .join(&source_ptr)
        .parent()
        .expect("store dir")
        .join("code.json");
    let mut catalog: Value = serde_json::from_str(
        &fs::read_to_string(&code_path).expect("read code.json"),
    )
    .expect("parse code.json");
    catalog
        .as_object_mut()
        .expect("catalog object")
        .remove("links");
    write_file(
        &code_path,
        &serde_json::to_string_pretty(&catalog).expect("encode catalog"),
    );
    git_in(&harness.vault, ["add", "-f", ".bob"]);
    git_in(
        &harness.vault,
        ["commit", "-q", "-m", "drop links for recatalog"],
    );
    git_in(&harness.vault, ["push", "-q", "origin", "master"]);

    let recatalog_out = harness
        .bob()
        .args(["ref", "recatalog", "linked_media_renamed"])
        .output()
        .expect("recatalog links");
    assert_success(&recatalog_out);
    let recataloged: Value = serde_json::from_str(
        &fs::read_to_string(&code_path).expect("read recataloged code.json"),
    )
    .expect("parse recataloged code.json");
    let links = recataloged["links"].as_array().expect("recataloged links");
    assert_eq!(links.len(), 2, "{recataloged}");
    assert_eq!(links[0]["page"], 1, "{links:?}");
    let late_page = links[1]["page"].as_u64().expect("late link page");
    assert!(
        late_page >= 4,
        "late citation sharing agent_url must stay on body page >= 4: {links:?}"
    );
    assert_eq!(
        sha256_file(&harness.vault.join(&source_ptr)),
        source_digest_before
    );
    let final_row = ref_show_row(
        &harness.vault,
        "ref/chat/linked_media_renamed.md",
        &harness.temp,
    );
    assert_eq!(final_row["annotation_count"], 1, "{final_row}");
    assert_eq!(final_row["parent"], "research_area", "{final_row}");
    assert_eq!(
        final_row["marker_id"], "linked_media_renamed",
        "{final_row}"
    );
    assert_eq!(final_row["agent"], FINAL_AGENT, "{final_row}");
    assert_eq!(final_row["agent_url"], FINAL_URL, "{final_row}");

    // 7. Also verify name-only and absent real Pandoc PDF renders emit no
    //    `BobAgentCredit` URI annotation.
    let name_only_md = work_dir.join("name_only.md");
    write_file(&name_only_md, "# Name Only Report\n\nBody.\n");
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&name_only_md)
            .args(["-P", "sase", "-g", FINAL_AGENT])
            .output()
            .expect("render name-only real PDF"),
    );
    assert!(page_one_credit_uris(
        &harness.vault.join("lib/chat/name_only.pdf")
    )
    .is_empty());

    let absent_md = work_dir.join("absent.md");
    write_file(&absent_md, "# Absent Report\n\nBody.\n");
    assert_success(
        &harness
            .bob()
            .args(["ref", "create"])
            .arg(&absent_md)
            .args(["-P", "sase"])
            .output()
            .expect("render absent real PDF"),
    );
    assert!(
        page_one_credit_uris(&harness.vault.join("lib/chat/absent.pdf"))
            .is_empty()
    );
}
