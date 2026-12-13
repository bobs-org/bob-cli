//! Search, preview, and remote saved-thread counts for Bob Gmail.

mod gmail_support;

use std::{fs, os::unix::fs::PermissionsExt};

use gmail_support::{
    json_stdout, run_gmail, stderr, stdout, FakeGog, GmailEnv,
};
use serde_json::Value;

fn assert_success(output: &std::process::Output, label: &str) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{label} expected exit 0:\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

fn thread_get_calls(fake: &FakeGog) -> Vec<Vec<String>> {
    fake.calls()
        .into_iter()
        .filter(|call| {
            call.windows(3)
                .any(|items| items == ["gmail", "thread", "get"])
        })
        .collect()
}

fn saved_note(vault: &std::path::Path, messages: u64) {
    let path = vault.join("mail/2026/lease.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        format!(
            "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: 0123456789abcdef\ntitle: Lease renewal\nwho: Dana Whitfield\nstarted: 2026-11-05T12:00:00+00:00\nupdated: 2026-11-05T12:01:00+00:00\nmessages: {messages}\n---\nSaved mail.\n"
        ),
    )
    .unwrap();
}

#[test]
fn search_defaults_to_recent_inbox_caps_results_and_sanitizes_metadata() {
    let env = GmailEnv::new("bob-cli-gmail-search");
    let fake = FakeGog::new(&env, "gog").scenario("search_many");
    let output = run_gmail(&env, &fake, &["search", "-l", "99", "-f", "json"]);
    assert_success(&output, "gmail search");
    let document = json_stdout(&output);
    assert_eq!(document["query"], "in:inbox newer_than:30d");
    assert_eq!(document["limit"], 50);
    assert_eq!(document["threads"].as_array().unwrap().len(), 2);
    assert_eq!(document["threads"][0]["subject"], r"Lease renewal \#task");
    assert_eq!(document["threads"][0]["who"], "Dana Whitfield");
    assert_eq!(document["threads"][0]["messages"], 2);
    assert!(document["threads"][0]["snippet"].as_str().unwrap().len() <= 140);
    assert!(!document["threads"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("[["));
    assert_eq!(document["threads"][0]["saved_note"], Value::Null);

    let calls = fake.calls();
    let search = calls
        .iter()
        .find(|call| call.windows(2).any(|items| items == ["gmail", "search"]))
        .expect("Gmail search call");
    assert!(search.windows(2).any(|items| items == ["--max", "50"]));
    assert!(search.iter().any(|item| item == "in:inbox newer_than:30d"));
    let metadata = thread_get_calls(&fake);
    assert_eq!(metadata.len(), 2);
    // Real gog's `thread get` has no `--format`; omitting `--full` marks the
    // metadata read.
    assert!(metadata
        .iter()
        .all(|call| !call.iter().any(|item| item == "--format")));
    assert!(metadata
        .iter()
        .all(|call| !call.iter().any(|item| item == "--full")));
}

#[test]
fn search_uses_query_and_includes_saved_note_path() {
    let env = GmailEnv::new("bob-cli-gmail-search-saved");
    saved_note(env.vault(), 1);
    let fake = FakeGog::new(&env, "gog").scenario("search_one");
    let output = run_gmail(
        &env,
        &fake,
        &["search", "from:dana@example.test", "-f", "json"],
    );
    assert_success(&output, "gmail search saved");
    let document = json_stdout(&output);
    assert_eq!(document["query"], "from:dana@example.test");
    assert_eq!(document["limit"], 20);
    assert_eq!(document["threads"][0]["saved_note"], "mail/2026/lease.md");
    assert!(fake
        .calls()
        .iter()
        .any(|call| { call.windows(2).any(|items| items == ["--max", "20"]) }));
}

#[test]
fn peek_returns_preview_and_uses_private_body_free_cache_until_expiry() {
    let env = GmailEnv::new("bob-cli-gmail-peek");
    let fake = FakeGog::new(&env, "gog");
    let first =
        run_gmail(&env, &fake, &["peek", "0123456789abcdef", "-f", "json"]);
    assert_success(&first, "gmail peek");
    let document = json_stdout(&first);
    assert_eq!(document["verdict"], "resolved");
    assert_eq!(document["subject"], r"Lease renewal \#task");
    assert_eq!(document["who"], "Dana Whitfield");
    assert_eq!(document["messages"], 2);
    assert!(document["label"]
        .as_str()
        .unwrap()
        .contains("Dana Whitfield"));
    assert!(document["message"].as_str().unwrap().contains("2 messages"));

    let cache = env.root().join("home/.cache/bob-cli/gmail/peek.json");
    let cache_text = fs::read_to_string(&cache).expect("peek cache file");
    assert!(!cache_text.contains("snippet"));
    assert!(!cache_text.contains("payload"));
    assert!(!cache_text.contains("Hello"));
    assert_eq!(
        fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(cache.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    let second =
        run_gmail(&env, &fake, &["peek", "0123456789abcdef", "-f", "json"]);
    assert_success(&second, "cached gmail peek");
    assert_eq!(thread_get_calls(&fake).len(), 1);

    let mut cache_doc: Value = serde_json::from_str(&cache_text).unwrap();
    cache_doc["entries"]["you@example.com/0123456789abcdef"]["fetched_at"] =
        0.into();
    fs::write(&cache, serde_json::to_vec(&cache_doc).unwrap()).unwrap();
    let expired =
        run_gmail(&env, &fake, &["peek", "0123456789abcdef", "-f", "json"]);
    assert_success(&expired, "expired gmail peek");
    assert_eq!(thread_get_calls(&fake).len(), 2);
}

#[test]
fn peek_resolves_rfc822msgid_urls_through_threads_list() {
    let env = GmailEnv::new("bob-cli-gmail-peek-rfc");
    let fake = FakeGog::new(&env, "gog").scenario("search_one");
    let url =
        "https://mail.google.com/mail/u/0/#search/rfc822msgid%3Aone%40example.test";
    let output = run_gmail(&env, &fake, &["peek", url, "-f", "json"]);
    assert_success(&output, "rfc822msgid peek");
    let document = json_stdout(&output);
    assert_eq!(document["verdict"], "resolved");
    assert_eq!(document["thread_id"], "0123456789abcdef");
    let list = fake
        .calls()
        .into_iter()
        .find(|call| call.iter().any(|arg| arg == "gmail.users.threads.list"))
        .expect("threads.list for rfc822msgid");
    let params: Value = serde_json::from_str(
        &list
            .windows(2)
            .find(|pair| pair[0] == "--params")
            .expect("--params")[1],
    )
    .expect("params JSON");
    assert_eq!(params["q"], "rfc822msgid:one@example.test");
    assert!(!thread_get_calls(&fake).is_empty());
}

#[test]
fn peek_reports_zero_rfc822msgid_matches_without_fetching_thread_data() {
    let env = GmailEnv::new("bob-cli-gmail-peek-rfc-zero");
    let fake = FakeGog::new(&env, "gog").scenario("search_zero");
    let url =
        "https://mail.google.com/mail/u/0/#search/rfc822msgid%3Azero%40example.test";
    let output = run_gmail(&env, &fake, &["peek", url, "-f", "json"]);
    assert_success(&output, "rfc822msgid zero peek");
    let document = json_stdout(&output);
    assert_eq!(document["verdict"], "unresolvable");
    assert_eq!(document["thread_id"], Value::Null);
    assert!(fake.called_with(&["gmail.users.threads.list"]));
    assert!(thread_get_calls(&fake).is_empty());
}

#[test]
fn peek_reports_unresolvable_links_without_fetching_thread_data() {
    let env = GmailEnv::new("bob-cli-gmail-peek-unresolvable");
    let fake = FakeGog::new(&env, "gog");
    let output =
        run_gmail(&env, &fake, &["peek", "not-a-gmail-thread", "-f", "json"]);
    assert_success(&output, "unresolvable gmail peek");
    let document = json_stdout(&output);
    assert_eq!(document["verdict"], "unresolvable");
    assert_eq!(document["thread_id"], Value::Null);
    assert!(!document["message"].as_str().unwrap().is_empty());
    assert!(thread_get_calls(&fake).is_empty());
}

#[test]
fn list_remote_shows_live_new_message_count() {
    let env = GmailEnv::new("bob-cli-gmail-list-remote");
    saved_note(env.vault(), 1);
    let fake = FakeGog::new(&env, "gog");
    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote");
    let document = json_stdout(&output);
    assert_eq!(document["threads"][0]["messages"], 1);
    assert_eq!(document["threads"][0]["new_messages"], 1);
    assert_eq!(thread_get_calls(&fake).len(), 1);
    assert!(!thread_get_calls(&fake)[0]
        .iter()
        .any(|item| item == "--format" || item == "--full"));
}

const RAW_GOG_TEXT: &str = "PRIVATE_SENTINEL raw gog text";

/// Save one mail note per thread id, newest first in list order. Each note
/// records one message, and the fake's default thread has two.
fn saved_threads(vault: &std::path::Path, threads: &[&str]) {
    let directory = vault.join("mail/2026");
    fs::create_dir_all(&directory).unwrap();
    for (position, thread) in threads.iter().enumerate() {
        let day = 28 - position;
        fs::write(
            directory.join(format!("{thread}.md")),
            format!(
                "---\ntype: \"[[mail]]\"\ncontent: untrusted-email\ngmail_account: you@example.com\ngmail_thread_id: {thread}\ntitle: Thread {thread}\nwho: Dana\nstarted: 2026-10-01T12:00:00+00:00\nupdated: 2026-10-{day:02}T12:00:00+00:00\nmessages: 1\n---\nSaved mail.\n"
            ),
        )
        .unwrap();
    }
}

/// The table line for one saved thread.
fn table_row(text: &str, thread: &str) -> String {
    text.lines()
        .find(|line| line.contains(&format!("Thread {thread}")))
        .unwrap_or_else(|| panic!("no table row for {thread}:\n{text}"))
        .to_string()
}

#[test]
fn list_remote_keeps_the_healthy_row_beside_a_missing_thread() {
    const MISSING: &str = "00000000000000a1";
    const HEALTHY: &str = "00000000000000a2";
    let env = GmailEnv::new("bob-cli-gmail-list-remote-missing");
    // The missing thread comes first, so a run that stops there prints
    // nothing about the healthy one.
    saved_threads(env.vault(), &[MISSING, HEALTHY]);
    let fake = FakeGog::new(&env, "gog");
    fake.set_thread_fail(MISSING, &format!("notFound: {RAW_GOG_TEXT}"), 1);

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote with a missing thread");
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["shown"], 2);
    assert_eq!(document["diagnostics"], serde_json::json!([]));
    let missing = &document["threads"][0];
    assert_eq!(missing["thread_id"], MISSING);
    assert_eq!(missing["messages"], 1);
    assert!(missing.as_object().unwrap().contains_key("new_messages"));
    assert_eq!(missing["new_messages"], Value::Null);
    assert_eq!(
        missing["remote_error"],
        serde_json::json!({
            "kind": "not_found",
            "message": "Google has no matching Gmail item",
        })
    );
    let healthy = &document["threads"][1];
    assert_eq!(healthy["thread_id"], HEALTHY);
    assert_eq!(healthy["new_messages"], 1);
    assert_eq!(healthy["remote_error"], Value::Null);
    assert!(!stdout(&output).contains("PRIVATE_SENTINEL"));
    assert_eq!(thread_get_calls(&fake).len(), 2);

    let output = run_gmail(&env, &fake, &["list", "-r"]);
    assert_success(&output, "gmail list remote table with a missing thread");
    let text = stdout(&output);
    assert!(table_row(&text, HEALTHY).contains("1 (+1 new)"), "{text}");
    let missing = table_row(&text, MISSING);
    assert!(missing.contains("1 (not found)"), "{text}");
    assert!(!missing.contains("new"), "{text}");
    assert!(
        text.lines().any(|line| line
            == "could not read 1 of 2 threads from Gmail: 1 not found"),
        "{text}"
    );
    assert!(!text.contains("PRIVATE_SENTINEL"), "{text}");
}

#[test]
fn list_remote_reports_each_kind_of_thread_failure_on_its_own_row() {
    let env = GmailEnv::new("bob-cli-gmail-list-remote-kinds");
    let failures = [
        ("00000000000000b1", "unresolvable", "wrong thread"),
        ("00000000000000b2", "bad_json", "bad response"),
        ("00000000000000b3", "timeout", "timed out"),
        ("00000000000000b4", "transient", "Gmail error"),
        ("00000000000000b5", "network", "no connection"),
        ("00000000000000b6", "gog", "gog error"),
    ];
    const HEALTHY: &str = "00000000000000b7";
    let mut threads: Vec<&str> =
        failures.iter().map(|(thread, _, _)| *thread).collect();
    threads.push(HEALTHY);
    saved_threads(env.vault(), &threads);
    let fake = FakeGog::new(&env, "gog");
    fake.set_threads(serde_json::json!({
        "00000000000000b1": {"thread": {
            "id": "00000000000000ff", "historyId": "1", "messages": [],
        }},
        "00000000000000b2": {"thread": {"historyId": RAW_GOG_TEXT}},
    }));
    for (thread, stderr) in [
        ("00000000000000b3", "context deadline exceeded"),
        ("00000000000000b4", "backendError"),
        ("00000000000000b5", "connection reset"),
        ("00000000000000b6", "unclassified failure"),
    ] {
        fake.set_thread_fail(thread, &format!("{stderr}: {RAW_GOG_TEXT}"), 1);
    }

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote failure kinds");
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    for (row, (thread, kind, _)) in failures.iter().enumerate() {
        let row = &document["threads"][row];
        assert_eq!(row["thread_id"], *thread);
        assert_eq!(row["new_messages"], Value::Null, "{thread}");
        assert_eq!(row["remote_error"]["kind"], *kind, "{thread}");
        assert!(
            !row["remote_error"]["message"].as_str().unwrap().is_empty(),
            "{thread}"
        );
    }
    assert_eq!(document["threads"][6]["new_messages"], 1);
    assert!(!stdout(&output).contains("PRIVATE_SENTINEL"));

    let output = run_gmail(&env, &fake, &["list", "-r"]);
    assert_success(&output, "gmail list remote failure kinds table");
    let text = stdout(&output);
    for (thread, _, mark) in failures {
        assert!(
            table_row(&text, thread).contains(&format!("1 ({mark})")),
            "{thread} {mark}\n{text}"
        );
    }
    assert!(text.contains("could not read 6 of 7 threads from Gmail: "));
    assert!(!text.contains("PRIVATE_SENTINEL"), "{text}");
}

#[test]
fn list_remote_stops_asking_gmail_after_a_rate_limit() {
    const HEALTHY: &str = "00000000000000c1";
    const LIMITED: &str = "00000000000000c2";
    const UNASKED: &str = "00000000000000c3";
    let env = GmailEnv::new("bob-cli-gmail-list-remote-limit");
    saved_threads(env.vault(), &[HEALTHY, LIMITED, UNASKED]);
    let fake = FakeGog::new(&env, "gog");
    fake.set_thread_fail(
        LIMITED,
        &format!("rateLimitExceeded: {RAW_GOG_TEXT}"),
        1,
    );

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote after a rate limit");
    let document = json_stdout(&output);
    assert_eq!(document["threads"][0]["new_messages"], 1);
    for row in [1, 2] {
        let row = &document["threads"][row];
        assert_eq!(row["new_messages"], Value::Null);
        assert_eq!(row["remote_error"]["kind"], "rate_limited");
    }
    let calls = thread_get_calls(&fake);
    assert_eq!(calls.len(), 2);
    assert!(!calls.iter().flatten().any(|item| item == UNASKED));

    let output = run_gmail(&env, &fake, &["list", "-r"]);
    assert_success(&output, "gmail list remote table after a rate limit");
    assert!(stdout(&output)
        .contains("could not read 2 of 3 threads from Gmail: 2 rate limited"));
}

#[test]
fn list_remote_stops_asking_after_two_timeouts_in_a_row() {
    const HEALTHY: &str = "00000000000000c4";
    const TIMEOUT_ONE: &str = "00000000000000c5";
    const TIMEOUT_TWO: &str = "00000000000000c6";
    const UNASKED: &str = "00000000000000c7";
    let env = GmailEnv::new("bob-cli-gmail-list-two-timeouts");
    saved_threads(env.vault(), &[HEALTHY, TIMEOUT_ONE, TIMEOUT_TWO, UNASKED]);
    let fake = FakeGog::new(&env, "gog");
    for thread in [TIMEOUT_ONE, TIMEOUT_TWO] {
        fake.set_thread_fail(thread, "context deadline exceeded: timed out", 1);
    }

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote after two timeouts");
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["threads"][0]["new_messages"], 1);
    for row in 1..4 {
        assert_eq!(document["threads"][row]["new_messages"], Value::Null);
        assert_eq!(document["threads"][row]["remote_error"]["kind"], "timeout");
    }
    let calls = thread_get_calls(&fake);
    assert_eq!(calls.len(), 3);
    assert!(!calls.iter().flatten().any(|item| item == UNASKED));

    let output = run_gmail(&env, &fake, &["list", "-r"]);
    assert_success(&output, "gmail list remote table after two timeouts");
    assert!(stdout(&output)
        .contains("could not read 3 of 4 threads from Gmail: 3 timed out"));
}

#[test]
fn list_remote_resets_consecutive_timeout_count_after_a_good_read() {
    let threads = [
        "00000000000000c8",
        "00000000000000c9",
        "00000000000000ca",
        "00000000000000cb",
    ];
    let env = GmailEnv::new("bob-cli-gmail-list-timeout-reset");
    saved_threads(env.vault(), &threads);
    let fake = FakeGog::new(&env, "gog");
    for thread in [threads[0], threads[2]] {
        fake.set_thread_fail(thread, "context deadline exceeded: timed out", 1);
    }

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote with timeout reset");
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    for row in [0, 2] {
        assert_eq!(document["threads"][row]["new_messages"], Value::Null);
        assert_eq!(document["threads"][row]["remote_error"]["kind"], "timeout");
    }
    for row in [1, 3] {
        assert_eq!(document["threads"][row]["new_messages"], 1);
        assert_eq!(document["threads"][row]["remote_error"], Value::Null);
    }
    assert_eq!(thread_get_calls(&fake).len(), 4);
}

#[test]
fn list_remote_stops_after_two_timeouts_when_none_was_read() {
    let threads = ["00000000000000cc", "00000000000000cd", "00000000000000ce"];
    let env = GmailEnv::new("bob-cli-gmail-list-no-timeout-success");
    saved_threads(env.vault(), &threads);
    let fake = FakeGog::new(&env, "gog");
    for thread in [threads[0], threads[1]] {
        fake.set_thread_fail(thread, "context deadline exceeded: timed out", 1);
    }

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], false);
    for row in document["threads"].as_array().unwrap() {
        assert_eq!(row["new_messages"], Value::Null);
        assert_eq!(row["remote_error"]["kind"], "timeout");
    }
    assert_eq!(thread_get_calls(&fake).len(), 2);
}

#[test]
fn list_remote_fails_when_no_displayed_thread_could_be_read() {
    let env = GmailEnv::new("bob-cli-gmail-list-remote-none");
    let threads = ["00000000000000d1", "00000000000000d2"];
    saved_threads(env.vault(), &threads);
    let fake = FakeGog::new(&env, "gog").scenario("not_found");

    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let document = json_stdout(&output);
    assert_eq!(document["ok"], false);
    assert_eq!(
        document["diagnostics"],
        serde_json::json!([{
            "kind": "remote_counts_unavailable",
            "message": "No displayed thread could be read from Gmail.",
        }])
    );
    for row in document["threads"].as_array().unwrap() {
        assert_eq!(row["new_messages"], Value::Null);
        assert_eq!(row["remote_error"]["kind"], "not_found");
        assert_eq!(row["archive_receipts"], serde_json::json!([]));
    }
    assert_eq!(document["threads"].as_array().unwrap().len(), 2);

    let output = run_gmail(&env, &fake, &["list", "-r"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let text = stdout(&output);
    for thread in threads {
        assert!(table_row(&text, thread).contains("1 (not found)"), "{text}");
    }
    assert!(
        text.contains("could not read 2 of 2 threads from Gmail: 2 not found"),
        "{text}"
    );
}

#[test]
fn list_remote_with_no_saved_threads_succeeds() {
    let env = GmailEnv::new("bob-cli-gmail-list-remote-empty");
    let fake = FakeGog::new(&env, "gog");
    let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
    assert_success(&output, "gmail list remote with no saved threads");
    let document = json_stdout(&output);
    assert_eq!(document["ok"], true);
    assert_eq!(document["threads"], serde_json::json!([]));
    assert!(thread_get_calls(&fake).is_empty());
}

#[test]
fn list_remote_still_fails_as_a_whole_without_gmail_access() {
    const HEALTHY: &str = "00000000000000f1";
    const REFUSED: &str = "00000000000000f2";
    // An old gog, then sign-in and setup failures that appear only after one
    // thread was read: none of them is about a single thread.
    for (stderr_text, kind, code) in [
        (None, "gog_too_old", 2),
        (Some("invalid_grant"), "invalid_grant", 1),
        (Some("no refresh token"), "not_logged_in", 2),
        (Some("accessNotConfigured"), "api_disabled", 1),
    ] {
        let env = GmailEnv::new("bob-cli-gmail-list-remote-access");
        saved_threads(env.vault(), &[HEALTHY, REFUSED]);
        let mut fake = FakeGog::new(&env, "gog");
        match stderr_text {
            Some(text) => fake.set_thread_fail(
                REFUSED,
                &format!("{text}: {RAW_GOG_TEXT}"),
                1,
            ),
            None => fake = fake.scenario("too_old"),
        }

        let output = run_gmail(&env, &fake, &["list", "-r", "-f", "json"]);
        assert_eq!(output.status.code(), Some(code), "{kind}");
        let document = json_stdout(&output);
        assert_eq!(document["ok"], false, "{kind}");
        assert_eq!(document["error"]["kind"], kind);
        assert_eq!(document["threads"], Value::Null, "{kind}");
        assert!(!stdout(&output).contains("PRIVATE_SENTINEL"), "{kind}");

        let output = run_gmail(&env, &fake, &["list", "-r"]);
        assert_eq!(output.status.code(), Some(code), "{kind}");
        assert!(stdout(&output).is_empty(), "{kind}");
        assert!(stderr(&output).contains("bob gmail list: "), "{kind}");
    }
}
