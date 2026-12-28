//! `bob ref recatalog`: independent link and address backfills, dry runs,
//! atomic catalog updates, and scoped commits.

use crate::support::*;
use lopdf::{dictionary, Document, Object, Stream};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Output};

const SOURCE: &str = "# Recatalog fixture\n\nSee [the link](https://example.test/recatalog?q=one).\n\nBare URL: https://example.test/bare-url\n";
const URL: &str = "https://example.test/recatalog?q=one";
const BARE_URL: &str = "https://example.test/bare-url";
const REMOTE: &str = "git@github.com:example/atlas--research.git";
const REPORT: &str = "202611/cache age/report.md";

fn git_vault(temp: &TempDir) -> std::path::PathBuf {
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    vault
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn write_uri_pdf(path: &Path, uri: &str) {
    let mut document = Document::with_version("1.5");
    let pages_id = document.new_object_id();
    let annotation = document.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => Object::Array(vec![
            Object::Integer(10),
            Object::Integer(700),
            Object::Integer(220),
            Object::Integer(720),
        ]),
        "A" => dictionary! {
            "S" => "URI",
            "URI" => Object::string_literal(uri),
        },
    });
    let contents = document.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ]),
        "Contents" => contents,
        "Annots" => vec![Object::Reference(annotation)],
    });
    document.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = document.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    document.trailer.set("Root", catalog_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create pdf parent");
    }
    document.save(path).expect("write annotated PDF");
}

fn fixture_with_route(
    route: &str,
) -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-recatalog");
    let vault = git_vault(&temp);
    let source_hash = sha256(SOURCE.as_bytes());
    let source_pointer = format!(
        ".bob/ref-sources/papers/recatalog_fixture--{}/source.md",
        &source_hash[..12]
    );
    let store_dir = vault.join(&source_pointer).parent().unwrap().to_path_buf();
    fs::create_dir_all(&store_dir).expect("store dir");
    write_file(&store_dir.join("source.md"), SOURCE);
    let before_catalog = json!({
        "version": 1,
        "captured_at": "2026-10-01T12:00:00Z",
        "route": route,
        "source": {
            "sha256": source_hash,
            "bytes": SOURCE.len(),
            "origin": temp.path().join("missing.md")
        },
        "pdf": {"path": "lib/papers/recatalog_fixture.pdf", "sha256": "0".repeat(64)},
        "renderer": {"bob": "test", "pandoc": "test"},
        "future_field": {"preserve": [1, "exactly", null]},
        "blocks": [{
            "n": 1,
            "kind": "code",
            "lang": "rust",
            "classes": ["rust"],
            "attrs": {},
            "text": "fn saved_block() {}",
            "section": null,
            "page": 3,
            "page_end": 4,
            "page_source": "anchor"
        }]
    });
    write_file(
        &store_dir.join("code.json"),
        &serde_json::to_string_pretty(&before_catalog).expect("catalog JSON"),
    );
    write_uri_pdf(&vault.join("lib/papers/recatalog_fixture.pdf"), URL);
    fs::create_dir_all(vault.join("ref/papers")).expect("ref dir");
    write_file(
        &vault.join("ref/papers/recatalog_fixture.md"),
        &format!(
            "---\ntitle: Recatalog fixture\nsource_pdf: \"[[lib/papers/recatalog_fixture.pdf]]\"\nsource_markdown: {source_pointer}\n---\n\n# Recatalog fixture\n\n- [ ] #task #ref #hide ^ref\n"
        ),
    );
    commit_all(&vault, "seed recatalog fixture");
    (temp, vault, store_dir)
}

fn fixture() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    fixture_with_route("markdown")
}

fn read_catalog(store: &Path) -> Value {
    serde_json::from_slice(&fs::read(store.join("code.json")).unwrap()).unwrap()
}

fn set_origin(store: &Path, origin: &Path, links_recorded: bool) -> Value {
    let mut catalog = read_catalog(store);
    catalog["source"]["origin"] = json!(origin);
    catalog["source"]["future_field"] = json!({"keep": true});
    if links_recorded {
        catalog["links"] =
            json!([{"n": 1, "url": URL, "text": "saved", "extra": 1}]);
    }
    write_file(&store.join("code.json"), &catalog.to_string());
    catalog
}

fn report_repo(temp: &TempDir) -> std::path::PathBuf {
    let repo = temp.path().join("atlas");
    fs::create_dir_all(repo.join(REPORT).parent().unwrap()).unwrap();
    git_in(&repo, ["init", "-q"]);
    configure_test_git_identity(&repo);
    git_in(&repo, ["remote", "add", "origin", REMOTE]);
    write_file(&repo.join(REPORT), SOURCE);
    commit_all(&repo, "save report");
    repo
}

fn recatalog_command(temp: &TempDir, vault: &Path) -> std::process::Command {
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("recatalog")
        .env("BOB_DIR", vault)
        .env("NO_COLOR", "1")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", temp.path().join("state"));
    command
}

fn run_recatalog(temp: &TempDir, vault: &Path, args: &[&str]) -> Output {
    recatalog_command(temp, vault)
        .args(args)
        .output()
        .expect("run ref recatalog")
}

fn head_subject(vault: &Path) -> String {
    String::from_utf8(git_in(vault, ["log", "--format=%s", "-1"]).stdout)
        .expect("git subject utf8")
        .trim()
        .to_string()
}

fn has_pandoc() -> bool {
    std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok()
}

#[test]
fn recatalog_dry_run_then_commits_only_additive_link_records() {
    if !has_pandoc() {
        eprintln!("skipping recatalog integration: pandoc is required");
        return;
    }
    let (temp, vault, store_dir) = fixture();
    let catalog_path = store_dir.join("code.json");
    let before: Value = serde_json::from_slice(
        &fs::read(&catalog_path).expect("original catalog"),
    )
    .expect("original catalog JSON");
    let initial_head = head_subject(&vault);

    let dry = run_recatalog(&temp, &vault, &["-d"]);
    assert_success(&dry);
    let dry_report = stdout(&dry);
    assert!(
        dry_report.contains("would add 2 links (1 on pages)"),
        "dry run output:\n{dry_report}"
    );
    assert!(dry_report.contains("writes: none"), "{dry_report}");
    assert_eq!(
        fs::read(&catalog_path).expect("dry run left catalog unchanged"),
        serde_json::to_vec_pretty(&before).expect("original JSON bytes"),
    );
    assert_eq!(head_subject(&vault), initial_head);

    let output = run_recatalog(&temp, &vault, &[]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("added 2 links (1 on pages)"),
        "write output:\n{report}"
    );
    assert!(
        report.contains("address skipped (original file missing)"),
        "{report}"
    );
    assert!(report.contains("committed "), "scoped commit:\n{report}");
    assert_eq!(head_subject(&vault), "bob ref recatalog: 1 references");

    let after: Value = serde_json::from_slice(
        &fs::read(&catalog_path).expect("updated catalog"),
    )
    .expect("updated catalog JSON");
    for field in [
        "version",
        "captured_at",
        "route",
        "source",
        "pdf",
        "renderer",
        "future_field",
        "blocks",
    ] {
        assert_eq!(after[field], before[field], "field {field} is unchanged");
    }
    let links = after["links"].as_array().expect("link records");
    assert_eq!(links.len(), 2);
    assert_eq!(links[0]["url"], URL);
    assert_eq!(links[0]["page"], 1);
    assert_eq!(links[0]["page_source"], "annotation");
    assert_eq!(links[1]["url"], BARE_URL);
    assert_eq!(links[1]["page"], Value::Null);
    assert_eq!(links[1]["page_source"], Value::Null);
    let changed_paths =
        git_in(&vault, ["show", "--format=", "--name-only", "HEAD"]);
    assert_eq!(
        String::from_utf8(changed_paths.stdout)
            .expect("changed paths")
            .trim(),
        catalog_path.strip_prefix(&vault).unwrap().to_string_lossy(),
    );

    let again = run_recatalog(&temp, &vault, &["recatalog_fixture"]);
    assert_success(&again);
    assert!(
        stdout(&again).contains("skipped (already recorded)"),
        "repeat run:\n{}",
        stdout(&again)
    );
    assert_eq!(head_subject(&vault), "bob ref recatalog: 1 references");
}

#[test]
fn address_alone_needs_no_pdf_and_preserves_the_entire_catalog() {
    let (temp, vault, store) = fixture();
    let repo = report_repo(&temp);
    let mut expected = set_origin(&store, &repo.join(REPORT), true);
    fs::remove_file(vault.join("lib/papers/recatalog_fixture.pdf")).unwrap();
    commit_all(&vault, "seed recorded links without a PDF");
    let before = fs::read(store.join("code.json")).unwrap();
    let dry = run_recatalog(&temp, &vault, &["-d"]);
    assert_success(&dry);
    let preview = stdout(&dry);
    assert!(
        preview.contains(
            "links skipped (already recorded) · would add Git address"
        ),
        "{preview}"
    );
    assert!(preview.contains("Git addresses: 1"), "{preview}");
    assert!(preview.ends_with("writes: none\n"));
    assert_eq!(fs::read(store.join("code.json")).unwrap(), before);
    assert_eq!(head_subject(&vault), "seed recorded links without a PDF");

    let output = run_recatalog(&temp, &vault, &[]);
    assert_success(&output);
    let commit = stdout(&git_in(&repo, ["rev-parse", "HEAD"]));
    expected["source"]["repo"] = json!({
        "remote": REMOTE, "path": REPORT, "commit": commit.trim()
    });
    assert_eq!(read_catalog(&store), expected);
    assert_eq!(
        fs::read(store.join("source.md")).unwrap(),
        SOURCE.as_bytes()
    );
    assert_eq!(head_subject(&vault), "bob ref recatalog: 1 references");

    // A later matching HEAD must never replace the saved address.
    write_file(&repo.join("later.md"), "later");
    commit_all(&repo, "advance HEAD");
    let again = run_recatalog(&temp, &vault, &["recatalog_fixture"]);
    assert_success(&again);
    assert!(stdout(&again).contains("address skipped (already recorded)"));
    assert!(!stdout(&again).contains("committed "));
    assert_eq!(read_catalog(&store), expected);
}

#[test]
fn address_skips_unverifiable_origins_without_writes() {
    let (temp, vault, store) = fixture();
    let repo = report_repo(&temp);
    let origin = repo.join(REPORT);
    let check_skip = |path: &Path, reason: &str| {
        let before = set_origin(&store, path, true);
        let output = run_recatalog(&temp, &vault, &["recatalog_fixture"]);
        assert_success(&output);
        let report = stdout(&output);
        assert!(
            report.contains(&format!("address skipped ({reason})")),
            "{report}"
        );
        assert!(!report.contains("committed "), "{report}");
        assert_eq!(read_catalog(&store), before);
    };
    check_skip(Path::new(REPORT), "origin is not an absolute path");
    check_skip(&temp.path().join("missing.md"), "original file missing");
    let outside = temp.path().join("outside.md");
    write_file(&outside, SOURCE);
    check_skip(&outside, "outside Git or no HEAD");
    let untracked = repo.join("untracked.md");
    write_file(&untracked, SOURCE);
    check_skip(&untracked, "file missing at HEAD");
    write_file(&origin, &SOURCE.replace("fixture", "changed"));
    check_skip(&origin, "original file changed");
    commit_all(&repo, "change report");
    write_file(&origin, SOURCE);
    git_in(&repo, ["add", REPORT]);
    check_skip(&origin, "file differs at HEAD");
    commit_all(&repo, "restore report");
    git_in(&repo, ["remote", "rename", "origin", "upstream"]);
    git_in(
        &repo,
        ["remote", "add", "fork", "https://example.test/fork"],
    );
    check_skip(&origin, "multiple Git remotes without origin");
    git_in(&repo, ["remote", "remove", "fork"]);
    git_in(&repo, ["remote", "remove", "upstream"]);
    check_skip(&origin, "no Git remote");
}

#[test]
fn missing_pdf_only_skips_links() {
    let (temp, vault, store) = fixture();
    let repo = report_repo(&temp);
    git_in(&repo, ["remote", "rename", "origin", "upstream"]);
    set_origin(&store, &repo.join(REPORT), false);
    fs::remove_file(vault.join("lib/papers/recatalog_fixture.pdf")).unwrap();
    commit_all(&vault, "no links or PDF");
    let output = run_recatalog(&temp, &vault, &[]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("links skipped (no PDF) · added Git address"),
        "{report}"
    );
    let after = read_catalog(&store);
    assert!(after.get("links").is_none());
    assert_eq!(after["source"]["repo"]["remote"], REMOTE);
}

#[test]
fn pandoc_failure_still_commits_the_address_and_returns_failure() {
    let (temp, vault, store) = fixture();
    let repo = report_repo(&temp);
    set_origin(&store, &repo.join(REPORT), false);
    commit_all(&vault, "seed missing links and address");
    let output = recatalog_command(&temp, &vault)
        .env("BOB_PANDOC_COMMAND", temp.path().join("missing-pandoc"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = stdout(&output);
    assert!(report.contains("links skipped (pandoc failed:"), "{report}");
    assert!(report.contains("added Git address"), "{report}");
    assert_eq!(head_subject(&vault), "bob ref recatalog: 1 references");
    let after = read_catalog(&store);
    assert!(after.get("links").is_none());
    assert_eq!(after["source"]["repo"]["path"], REPORT);
}

#[test]
fn both_additions_share_one_commit() {
    if !has_pandoc() {
        return;
    }
    let (temp, vault, store) = fixture();
    let repo = report_repo(&temp);
    set_origin(&store, &repo.join(REPORT), false);
    commit_all(&vault, "seed missing links and address");
    let output = run_recatalog(&temp, &vault, &[]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("added 2 links (1 on pages) · added Git address"),
        "{report}"
    );
    assert_eq!(report.matches("committed ").count(), 1);
    assert_eq!(head_subject(&vault), "bob ref recatalog: 1 references");
    let after = read_catalog(&store);
    assert_eq!(after["source"]["repo"]["path"], REPORT);
    assert_eq!(after["links"][0]["url"], URL);
}

#[test]
fn recatalog_uses_snapshot_reader_for_snapshot_sources() {
    if !has_pandoc() {
        eprintln!(
            "skipping snapshot recatalog integration: pandoc is required"
        );
        return;
    }
    let (temp, vault, _) = fixture_with_route("note_snapshot");
    let output = run_recatalog(&temp, &vault, &["-d"]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("would add 2 links (1 on pages)"),
        "snapshot reader output:\n{report}"
    );
}
