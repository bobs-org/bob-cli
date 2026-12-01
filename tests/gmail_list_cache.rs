use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

mod support;

use support::vault_cache::{assert_same_output, Harness};

const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

fn vault_str(harness: &Harness) -> &str {
    harness.vault().to_str().expect("UTF-8 test vault path")
}

fn write_config(harness: &Harness, text: &str) -> PathBuf {
    let path = harness
        .vault()
        .parent()
        .expect("temp root")
        .join("config.yml");
    fs::write(&path, text).expect("write gmail config");
    path
}

fn default_config(harness: &Harness) -> PathBuf {
    write_config(harness, "gmail:\n  writer: test-host\n")
}

fn run_list(
    harness: &Harness,
    config: &Path,
    vault: &str,
    bypass: bool,
) -> std::process::Output {
    let args = ["gmail", "list", "-a", "-f", "json", "-b", vault];
    let mut command = harness.command(Path::new(BOB_BIN), &args, bypass);
    command.env("BOB_CONFIG_FILE", config);
    command.output().expect("run gmail list")
}

fn write_mail(
    harness: &Harness,
    relative: &str,
    account: &str,
    thread: &str,
    title: &str,
    who: &str,
    updated: &str,
) {
    harness.write(
        relative,
        format!(
            "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: {account}\ngmail_thread_id: {thread}\ntitle: {title}\nwho: {who}\nstarted: 2026-09-01T00:00:00+00:00\nupdated: {updated}\nmessages: 2\n---\nbody\n"
        ),
    );
}

fn age_all(harness: &Harness, names: &[&str]) {
    for name in names {
        harness.age_file(&harness.vault().join(name));
    }
}

fn threads(doc: &Value) -> Vec<Value> {
    doc["threads"].as_array().cloned().unwrap_or_default()
}

#[test]
fn warm_cache_is_used_and_bypass_preserves_cache_bytes() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    harness.write("tasks.md", "See [[mail/a]].\n");
    age_all(&harness, &["mail/a.md", "tasks.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cache = harness.cache_file("gmail-list-facts");
    assert!(cache.exists(), "gmail-list-facts cache was written");
    let before = fs::read(&cache).expect("read cache");
    let warm = run_list(&harness, &config, &vault, false);
    assert_same_output(&cold, &warm);
    assert_eq!(
        fs::read(&cache).unwrap(),
        before,
        "unchanged warm must not rewrite envelope"
    );

    {
        let mut envelope: Value =
            serde_json::from_slice(&fs::read(&cache).expect("read cache"))
                .expect("envelope");
        envelope["files"]["mail/a.md"]["facts"][0]["mail"]["Entry"]["title"] =
            Value::String("POISONED CACHE SENTINEL".to_string());
        fs::write(&cache, serde_json::to_vec(&envelope).expect("serialize"))
            .expect("poison cache");
    }
    let poisoned = run_list(&harness, &config, &vault, false);
    assert!(
        poisoned.status.success(),
        "{}",
        String::from_utf8_lossy(&poisoned.stderr)
    );
    let doc: Value =
        serde_json::from_slice(&poisoned.stdout).expect("list JSON");
    assert!(
        doc.to_string().contains("POISONED CACHE SENTINEL"),
        "warm hit reuses cached fact: {doc}"
    );

    let before_bypass = fs::read(&cache).expect("poisoned cache bytes");
    let bypass = run_list(&harness, &config, &vault, true);
    assert!(
        bypass.status.success(),
        "{}",
        String::from_utf8_lossy(&bypass.stderr)
    );
    assert_same_output(&cold, &bypass);
    assert_eq!(
        fs::read(&cache).unwrap(),
        before_bypass,
        "bypass must not touch cache state"
    );
}

#[test]
fn copied_binary_rejects_facts_from_the_original_build() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    age_all(&harness, &["mail/a.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let args = ["gmail", "list", "-a", "-f", "json", "-b", vault.as_str()];
    let first = {
        let mut command = harness.command(Path::new(BOB_BIN), &args, false);
        command.env("BOB_CONFIG_FILE", &config);
        command.output().expect("first run")
    };
    assert!(first.status.success());
    let cache = harness.cache_file("gmail-list-facts");
    let first_build =
        harness.read_envelope(&cache)["build"]["executable"].clone();
    {
        let mut envelope: Value =
            serde_json::from_slice(&fs::read(&cache).expect("read cache"))
                .expect("envelope");
        envelope["files"]["mail/a.md"]["facts"][0]["mail"]["Entry"]["title"] =
            Value::String("POISONED CACHE SENTINEL".to_string());
        fs::write(&cache, serde_json::to_vec(&envelope).expect("serialize"))
            .expect("poison cache");
    }

    let copied = harness.copy_binary(Path::new(BOB_BIN), "bob-copy");
    let rebuilt = {
        let mut command = harness.command(&copied, &args, false);
        command.env("BOB_CONFIG_FILE", &config);
        command.output().expect("rebuilt run")
    };
    assert!(
        rebuilt.status.success(),
        "{}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    assert_same_output(&first, &rebuilt);
    let envelope = harness.read_envelope(&cache);
    assert_ne!(envelope["build"]["executable"], first_build);
    assert!(
        !envelope.to_string().contains("POISONED CACHE SENTINEL"),
        "copied binary rebuilt instead of reusing poisoned facts"
    );
}

#[test]
fn backlink_only_edit_updates_warm_without_rereading_mail() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    harness.write("tasks.md", "See [[mail/a]].\n");
    age_all(&harness, &["mail/a.md", "tasks.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    let doc: Value = serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert_eq!(threads(&doc)[0]["backlinks"], 1);

    harness.write(
        "tasks.md",
        "See [[mail/a]] and [[mail/a|again]].\nSee [[a]].\n",
    );
    harness.age_file(&harness.vault().join("tasks.md"));
    let warm = run_list(&harness, &config, &vault, false);
    let warm_doc: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert_eq!(
        warm_doc["threads"][0]["backlinks"], 1,
        "distinct sources count once: {warm_doc}"
    );
    harness.write("other.md", "Link [[mail/a]].\n");
    harness.age_file(&harness.vault().join("other.md"));
    let warm2 = run_list(&harness, &config, &vault, false);
    let doc2: Value =
        serde_json::from_slice(&warm2.stdout).expect("warm2 JSON");
    assert_eq!(
        doc2["threads"][0]["backlinks"], 2,
        "untouched mail facts produce new backlink total: {doc2}"
    );
    let bypass = run_list(&harness, &config, &vault, true);
    assert_same_output(&warm2, &bypass);
}

#[test]
fn journal_only_dead_digest_changes_footer_with_warm_facts() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    let url = "https://mail.google.com/mail/u/0/#all/0123456789abcdef";
    harness.write("tasks.md", format!("See {url}\n"));
    age_all(&harness, &["mail/a.md", "tasks.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    let doc: Value = serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert_eq!(
        doc.get("footer").and_then(|v| v.as_str()),
        Some("1 Gmail links waiting · 0 gone")
    );

    let digest = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(url.as_bytes()))
    };
    let journal_dir = harness.vault().join(".bob/gmail");
    fs::create_dir_all(&journal_dir).expect("journal dir");
    let line = serde_json::json!({
        "v": 1,
        "ts": "2026-07-10T12:00:00+00:00",
        "host": "test-host",
        "kind": "gmail.link_failed",
        "value": {"url_digest": digest, "reason": "gone"},
    });
    fs::write(
        journal_dir.join("test-host.jsonl"),
        format!("{}\n", serde_json::to_string(&line).unwrap()),
    )
    .expect("write dead journal");
    let warm = run_list(&harness, &config, &vault, false);
    assert!(warm.status.success());
    let warm_doc: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert_eq!(
        warm_doc.get("footer").and_then(|v| v.as_str()),
        Some("0 Gmail links waiting · 1 gone"),
        "journal-only edit changes footer without reparsing notes: {warm_doc}"
    );
    let bypass = run_list(&harness, &config, &vault, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn folder_and_account_changes_match_bypass() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/mine.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Mine",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    write_mail(
        &harness,
        "archive/theirs.md",
        "other@example.com",
        "bbbbbbbbbbbbbbbb",
        "Theirs",
        "Bo",
        "2026-09-21T12:00:00+00:00",
    );
    age_all(&harness, &["mail/mine.md", "archive/theirs.md"]);
    let config = write_config(
        &harness,
        "gmail:\n  account: you@example.com\n  writer: test-host\n  folder: mail\n",
    );
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    let doc: Value = serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert_eq!(doc["total"], 1);

    // Folder change invalidates the namespace fingerprint.
    let folder_config = write_config(
        &harness,
        "gmail:\n  writer: test-host\n  folder: archive\n",
    );
    let warm = run_list(&harness, &folder_config, &vault, false);
    let warm_doc: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert_eq!(warm_doc["total"], 1);
    assert_eq!(warm_doc["threads"][0]["path"], "archive/theirs.md");
    let bypass = run_list(&harness, &folder_config, &vault, true);
    assert_same_output(&warm, &bypass);

    // Account scoping stays a post-load filter over the same facts.
    let scoped = write_config(
        &harness,
        "gmail:\n  account: other@example.com\n  writer: test-host\n  folder: mail\n",
    );
    let scoped_warm = run_list(&harness, &scoped, &vault, false);
    let scoped_doc: Value =
        serde_json::from_slice(&scoped_warm.stdout).expect("scoped JSON");
    assert_eq!(
        scoped_doc["total"], 0,
        "account filter applies after load: {scoped_doc}"
    );
    let scoped_bypass = run_list(&harness, &scoped, &vault, true);
    assert_same_output(&scoped_warm, &scoped_bypass);
}

#[test]
fn hidden_dotmd_invalid_bytes_symlink_duplicates_parity() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/good.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Good",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    write_mail(
        &harness,
        "mail/good-copy.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Good",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    harness.write(
        "mail/bad.md",
        "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: not-hex\ntitle: Bad\nwho: Dana\n---\nbody\n",
    );
    // Hidden mail is indexed but its body never counts as a backlink source.
    harness.write(
        "mail/.hidden/three.md",
        "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: 11223344\ntitle: Three\nwho: Dana\nstarted: 2026-09-01T00:00:00+00:00\nupdated: 2026-09-22T12:00:00+00:00\nmessages: 2\n---\nHidden [[mail/good]] body is not a backlink source.\n",
    );
    // Uppercase extension: backlink source only, never an index member.
    harness.write(
        "mail/upper.MD",
        "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: bbbbbbbbbbbbbbbb\ntitle: Upper\nwho: Dana\nstarted: 2026-09-01T00:00:00+00:00\nupdated: 2026-09-23T12:00:00+00:00\nmessages: 2\n---\nSee [[mail/good-copy]].\n",
    );
    // Valid frontmatter with invalid body bytes: index stays, body facts drop.
    harness.write(
        "mail/invalid.md",
        b"---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: cccccccccccccccc\ntitle: Invalid\nwho: Dana\nstarted: 2026-09-01T00:00:00+00:00\nupdated: 2026-09-24T12:00:00+00:00\nmessages: 2\n---\n\xff\xfe invalid\n",
    );
    harness.write("tasks.md", "See [[mail/good-copy]].\n");
    age_all(
        &harness,
        &[
            "mail/good.md",
            "mail/good-copy.md",
            "mail/bad.md",
            "mail/.hidden/three.md",
            "mail/upper.MD",
            "mail/invalid.md",
            "tasks.md",
        ],
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            harness.vault().join("mail/good.md"),
            harness.vault().join("mail/link.md"),
        )
        .expect("symlink mail note");
    }
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let doc: Value = serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert_eq!(doc["skipped_malformed"], 1, "bad hex counts once: {doc}");
    assert_eq!(
        doc["duplicates"].as_array().unwrap().len(),
        1,
        "duplicate identity reported: {doc}"
    );
    let warm = run_list(&harness, &config, &vault, false);
    assert_same_output(&cold, &warm);
    let bypass = run_list(&harness, &config, &vault, true);
    assert_same_output(&cold, &bypass);
}

#[test]
fn link_template_change_rerenders_without_reparsing() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    age_all(&harness, &["mail/a.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    assert!(cold.status.success());
    let cold_doc: Value =
        serde_json::from_slice(&cold.stdout).expect("cold JSON");
    assert!(cold_doc["threads"][0]["label"]
        .as_str()
        .unwrap()
        .contains("Lease"));

    let templated = write_config(
        &harness,
        "gmail:\n  writer: test-host\n  link_label: \"SUBJECT:{subject}|{who}\"\n",
    );
    let warm = run_list(&harness, &templated, &vault, false);
    assert!(warm.status.success());
    let warm_doc: Value =
        serde_json::from_slice(&warm.stdout).expect("warm JSON");
    assert_eq!(
        warm_doc["threads"][0]["label"], "SUBJECT:Lease¦Dana",
        "template reapplied post-load: {warm_doc}"
    );
    let bypass = run_list(&harness, &templated, &vault, true);
    assert_same_output(&warm, &bypass);
}

#[test]
fn folder_path_blocked_by_file_is_fatal() {
    let harness = Harness::new();
    harness.write("blocking", "i am a file, not a directory\n");
    harness.age_file(&harness.vault().join("blocking"));
    let config = write_config(
        &harness,
        "gmail:\n  writer: test-host\n  folder: blocking\n",
    );
    let vault = vault_str(&harness).to_string();
    let output = run_list(&harness, &config, &vault, false);
    assert!(
        !output.status.success(),
        "folder blocked by a file must be fatal"
    );
    let bypass = run_list(&harness, &config, &vault, true);
    assert_eq!(output.status.code(), bypass.status.code());
    assert_eq!(output.stderr, bypass.stderr);
}

#[test]
fn corruption_and_unwritable_storage_fallback() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    age_all(&harness, &["mail/a.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    assert!(cold.status.success());
    let cache = harness.cache_file("gmail-list-facts");
    fs::write(&cache, b"corrupt JSON").expect("corrupt cache");
    let recovered = run_list(&harness, &config, &vault, false);
    assert!(
        recovered.status.success(),
        "{}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    assert_same_output(&cold, &recovered);

    // Unwritable storage falls back without changing scan results.
    let cache_home = harness.vault().parent().unwrap().join("cache");
    let cli_cache = cache_home.join("bob-cli");
    fs::create_dir_all(&cli_cache).expect("cli cache dir");
    fs::write(cli_cache.join("vault-cache"), b"not a directory").ok();
    let fallback = run_list(&harness, &config, &vault, false);
    assert!(fallback.status.success());
    assert_same_output(&cold, &fallback);
}

#[test]
fn create_delete_rename_parity() {
    let harness = Harness::new();
    write_mail(
        &harness,
        "mail/a.md",
        "you@example.com",
        "aaaaaaaaaaaaaaaa",
        "Lease",
        "Dana",
        "2026-09-20T12:00:00+00:00",
    );
    age_all(&harness, &["mail/a.md"]);
    let config = default_config(&harness);
    let vault = vault_str(&harness).to_string();
    let cold = run_list(&harness, &config, &vault, false);
    assert!(cold.status.success());

    write_mail(
        &harness,
        "mail/b.md",
        "you@example.com",
        "bbbbbbbbbbbbbbbb",
        "Second",
        "Bo",
        "2026-09-21T12:00:00+00:00",
    );
    harness.age_file(&harness.vault().join("mail/b.md"));
    let created = run_list(&harness, &config, &vault, false);
    let doc: Value =
        serde_json::from_slice(&created.stdout).expect("created JSON");
    assert_eq!(doc["total"], 2);
    assert_same_output(&created, &run_list(&harness, &config, &vault, true));

    fs::remove_file(harness.vault().join("mail/a.md")).expect("delete mail");
    let deleted = run_list(&harness, &config, &vault, false);
    let deleted_doc: Value =
        serde_json::from_slice(&deleted.stdout).expect("deleted JSON");
    assert_eq!(deleted_doc["total"], 1);
    assert_same_output(&deleted, &run_list(&harness, &config, &vault, true));

    fs::rename(
        harness.vault().join("mail/b.md"),
        harness.vault().join("mail/renamed.md"),
    )
    .expect("rename mail");
    let renamed = run_list(&harness, &config, &vault, false);
    let renamed_doc: Value =
        serde_json::from_slice(&renamed.stdout).expect("renamed JSON");
    assert_eq!(renamed_doc["threads"][0]["path"], "mail/renamed.md");
    assert_same_output(&renamed, &run_list(&harness, &config, &vault, true));
}
