use std::{
    cell::Cell,
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
    time::{Duration, SystemTime},
};

use chrono::NaiveDateTime;
use rusqlite::Connection;

use super::{
    alfred::read_alfred_history,
    clipboard::{normalize_clipboard_output, read_agreed_history},
    clipy::read_clipy_history,
    files::AttachmentLimits,
    files::{
        classify_path_candidate, percent_decode, sanitize_file_name,
        sha256_hex, snippet_slug, PathState,
    },
    history::{
        CommandOrigin, EntryKind, HistoryEntry, HistoryProvider, ProviderError,
        SelectionSource,
    },
    model::PlannedFileSource,
    persist::TEMP_COUNTER,
    plan::{
        is_structural_line, MAX_ATTACHMENT_COUNT, MAX_INLINE_CHARACTERS,
        MAX_LINES,
    },
    render::rendered_lines,
    ClipMode, ClipPlan, ClipReservations,
};

use crate::native::env::TestEnvGuard;

fn plan(
    bob_dir: &Path,
    _header: Option<&str>,
    clipboard: &str,
    now: NaiveDateTime,
) -> Result<ClipPlan, String> {
    super::plan(bob_dir, clipboard, now, "  ")
}

fn plan_history(
    bob_dir: &Path,
    clipboards: &[String],
    now: NaiveDateTime,
) -> Result<ClipPlan, String> {
    super::plan_history(bob_dir, clipboards, now, "  ")
}

fn test_root(label: &str) -> PathBuf {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = env::temp_dir().join(format!(
        "bob-capture-clip-{label}-{}-{sequence}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create test root");
    root
}

fn test_now() -> NaiveDateTime {
    NaiveDateTime::parse_from_str("2026-07-15 13:14:15", "%Y-%m-%d %H:%M:%S")
        .expect("time")
}

#[test]
fn normalizes_clipboard_text_and_rejects_binary_or_empty() {
    assert_eq!(
        normalize_clipboard_output(b"one\r\ntwo\rthree\n \n".to_vec())
            .expect("normalize"),
        "one\ntwo\nthree"
    );
    assert!(normalize_clipboard_output(vec![b'a', 0]).is_err());
    assert!(normalize_clipboard_output(vec![0xff]).is_err());
    assert_eq!(
        normalize_clipboard_output(b" \n\n".to_vec()).unwrap_err(),
        "clipboard is empty"
    );
}

fn fake_command_provider() -> HistoryProvider {
    HistoryProvider::Command {
        argv: vec!["fake-history".to_string()],
        origin: CommandOrigin::Env,
    }
}

fn fake_alfred_provider() -> HistoryProvider {
    HistoryProvider::Alfred(PathBuf::from("/fake/clipboard.alfdb"))
}

fn fake_clipy_provider() -> HistoryProvider {
    HistoryProvider::Clipy(PathBuf::from("/fake/sqlite.db"))
}

fn text_history(values: &[&str], at: Option<SystemTime>) -> Vec<HistoryEntry> {
    values
        .iter()
        .map(|value| HistoryEntry::text(value.to_string(), at, None))
        .collect()
}

fn agreement_time() -> SystemTime {
    std::time::UNIX_EPOCH + Duration::from_secs(1_794_000_000)
}

#[test]
fn clipboard_history_agrees_on_the_first_poll() {
    let provider = fake_command_provider();
    let base = agreement_time();
    let mut reads = 0;
    let result = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        3,
        |_, count| {
            reads += 1;
            assert_eq!(count, 3);
            Ok(text_history(&["live", "older", "oldest"], None))
        },
        || base,
        |_| panic!("an immediate agreement must not sleep"),
        |_| None,
    )
    .expect("matching history");
    assert_eq!(reads, 1);
    assert_eq!(result.values, ["live", "older", "oldest"]);
    assert_eq!(result.provider, "command");
    assert_eq!(result.entries.len(), 3);
}

#[test]
fn clipboard_history_waits_for_a_lagging_provider_to_agree() {
    let provider = fake_command_provider();
    let base = agreement_time();
    let elapsed = Cell::new(Duration::ZERO);
    let reads = Cell::new(0);
    let result = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, _| {
            let attempt = reads.get();
            reads.set(attempt + 1);
            if attempt == 0 {
                Ok(text_history(&["previous", "older"], None))
            } else {
                Ok(text_history(&["live", "previous"], None))
            }
        },
        || base + elapsed.get(),
        |duration| elapsed.set(elapsed.get() + duration),
        |_| None,
    )
    .expect("provider catches up within the wait");
    assert_eq!(reads.get(), 2);
    assert_eq!(elapsed.get(), Duration::from_millis(150));
    assert_eq!(result.values, ["live", "previous"]);
}

#[test]
fn slow_agreeing_provider_is_trusted_past_the_deadline() {
    // A read that starts inside the wait but finishes after it (a slow
    // history command) still agrees; it must never be reported as a
    // mismatch.
    let provider = fake_command_provider();
    let base = agreement_time();
    let elapsed = Cell::new(Duration::ZERO);
    let result = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, _| {
            elapsed.set(elapsed.get() + Duration::from_secs(2));
            Ok(text_history(&["live", "older"], None))
        },
        || base + elapsed.get(),
        |_| panic!("an agreeing read must not sleep"),
        |_| None,
    )
    .expect("a slow agreeing provider is accepted");
    assert_eq!(result.values, ["live", "older"]);
    assert_eq!(result.provider, "command");
}

#[test]
fn stale_clipboard_history_refuses_after_the_shared_deadline() {
    let provider = fake_alfred_provider();
    let base = agreement_time();
    let stale = base - Duration::from_secs(16 * 24 * 60 * 60);
    let elapsed = Cell::new(Duration::ZERO);
    let reads = Cell::new(0);
    let error = read_agreed_history(
        "new".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::DefaultAuto,
        3,
        |_, _| {
            reads.set(reads.get() + 1);
            Ok(text_history(&["old", "older", "oldest"], Some(stale)))
        },
        || base + elapsed.get(),
        |duration| elapsed.set(elapsed.get() + duration),
        |_| Some(false),
    )
    .expect_err("stale history never agrees");
    assert_eq!(error.code, Some("clipboard_history_mismatch"));
    assert!(error.message.contains("newest entry 16 days old"));
    assert!(error.message.contains("doesn't match the live clipboard"));
    assert!(error
        .message
        .ends_with("`%c` still captures the live clipboard alone"));
    assert_eq!(elapsed.get(), Duration::from_millis(1_500));
    assert_eq!(reads.get(), 10);
}

#[test]
fn concealed_live_clip_refuses_with_the_likely_cause_hint() {
    let provider = fake_alfred_provider();
    let base = agreement_time();
    let elapsed = Cell::new(Duration::ZERO);
    let error = read_agreed_history(
        "secret".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::DefaultAuto,
        2,
        |_, _| {
            Ok(text_history(
                &["previous copy", "older"],
                Some(base - Duration::from_secs(3)),
            ))
        },
        || base + elapsed.get(),
        |duration| elapsed.set(elapsed.get() + duration),
        |_| Some(true),
    )
    .expect_err("history skipped the concealed copy");
    assert_eq!(error.code, Some("clipboard_history_mismatch"));
    assert!(error
        .message
        .contains("password-manager, transient, or ignored-app"));
    assert_eq!(elapsed.get(), Duration::from_millis(1_500));
}

#[test]
fn auto_uses_the_first_provider_that_agrees() {
    let alfred = fake_alfred_provider();
    let clipy = fake_clipy_provider();
    let base = agreement_time();
    let mut read_order = Vec::new();
    let result = read_agreed_history(
        "live".to_string(),
        &[alfred, clipy],
        &SelectionSource::DefaultAuto,
        2,
        |provider, _| {
            read_order.push(match provider {
                HistoryProvider::Alfred(_) => "Alfred",
                HistoryProvider::Clipy(_) => "Clipy",
                HistoryProvider::Command { .. } => "command",
            });
            if matches!(provider, HistoryProvider::Alfred(_)) {
                Ok(text_history(&["stale", "older"], None))
            } else {
                Ok(text_history(&["live", "older"], None))
            }
        },
        || base,
        |_| panic!("a later provider agreed on the first poll"),
        |_| None,
    )
    .expect("Clipy agrees after Alfred does not");
    assert_eq!(read_order, ["Alfred", "Clipy"]);
    assert_eq!(result.provider, "clipy");
}

#[test]
fn busy_provider_is_retried_until_it_agrees() {
    let provider = fake_command_provider();
    let base = agreement_time();
    let elapsed = Cell::new(Duration::ZERO);
    let reads = Cell::new(0);
    let result = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, _| {
            let attempt = reads.get();
            reads.set(attempt + 1);
            if attempt == 0 {
                Err(ProviderError::Busy("database is locked".to_string()))
            } else {
                Ok(text_history(&["live", "older"], None))
            }
        },
        || base + elapsed.get(),
        |duration| elapsed.set(elapsed.get() + duration),
        |_| None,
    )
    .expect("busy provider recovered");
    assert_eq!(reads.get(), 2);
    assert_eq!(result.values, ["live", "older"]);
}

#[test]
fn auto_skips_a_permanent_provider_failure() {
    let alfred = fake_alfred_provider();
    let clipy = fake_clipy_provider();
    let base = agreement_time();
    let result = read_agreed_history(
        "live".to_string(),
        &[alfred, clipy],
        &SelectionSource::DefaultAuto,
        2,
        |provider, _| match provider {
            HistoryProvider::Alfred(_) => Err(ProviderError::Unsupported(
                "unsupported Alfred clipboard database".to_string(),
            )),
            HistoryProvider::Clipy(_) => {
                Ok(text_history(&["live", "older"], None))
            }
            HistoryProvider::Command { .. } => unreachable!(),
        },
        || base,
        |_| panic!("Clipy agreed on the first poll"),
        |_| None,
    )
    .expect("auto skips Alfred and uses Clipy");
    assert_eq!(result.provider, "clipy");
}

#[test]
fn agreeing_history_must_be_complete_and_text() {
    let provider = fake_command_provider();
    let base = agreement_time();
    let short = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        3,
        |_, _| Ok(text_history(&["live", "older"], None)),
        || base,
        |_| panic!("the head agrees immediately"),
        |_| None,
    )
    .expect_err("short history refuses");
    assert_eq!(short.code, Some("clipboard_history_short"));
    assert!(short.message.contains("requested 3 entries but only 2"));

    let non_text = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, _| {
            Ok(vec![
                HistoryEntry::text("live".to_string(), None, None),
                HistoryEntry::not_text("file or image".to_string(), None, None),
            ])
        },
        || base,
        |_| panic!("the head agrees immediately"),
        |_| None,
    )
    .expect_err("non-text history refuses");
    assert_eq!(non_text.code, Some("clipboard_history_not_text"));
    assert!(non_text.message.contains("entry 2 is a file or image"));

    let elapsed = Cell::new(Duration::ZERO);
    let invalid_head = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, _| Ok(text_history(&["  \n", "older"], None)),
        || base + elapsed.get(),
        |duration| elapsed.set(elapsed.get() + duration),
        |_| None,
    )
    .expect_err("an unnormalizable head never agrees");
    assert_eq!(invalid_head.code, Some("clipboard_history_mismatch"));
    assert!(invalid_head
        .message
        .contains("newest entry could not be normalized"));
    assert!(invalid_head
        .message
        .contains("doesn't match the live clipboard"));
}

#[test]
fn history_does_not_inspect_entries_beyond_the_requested_count() {
    let provider = fake_command_provider();
    let base = agreement_time();
    let mut requested = 0;
    let result = read_agreed_history(
        "live".to_string(),
        std::slice::from_ref(&provider),
        &SelectionSource::EnvCommand,
        2,
        |_, count| {
            requested = count;
            Ok(vec![
                HistoryEntry::text("live".to_string(), None, None),
                HistoryEntry::text("older".to_string(), None, None),
                HistoryEntry::not_text(
                    "unsupported surplus".to_string(),
                    None,
                    None,
                ),
            ])
        },
        || base,
        |_| panic!("the head agrees immediately"),
        |_| None,
    )
    .expect("surplus row is ignored");
    assert_eq!(requested, 2);
    assert_eq!(result.values, ["live", "older"]);
    assert_eq!(result.entries.len(), 2);
}

#[test]
fn reads_clipy_sqlite_assets_in_deterministic_order() {
    let root = test_root("clipy-database");
    let database = root.join("sqlite.db");
    let connection = Connection::open(&database).expect("fixture database");
    create_clipy_fixture_schema(&connection);
    connection
        .execute(
            "INSERT INTO pasteboardHistories (id, updateAt) VALUES (?1, ?2)",
            ("older", 1_i64),
        )
        .expect("older history");
    // Inserted "same-b" first so its `id` sorts after "same-a" while its
    // `rowid` sorts before it: the old `id DESC` tie-break would return
    // "same-a" first, the fixed `rowid DESC` tie-break returns "same-b".
    connection
        .execute(
            "INSERT INTO pasteboardHistories (id, updateAt) VALUES (?1, ?2)",
            ("same-b", 2_i64),
        )
        .expect("tie history b");
    connection
        .execute(
            "INSERT INTO pasteboardHistories (id, updateAt) VALUES (?1, ?2)",
            ("same-a", 2_i64),
        )
        .expect("tie history a");
    insert_clipy_asset(
        &connection,
        "asset-1",
        "same-a",
        0,
        "public.utf8-plain-text",
        b"newest\r\ntext",
    );
    insert_clipy_asset(
        &connection,
        "asset-2",
        "same-b",
        0,
        "public.file-url",
        b"file:///tmp/first.txt",
    );
    insert_clipy_asset(
        &connection,
        "asset-3",
        "same-b",
        1,
        "public.file-url",
        b"file:///tmp/second.txt",
    );
    let mut filenames = Vec::new();
    plist::Value::Array(vec![
        plist::Value::String("/tmp/legacy one.txt".to_string()),
        plist::Value::String("/tmp/legacy two.txt".to_string()),
    ])
    .to_writer_xml(&mut filenames)
    .expect("filenames plist");
    insert_clipy_asset(
        &connection,
        "asset-4",
        "older",
        0,
        "NSFilenamesPboardType",
        &filenames,
    );
    drop(connection);

    let history = read_clipy_history(&database, 4).expect("read Clipy fixture");
    assert_eq!(
        entry_texts(&history),
        [
            "newest\r\ntext",
            "file:///tmp/first.txt\nfile:///tmp/second.txt",
            "/tmp/legacy one.txt\n/tmp/legacy two.txt",
        ]
    );
    // `updateAt` becomes the entry timestamp as Unix seconds.
    assert_eq!(
        history[0].at,
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(2))
    );
    assert!(history.iter().all(|entry| entry.app.is_none()));
    let normalized = entry_texts(&history)
        .into_iter()
        .map(|value| normalize_clipboard_output(value.as_bytes().to_vec()))
        .collect::<Result<Vec<_>, _>>()
        .expect("normalize fixture history");
    assert_eq!(normalized.len(), 3);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn clipy_decodes_one_canonical_flavor_per_entry() {
    let root = test_root("clipy-flavors");
    let database = root.join("sqlite.db");
    let connection = Connection::open(&database).expect("fixture database");
    create_clipy_fixture_schema(&connection);
    connection
        .execute(
            "INSERT INTO pasteboardHistories (id, updateAt) VALUES ('safari', 5)",
            [],
        )
        .expect("history");
    // A Safari URL copy carries text plus public.url: only the text survives,
    // so the entry still equals the live clipboard instead of two lines.
    insert_clipy_asset(
        &connection,
        "asset-text",
        "safari",
        0,
        "public.utf8-plain-text",
        b"https://example.com/note",
    );
    insert_clipy_asset(
        &connection,
        "asset-url",
        "safari",
        1,
        "public.url",
        b"https://example.com/note",
    );
    drop(connection);

    let history = read_clipy_history(&database, 1).expect("read fixture");
    assert_eq!(entry_texts(&history), ["https://example.com/note"]);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn clipy_skips_concealed_and_transient_rows_without_counting_them() {
    let root = test_root("clipy-hidden");
    let database = root.join("sqlite.db");
    let connection = Connection::open(&database).expect("fixture database");
    create_clipy_fixture_schema(&connection);
    for (id, update_at) in [
        ("visible-new", 3_i64),
        ("hidden", 2_i64),
        ("visible-old", 1_i64),
    ] {
        connection
            .execute(
                "INSERT INTO pasteboardHistories (id, updateAt) VALUES (?1, ?2)",
                (id, update_at),
            )
            .expect("history");
    }
    insert_clipy_asset(
        &connection,
        "asset-new",
        "visible-new",
        0,
        "public.utf8-plain-text",
        b"newest",
    );
    insert_clipy_asset(
        &connection,
        "asset-hidden-text",
        "hidden",
        0,
        "public.utf8-plain-text",
        b"password",
    );
    insert_clipy_asset(
        &connection,
        "asset-hidden-flag",
        "hidden",
        1,
        "org.nspasteboard.ConcealedType",
        b"",
    );
    insert_clipy_asset(
        &connection,
        "asset-old",
        "visible-old",
        0,
        "NSStringPboardType",
        b"oldest",
    );
    drop(connection);

    // The concealed row is skipped and never counted: two visible entries
    // come back for a count of two.
    let history = read_clipy_history(&database, 2).expect("read fixture");
    assert_eq!(entry_texts(&history), ["newest", "oldest"]);
    assert!(
        entry_texts(&history).iter().all(|text| *text != "password"),
        "concealed text must not leak"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn clipy_reports_binary_only_rows_as_not_text() {
    let root = test_root("clipy-not-text");
    let database = root.join("sqlite.db");
    let connection = Connection::open(&database).expect("fixture database");
    create_clipy_fixture_schema(&connection);
    connection
        .execute(
            "INSERT INTO pasteboardHistories (id, updateAt) VALUES ('image', 1)",
            [],
        )
        .expect("history");
    insert_clipy_asset(
        &connection,
        "asset",
        "image",
        0,
        "public.png",
        b"binary",
    );
    drop(connection);
    let history = read_clipy_history(&database, 1).expect("read fixture");
    assert_eq!(history.len(), 1);
    assert!(matches!(history[0].kind, EntryKind::NotText(_)));
    assert_eq!(history[0].text, None);
    match &history[0].kind {
        EntryKind::NotText(detail) => assert!(detail.contains("public.png")),
        EntryKind::Text => panic!("binary-only row must be NotText"),
    }
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn rejects_unsupported_and_unmigrated_clipy_databases() {
    let root = test_root("clipy-errors");
    let unmigrated = root.join("unmigrated.db");
    let connection = Connection::open(&unmigrated).expect("fixture");
    connection
        .execute("CREATE TABLE pasteboardHistories (id TEXT)", [])
        .expect("partial schema");
    drop(connection);
    let error = read_clipy_history(&unmigrated, 1)
        .expect_err("unmigrated database must fail");
    assert!(matches!(error, ProviderError::Unsupported(_)));
    let message = error.message();
    assert!(
        message.contains("unsupported or unmigrated")
            && message.contains("updateAt"),
        "{message}"
    );

    let missing = root.join("missing.db");
    let error = read_clipy_history(&missing, 1)
        .expect_err("missing database must fail");
    assert!(matches!(error, ProviderError::Missing(_)));
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn reads_alfred_history_newest_first_with_cocoa_epoch() {
    let root = test_root("alfred-database");
    let database = root.join("clipboard.alfdb");
    let connection = Connection::open(&database).expect("fixture database");
    create_alfred_fixture_schema(&connection);
    // `ts` counts seconds since 2001-01-01 UTC: 790_000_000 here is
    // 2026-01-12, not the 1995 date a missed offset would produce.
    insert_alfred_row(&connection, Some("first"), 790_000_000.0, "Safari", 0);
    insert_alfred_row(&connection, Some("second"), 790_000_100_i64, "Notes", 0);
    // Same-second re-copy sorts by rowid: inserted later, reads first.
    insert_alfred_row(&connection, Some("third"), 790_000_100_i64, "", 0);
    // Non-text rows are kept as NotText, never decoded.
    insert_alfred_row(&connection, None, 790_000_200.5, "Preview", 1);
    drop(connection);

    let history = read_alfred_history(&database, 10).expect("read fixture");
    assert_eq!(history.len(), 4);
    assert!(matches!(history[0].kind, EntryKind::NotText(_)));
    assert_eq!(history[0].text, None);
    assert_eq!(history[0].app.as_deref(), Some("Preview"));
    // Real-valued `ts` keeps its sub-second half second.
    let age = history[0]
        .at
        .expect("image timestamp")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after epoch");
    assert_eq!(age.as_secs(), 790_000_200 + 978_307_200);
    assert_eq!(age.subsec_nanos(), 500_000_000);

    assert_eq!(history[1].text.as_deref(), Some("third"));
    assert_eq!(history[1].app, None);
    assert_eq!(history[2].text.as_deref(), Some("second"));
    assert_eq!(history[2].app.as_deref(), Some("Notes"));
    assert_eq!(history[3].text.as_deref(), Some("first"));
    // Integer `ts` converts to the exact Unix second.
    assert_eq!(
        history[3].at,
        Some(
            std::time::UNIX_EPOCH
                + std::time::Duration::from_secs(790_000_000 + 978_307_200)
        )
    );

    // The count caps the newest-first view.
    let history = read_alfred_history(&database, 2).expect("read two");
    assert_eq!(history.len(), 2);
    assert!(matches!(history[0].kind, EntryKind::NotText(_)));
    assert_eq!(history[1].text.as_deref(), Some("third"));
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn rejects_missing_locked_and_mismatched_alfred_databases() {
    let root = test_root("alfred-errors");
    let missing = root.join("clipboard.alfdb");
    let error = read_alfred_history(&missing, 1)
        .expect_err("missing database must fail");
    assert!(matches!(error, ProviderError::Missing(_)));
    assert!(
        error.message().contains("clipboard.alfdb"),
        "{}",
        error.message()
    );

    let mismatched = root.join("mismatched.alfdb");
    let connection = Connection::open(&mismatched).expect("fixture");
    connection
        .execute("CREATE TABLE clipboard (item BLOB)", [])
        .expect("partial schema");
    drop(connection);
    let error = read_alfred_history(&mismatched, 1)
        .expect_err("mismatched schema must fail");
    assert!(matches!(error, ProviderError::Unsupported(_)));
    assert!(
        error.message().contains("unsupported Alfred"),
        "{}",
        error.message()
    );

    let locked = root.join("locked.alfdb");
    let setup = Connection::open(&locked).expect("fixture");
    create_alfred_fixture_schema(&setup);
    insert_alfred_row(&setup, Some("held"), 1.0, "Safari", 0);
    drop(setup);
    let writer = Connection::open(&locked).expect("lock holder");
    writer
        .execute_batch("BEGIN EXCLUSIVE")
        .expect("take exclusive lock");
    let error = read_alfred_history(&locked, 1)
        .expect_err("locked database must be busy");
    assert!(matches!(error, ProviderError::Busy(_)), "{error:?}");
    writer.execute_batch("ROLLBACK").expect("release lock");
    drop(writer);
    fs::remove_dir_all(root).expect("cleanup");
}

fn create_alfred_fixture_schema(connection: &Connection) {
    connection
        .execute_batch(
            "CREATE TABLE clipboard (\
               item BLOB, ts REAL, app TEXT, apppath TEXT, \
               dataType INTEGER, dataHash TEXT\
             );",
        )
        .expect("Alfred fixture schema");
}

fn insert_alfred_row(
    connection: &Connection,
    item: Option<&str>,
    ts: impl rusqlite::ToSql,
    app: &str,
    data_type: i64,
) {
    connection
        .execute(
            "INSERT INTO clipboard (item, ts, app, apppath, dataType, dataHash) \
             VALUES (?1, ?2, ?3, '', ?4, '')",
            rusqlite::params![item, ts, app, data_type],
        )
        .expect("Alfred fixture row");
}

fn entry_texts(history: &[HistoryEntry]) -> Vec<&str> {
    history
        .iter()
        .map(|entry| {
            assert!(matches!(entry.kind, EntryKind::Text));
            entry.text.as_deref().expect("text entry has text")
        })
        .collect()
}

#[test]
fn detects_structural_lines() {
    for line in [
        "- item",
        "* item",
        "+ item",
        "1. item",
        "# h",
        "> q",
        "```",
        "~~~",
        "  indented",
    ] {
        assert!(is_structural_line(line), "{line}");
    }
    for line in ["plain", "1.item", ">quote"] {
        assert!(!is_structural_line(line), "{line}");
    }
}

#[test]
fn recognizes_and_renders_flat_unordered_lists() {
    let root = Path::new("/tmp/unused-bob-clip-list-test");
    let now = test_now();
    let requested = concat!(
        "- Use `@` symbol instead of `#` for tribe prefix.\n",
        "- Support expansion of families within clan.\n",
        "- Family members must be launched sequentially.",
    );
    let output = plan(root, None, requested, now).expect("dash list").output;
    assert_eq!(output.mode, ClipMode::Lines);
    assert_eq!(
        output.lines,
        [
            "  - Use `@` symbol instead of `#` for tribe prefix.",
            "  - Support expansion of families within clan.",
            "  - Family members must be launched sequentially.",
        ]
    );

    let mixed_markers = plan(
        root,
        None,
        "*\tfirst with **bold**\n+   second with [link](target)\n- [ ] checkbox",
        now,
    )
    .expect("mixed unordered markers")
    .output;
    assert_eq!(mixed_markers.mode, ClipMode::Lines);
    assert_eq!(
        mixed_markers.lines,
        [
            "  - first with **bold**",
            "  - second with [link](target)",
            "  - [ ] checkbox",
        ]
    );

    let single = plan(root, None, "+ one item", now)
        .expect("single item")
        .output;
    assert_eq!(single.mode, ClipMode::Lines);
    assert_eq!(single.lines, ["  - one item"]);

    let headed = plan(root, Some("build_log"), "- first\n* second", now)
        .expect("headed list")
        .output;
    assert_eq!(headed.mode, ClipMode::Lines);
    assert_eq!(headed.lines, ["  - first", "  - second"]);
}

#[test]
fn flat_unordered_lists_keep_the_inline_line_boundary() {
    let root = Path::new("/tmp/unused-bob-clip-list-boundary-test");
    let ten_items = (1..=MAX_LINES)
        .map(|index| format!("- item {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let ten = plan(root, None, &ten_items, test_now())
        .expect("ten-item list")
        .output;
    assert_eq!(ten.mode, ClipMode::Lines);
    assert_eq!(ten.lines.len(), MAX_LINES);
    assert_eq!(ten.lines[0], "  - item 1");
    assert_eq!(ten.lines[MAX_LINES - 1], "  - item 10");

    let eleven_items = format!("{ten_items}\n- item 11");
    assert_eq!(
        plan(root, None, &eleven_items, test_now())
            .expect("over-limit list")
            .output
            .mode,
        ClipMode::Snippet
    );
}

#[test]
fn unsafe_or_incomplete_unordered_lists_remain_snippets() {
    let root = test_root("unsafe-lists");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    for text in [
        "- first\n- ",
        "- first\nplain prose",
        "1. first\n2. second",
        "- parent\n  - nested",
        "- wrapped item\ncontinuation",
        "- first\n\n- second",
        "- first\n> quote",
        "- first\n# heading",
        "- first\n```\n- second",
    ] {
        assert_eq!(
            plan(&vault, None, text, test_now())
                .expect("unsafe list snippet")
                .output
                .mode,
            ClipMode::Snippet,
            "{text:?}"
        );
    }
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn sanitizes_attachment_names_and_builds_slugs() {
    assert_eq!(sanitize_file_name(" .a::b[#]文.md. "), "a-b-文.md");
    assert_eq!(sanitize_file_name("..."), "attachment");
    assert_eq!(
        snippet_slug("Hello, Wonderful World!\nnext").as_deref(),
        Some("hello-wonderful-world")
    );
}

#[test]
fn renders_inline_lines_and_long_text_modes() {
    let root = Path::new("/tmp/unused-bob-clip-test");
    let now = test_now();
    let headerless_inline =
        plan(root, None, "hello", now).expect("headerless inline");
    assert_eq!(headerless_inline.output.mode, ClipMode::Inline);
    assert_eq!(headerless_inline.output.lines, ["  - hello"]);
    let single_json = serde_json::to_value(&headerless_inline.output)
        .expect("single output JSON");
    assert_eq!(single_json["status"], "read");
    assert_eq!(single_json["entries"], serde_json::json!([]));
    assert!(single_json.get("header").is_none());

    let inline = plan(root, Some("clip"), "hello", now).expect("headed inline");
    assert_eq!(inline.output.mode, ClipMode::Inline);
    assert_eq!(inline.output.lines, ["  - hello"]);

    let headerless_lines =
        plan(root, None, "one\ntwo", now).expect("headerless lines");
    assert_eq!(headerless_lines.output.mode, ClipMode::Lines);
    assert_eq!(headerless_lines.output.lines, ["  - one", "  - two"]);

    let lines = plan(root, Some("log"), "one\ntwo", now).expect("headed lines");
    assert_eq!(lines.output.mode, ClipMode::Lines);
    assert_eq!(lines.output.lines, ["  - one", "  - two"]);

    let long = "x".repeat(MAX_INLINE_CHARACTERS + 1);
    let headerless_snippet =
        plan(root, None, &long, now).expect("headerless snippet");
    assert_eq!(headerless_snippet.output.mode, ClipMode::Snippet);
    assert_eq!(
        headerless_snippet.output.lines,
        ["  - [[file/clip-20260715-131415-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx]]"]
    );

    let snippet = plan(root, Some("clip"), &long, now).expect("headed snippet");
    assert_eq!(snippet.output.mode, ClipMode::Snippet);
    assert_eq!(
        snippet.output.lines,
        ["  - [[file/clip-20260715-131415-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx]]"]
    );
    assert_eq!(
        snippet.output.snippet.as_deref(),
        Some("file/clip-20260715-131415-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx.md")
    );
}

#[test]
fn clipboard_items_that_look_like_drawers_are_escaped_after_rendering() {
    let lines = rendered_lines(
        &[
            "**API Design**".to_string(),
            "AGENDA".to_string(),
            "plain note".to_string(),
        ],
        "\t",
    );
    assert_eq!(
        lines,
        ["\t- __API Design__", "\t- AGENDA", "\t- plain note"]
    );
    for line in &lines {
        let body = line.trim_start().trim_start_matches("- ");
        assert_eq!(
            crate::native::capture_drawers::drawer_body_title(body),
            None,
            "clipboard line became a drawer: {line}"
        );
    }
}

#[test]
fn tab_indent_renders_every_clipboard_shape() {
    assert_eq!(
        rendered_lines(&["one".to_string(), "two".to_string()], "\t"),
        ["\t- one", "\t- two"]
    );
    assert_eq!(rendered_lines(&["one".to_string()], "\t"), ["\t- one"]);

    let root = test_root("tab-indent-shapes");
    let vault = root.join("vault");
    let attachment = root.join("image.png");
    fs::create_dir_all(&vault).expect("vault");
    fs::write(&attachment, b"image").expect("attachment");
    let attachment_plan = super::plan(
        &vault,
        attachment.to_str().expect("UTF-8 attachment path"),
        test_now(),
        "\t",
    )
    .expect("tab-indented attachment");
    assert_eq!(attachment_plan.output.lines, ["\t- ![[img/image.png|400]]"]);

    let snippet_plan =
        super::plan(&vault, "# Structured\n\nbody", test_now(), "\t")
            .expect("tab-indented snippet");
    assert_eq!(
        snippet_plan.output.lines,
        ["\t- [[file/clip-20260715-131415-structured]]"]
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn percent_decodes_file_uris() {
    assert_eq!(
        percent_decode("/tmp/hello%20world.md").expect("decode"),
        "/tmp/hello world.md"
    );
    assert!(percent_decode("/tmp/%xx").is_err());
}

#[test]
fn classifies_angle_wrapped_paths_and_file_uris() {
    let root = test_root("wrapped-paths");
    let source = root.join("Mixed Case image.png");
    fs::write(&source, b"image").expect("source");

    let absolute = format!("<{}>", source.display());
    assert_eq!(
        classify_path_candidate(&absolute).expect("wrapped absolute path"),
        PathState::File(source.clone())
    );

    let uri = format!("file://{}", source.display()).replace(' ', "%20");
    assert_eq!(
        classify_path_candidate(&format!("<{uri}>")).expect("wrapped file URI"),
        PathState::File(source.clone())
    );

    assert_eq!(
        classify_path_candidate(&format!("\"{}\"", source.display()))
            .expect("quoted path"),
        PathState::File(source.clone())
    );
    assert_eq!(
        classify_path_candidate(source.to_str().expect("UTF-8 path"))
            .expect("unwrapped path"),
        PathState::File(source)
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn classifies_paths_structured_text_and_attachment_limits() {
    let root = test_root("classify");
    let vault = root.join("vault");
    let source = root.join("hello world.png");
    fs::create_dir_all(&vault).expect("vault");
    fs::write(&source, b"image").expect("source");

    let uri = format!("file://{}", source.display()).replace(' ', "%20");
    let attachment = plan(&vault, Some("photo"), &uri, test_now())
        .expect("file URI attachment");
    assert_eq!(attachment.output.mode, ClipMode::Attachments);
    assert_eq!(
        attachment.output.lines,
        ["  - ![[img/hello world.png|400]]"]
    );
    let quoted = plan(
        &vault,
        Some("clip"),
        &format!("\"{}\"", source.display()),
        test_now(),
    )
    .expect("quoted attachment");
    assert_eq!(quoted.output.mode, ClipMode::Attachments);

    let document = root.join("document.pdf");
    fs::write(&document, b"document").expect("document source");
    let multiple = plan(
        &vault,
        Some("clip"),
        &format!("{}\n{}", source.display(), document.display()),
        test_now(),
    )
    .expect("multiple attachments");
    assert_eq!(
        multiple.output.lines,
        [
            "  - ![[img/hello world.png|400]]",
            "  - [[file/document.pdf]]",
        ]
    );

    let headerless_attachment =
        plan(&vault, None, &uri, test_now()).expect("headerless attachment");
    assert_eq!(
        headerless_attachment.output.lines,
        ["  - ![[img/hello world.png|400]]"]
    );
    let headerless_multiple = plan(
        &vault,
        None,
        &format!("{}\n{}", source.display(), document.display()),
        test_now(),
    )
    .expect("headerless multiple attachments");
    assert_eq!(
        headerless_multiple.output.lines,
        [
            "  - ![[img/hello world.png|400]]",
            "  - [[file/document.pdf]]",
        ]
    );

    let directory = plan(
        &vault,
        Some("clip"),
        root.to_str().expect("utf8 root"),
        test_now(),
    )
    .expect("directories fall through");
    assert_eq!(directory.output.mode, ClipMode::Inline);

    for text in ["one\n\ntwo", " one\ntwo"] {
        assert_eq!(
            plan(&vault, Some("clip"), text, test_now())
                .expect("snippet")
                .output
                .mode,
            ClipMode::Snippet,
            "{text:?}"
        );
    }

    let missing = root.join("missing.txt");
    let error = plan(
        &vault,
        Some("clip"),
        missing.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect_err("missing attachment");
    assert!(error.contains("does not exist"), "{error}");

    let mut attachment_paths = Vec::new();
    for index in 0..=MAX_ATTACHMENT_COUNT {
        let path = root.join(format!("attachment-{index}.txt"));
        fs::write(&path, index.to_string()).expect("attachment source");
        attachment_paths.push(path.display().to_string());
    }
    let error = plan(
        &vault,
        Some("clip"),
        &attachment_paths.join("\n"),
        test_now(),
    )
    .expect_err("too many attachments");
    assert!(error.contains("11 attachments"), "{error}");

    let plain_lines = (0..=MAX_LINES)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        plan(&vault, Some("clip"), &plain_lines, test_now())
            .expect("long multiline snippet")
            .output
            .mode,
        ClipMode::Snippet
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn missing_path_lines_refuse_only_when_the_clipboard_is_a_path_list() {
    let root = test_root("missing-path-text");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");

    let diagnostic = "/Users/x/Foo.swift:12:3: error: missing argument";
    assert_eq!(
        plan(&vault, Some("clip"), diagnostic, test_now())
            .expect("compiler diagnostic is text")
            .output
            .mode,
        ClipMode::Inline
    );
    assert_eq!(
        plan(&vault, Some("clip"), "/sase_plan fix the thing", test_now())
            .expect("slash command is text")
            .output
            .mode,
        ClipMode::Inline
    );

    let traceback = format!(
        "error: recipe `install` failed on line 42 with exit code 1\n  ✕ build failed after 2:26 · exit 1\n    {}\n    2876 |            return true\n    …",
        root.join("CapturePanelController.swift:2878:39: error: missing argument")
            .display()
    );
    assert_eq!(
        plan(&vault, Some("clip"), &traceback, test_now())
            .expect("traceback is text")
            .output
            .mode,
        ClipMode::Snippet
    );

    let missing = root.join("missing.png");
    let mixed = format!("Build log at\n{}", missing.display());
    assert_eq!(
        plan(&vault, Some("clip"), &mixed, test_now())
            .expect("mixed clipboard is text")
            .output
            .mode,
        ClipMode::Lines
    );

    let spaced_missing = root.join("missing dir/shot.png");
    for text in [
        format!("\"{}\"", spaced_missing.display()),
        format!("file://{}", spaced_missing.display()).replace(' ', "%20"),
    ] {
        let error = plan(&vault, Some("clip"), &text, test_now())
            .expect_err("explicit missing path token");
        assert!(error.contains("does not exist"), "{error}");
    }

    let existing = root.join("existing.png");
    fs::write(&existing, b"image").expect("existing attachment");
    let path_list = format!("{}\n{}", existing.display(), missing.display());
    let error = plan(&vault, Some("clip"), &path_list, test_now())
        .expect_err("missing item in path list");
    assert!(error.contains("does not exist"), "{error}");

    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn saves_reuses_and_hash_suffixes_attachments_atomically() {
    let root = test_root("save");
    let vault = root.join("vault");
    let first_dir = root.join("first");
    let second_dir = root.join("second");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&first_dir).expect("first dir");
    fs::create_dir_all(&second_dir).expect("second dir");
    let first = first_dir.join("report:final.txt");
    let second = second_dir.join("report:final.txt");
    fs::write(&first, b"one").expect("first source");
    fs::write(&second, b"two").expect("second source");

    let initial = plan(
        &vault,
        Some("clip"),
        first.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("initial plan");
    assert_eq!(initial.output.attachments[0].saved, "file/report-final.txt");
    let created = initial.save().expect("save attachment");
    assert_eq!(created.len(), 1);

    let reused = plan(
        &vault,
        Some("clip"),
        first.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("reuse plan");
    assert!(reused.output.attachments[0].reused);
    assert!(reused.save().expect("reuse").is_empty());

    let differing = plan(
        &vault,
        Some("clip"),
        second.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("hash plan");
    let expected_hash = &sha256_hex(b"two")[..8];
    assert_eq!(
        differing.output.attachments[0].saved,
        format!("file/report-final-{expected_hash}.txt")
    );
    differing.save().expect("save hashed attachment");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn snippet_names_use_deterministic_collision_counters() {
    let root = test_root("snippet");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let text = "# Structured title\nbody";
    let first = plan(&vault, Some("clip"), text, test_now()).expect("first");
    assert_eq!(
        first.output.snippet.as_deref(),
        Some("file/clip-20260715-131415-structured-title.md")
    );
    first.save().expect("save first");
    let second = plan(&vault, Some("clip"), text, test_now()).expect("second");
    assert_eq!(
        second.output.snippet.as_deref(),
        Some("file/clip-20260715-131415-structured-title-2.md")
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn aggregate_planner_flattens_entries_and_reuses_duplicate_snippets() {
    let root = test_root("aggregate");
    let vault = root.join("vault");
    let first_dir = root.join("first");
    let second_dir = root.join("second");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&first_dir).expect("first dir");
    fs::create_dir_all(&second_dir).expect("second dir");
    let first = first_dir.join("report.txt");
    let second = second_dir.join("report.txt");
    fs::write(&first, b"same").expect("first source");
    fs::write(&second, b"different").expect("second source");
    let snippet = "# Heading\n\nbody".to_string();
    let clipboards = vec![
        "inline".to_string(),
        "line one\nline two".to_string(),
        first.display().to_string(),
        second.display().to_string(),
        first.display().to_string(),
        snippet.clone(),
        snippet,
    ];
    let plan =
        plan_history(&vault, &clipboards, test_now()).expect("aggregate");

    assert_eq!(plan.output.mode, ClipMode::History);
    assert_eq!(plan.output.entries.len(), clipboards.len());
    assert_eq!(plan.output.lines[0], "  - inline");
    assert_eq!(&plan.output.lines[1..3], ["  - line one", "  - line two"]);
    assert!(plan
        .output
        .lines
        .iter()
        .all(|line| !line.contains("**CLIP:**")));
    let expected_hash = &sha256_hex(b"different")[..8];
    assert_eq!(
        plan.output
            .attachments
            .iter()
            .map(|attachment| attachment.saved.as_str())
            .collect::<Vec<_>>(),
        [
            "file/report.txt",
            &format!("file/report-{expected_hash}.txt"),
            "file/report.txt",
        ]
    );
    assert_eq!(
        plan.output.entries[5].snippet.as_deref(),
        Some("file/clip-20260715-131415-heading.md")
    );
    assert_eq!(
        plan.output.entries[6].snippet.as_deref(),
        Some("file/clip-20260715-131415-heading.md")
    );
    assert_eq!(plan.files.len(), 3, "unique files only");
    assert_eq!(plan.output.file_confirmations().len(), 3);
    let aggregate_json =
        serde_json::to_value(&plan.output).expect("aggregate JSON");
    assert_eq!(aggregate_json["mode"], "history");
    assert_eq!(aggregate_json["entries"].as_array().unwrap().len(), 7);
    assert_eq!(aggregate_json["attachments"].as_array().unwrap().len(), 3);
    assert!(aggregate_json.get("snippet").is_none(), "{aggregate_json}");
    let created = plan.save().expect("save aggregate");
    assert_eq!(created.len(), 3);
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn aggregate_save_cleans_up_files_after_a_later_failure() {
    let root = test_root("aggregate-cleanup");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    fs::write(vault.join("file"), b"blocks snippet directory")
        .expect("blocking file");
    let image = root.join("image.png");
    fs::write(&image, b"image").expect("image source");
    let clipboards = vec![
        image.display().to_string(),
        "# Structured\n\ncontent".to_string(),
    ];
    let plan = plan_history(&vault, &clipboards, test_now()).expect("plan");
    let error = plan.save().expect_err("second save must fail");
    assert!(error.contains("removed clipboard files"), "{error}");
    assert!(!vault.join("img/image.png").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn plural_plans_with_shared_reservations_reuse_destinations() {
    let root = test_root("plural-reuse");
    let vault = root.join("vault");
    let source_dir = root.join("sources");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&source_dir).expect("source dir");
    let source = source_dir.join("report.txt");
    fs::write(&source, b"same bytes").expect("source");
    let now = test_now();

    let mut reservations = ClipReservations::default();
    let first = super::plan_with_reservations(
        &vault,
        &source.display().to_string(),
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("first attachment");
    let second = super::plan_with_reservations(
        &vault,
        &source.display().to_string(),
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("second attachment");
    assert_eq!(
        first.output.attachments[0].saved, "file/report.txt",
        "first attachment destination"
    );
    assert_eq!(
        second.output.attachments[0].saved, first.output.attachments[0].saved,
        "shared attachment reserves one vault path"
    );
    assert_eq!(first.files.len(), 1, "first plan owns the file");
    assert!(
        second.files.is_empty(),
        "reused plan carries no new file: {:?}",
        second.files.len()
    );

    let text = "# Shared heading\n\nbody text here";
    let third = super::plan_with_reservations(
        &vault,
        text,
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("first snippet");
    let fourth = super::plan_with_reservations(
        &vault,
        text,
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("second snippet");
    assert_eq!(
        third.output.snippet.as_deref(),
        Some("file/clip-20260715-131415-shared-heading.md"),
        "snippet destination"
    );
    assert_eq!(
        fourth.output.snippet, third.output.snippet,
        "shared snippet reserves one vault path"
    );
    assert!(
        fourth.files.is_empty(),
        "reused snippet carries no new file"
    );

    let created = ClipPlan::save_all_refs([&first, &second, &third, &fourth])
        .expect("plural save");
    assert_eq!(created.len(), 2, "one attachment plus one snippet");
    assert!(vault.join("file/report.txt").exists());
    assert!(vault
        .join("file/clip-20260715-131415-shared-heading.md")
        .exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn plural_save_rolls_back_earlier_files_and_keeps_reused() {
    let root = test_root("plural-rollback");
    let vault = root.join("vault");
    let source_dir = root.join("sources");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&source_dir).expect("source dir");

    // Pre-existing reused destination plus an unrelated external file.
    let reused_source = source_dir.join("keep.png");
    fs::write(&reused_source, b"kept bytes").expect("reused source");
    fs::create_dir_all(vault.join("img")).expect("img dir");
    fs::write(vault.join("img/keep.png"), b"kept bytes")
        .expect("pre-existing reused file");
    let external = vault.join("notes.md");
    fs::write(&external, b"external edit\n").expect("external file");

    // The snippet directory is blocked so the last plan fails at install.
    fs::write(vault.join("file"), b"blocks snippet directory")
        .expect("blocking file");

    let new_source = source_dir.join("fresh.png");
    fs::write(&new_source, b"fresh bytes").expect("new source");
    let now = test_now();
    let mut reservations = ClipReservations::default();
    let reused = super::plan_with_reservations(
        &vault,
        &reused_source.display().to_string(),
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("reused plan");
    assert!(
        reused.output.attachments[0].reused,
        "pre-existing destination is reused"
    );
    let first = super::plan_with_reservations(
        &vault,
        &new_source.display().to_string(),
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("new plan");
    let shared = super::plan_with_reservations(
        &vault,
        &new_source.display().to_string(),
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("shared plan");
    assert_eq!(
        shared.output.attachments[0].saved, first.output.attachments[0].saved,
        "two plans share one attachment path"
    );
    assert!(shared.files.is_empty(), "shared plan carries no new file");
    let failing = super::plan_with_reservations(
        &vault,
        "# Structured\n\ncontent",
        now,
        "  ",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("failing snippet plans before save");

    let error = ClipPlan::save_all_refs([&reused, &first, &shared, &failing])
        .expect_err("later save must fail");
    assert!(error.contains("removed clipboard files"), "{error}");
    assert!(
        !vault.join("img/fresh.png").exists(),
        "earlier created file is rolled back"
    );
    assert_eq!(
        fs::read(vault.join("img/keep.png")).expect("reused file"),
        b"kept bytes",
        "pre-existing reused file is retained"
    );
    assert_eq!(
        fs::read(&external).expect("external file"),
        b"external edit\n",
        "unrelated external edit is retained"
    );
    assert!(
        !vault
            .join("file/clip-20260715-131415-structured.md")
            .exists()
            || vault.join("file").is_file(),
        "failed snippet leaves no artifact"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn aggregate_planner_does_not_alias_snippets_and_attachments() {
    let root = test_root("aggregate-cross-kind");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let text = "# Heading\n\nbody";
    let attachment = root.join("clip-20260715-131415-heading.md");
    fs::write(&attachment, format!("{text}\n")).expect("attachment source");
    let plan = plan_history(
        &vault,
        &[text.to_string(), attachment.display().to_string()],
        test_now(),
    )
    .expect("cross-kind aggregate");
    let hash = sha256_hex(format!("{text}\n").as_bytes());
    assert_eq!(
        plan.output.entries[0].snippet.as_deref(),
        Some("file/clip-20260715-131415-heading.md")
    );
    assert_eq!(
        plan.output.entries[1].attachments[0].saved,
        format!("file/clip-20260715-131415-heading-{}.md", &hash[..8])
    );
    assert_eq!(plan.files.len(), 2);
    fs::remove_dir_all(root).expect("cleanup");
}

fn create_clipy_fixture_schema(connection: &Connection) {
    connection
        .execute_batch(
            "CREATE TABLE pasteboardHistories (\
               id TEXT PRIMARY KEY NOT NULL, updateAt INTEGER NOT NULL\
             );\
             CREATE TABLE pasteboardHistoryAssets (\
               id TEXT PRIMARY KEY NOT NULL,\
               pasteboardHistoryID TEXT NOT NULL,\
               \"index\" INTEGER NOT NULL,\
               pasteboardType TEXT NOT NULL, data BLOB NOT NULL\
             );",
        )
        .expect("Clipy fixture schema");
}

fn insert_clipy_asset(
    connection: &Connection,
    id: &str,
    history_id: &str,
    index: i64,
    pasteboard_type: &str,
    data: &[u8],
) {
    connection
        .execute(
            "INSERT INTO pasteboardHistoryAssets \
             (id, pasteboardHistoryID, \"index\", pasteboardType, data) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (id, history_id, index, pasteboard_type, data),
        )
        .expect("Clipy fixture asset");
}

#[test]
fn video_clipboard_paths_embed_from_vid_at_400px() {
    use super::AttachmentKind;

    let root = test_root("video-basic");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let clip = root.join("20261116_155943.mp4");
    fs::write(&clip, b"fake-video-bytes").expect("video source");

    let planned = super::plan(
        &vault,
        clip.to_str().expect("utf8 path"),
        test_now(),
        "\t",
    )
    .expect("video plan");
    assert_eq!(planned.output.mode, ClipMode::Attachments);
    assert_eq!(
        planned.output.lines,
        ["\t- ![[vid/20261116_155943.mp4|400]]"]
    );
    let attachment = &planned.output.attachments[0];
    assert_eq!(attachment.kind, AttachmentKind::Video);
    assert_eq!(attachment.saved, "vid/20261116_155943.mp4");
    assert_eq!(attachment.size_bytes, 16);
    assert_eq!(attachment.kind.as_str(), "video");
    assert_eq!(
        super::attachment_reference(attachment),
        "![[vid/20261116_155943.mp4|400]]"
    );
    assert_eq!(
        planned.output.file_confirmations(),
        vec![("vid/20261116_155943.mp4".to_string(), false, Some(16))],
    );
    let json = serde_json::to_value(&planned.output).expect("video JSON");
    assert_eq!(json["attachments"][0]["kind"], "video");
    assert_eq!(json["attachments"][0]["saved"], "vid/20261116_155943.mp4");
    assert_eq!(json["attachments"][0]["size_bytes"], 16);
    assert!(json["attachments"][0].get("sha256").is_none());

    planned.save().expect("save video");
    assert!(vault.join("vid/20261116_155943.mp4").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn video_paths_accept_wrappers_cases_and_unicode_names() {
    use super::AttachmentKind;

    let root = test_root("video-wrappers");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");

    let upper = root.join("CLIP.MP4");
    fs::write(&upper, b"upper").expect("upper source");
    let planned = plan(
        &vault,
        Some("clip"),
        upper.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("uppercase video");
    assert_eq!(planned.output.attachments[0].kind, AttachmentKind::Video);
    assert_eq!(planned.output.attachments[0].saved, "vid/CLIP.MP4");

    let unicode = root.join("café clip (1).mov");
    fs::write(&unicode, b"unicode").expect("unicode source");
    let quoted = plan(
        &vault,
        Some("clip"),
        &format!("\"{}\"", unicode.display()),
        test_now(),
    )
    .expect("quoted unicode video");
    assert_eq!(quoted.output.lines, ["  - ![[vid/café clip (1).mov|400]]"]);

    let angle = plan(
        &vault,
        Some("clip"),
        &format!("<{}>", unicode.display()),
        test_now(),
    )
    .expect("angle-wrapped video");
    assert_eq!(angle.output.attachments[0].kind, AttachmentKind::Video);

    let uri = format!("file://{}", upper.display()).replace(' ', "%20");
    let via_uri =
        plan(&vault, Some("clip"), &uri, test_now()).expect("file URI video");
    assert_eq!(via_uri.output.attachments[0].saved, "vid/CLIP.MP4");

    let spaced = root.join("my clip.mp4");
    fs::write(&spaced, b"spaced").expect("spaced source");
    let spaced_uri = format!("file://{}", spaced.display()).replace(' ', "%20");
    let via_escaped = plan(&vault, Some("clip"), &spaced_uri, test_now())
        .expect("percent-escaped video");
    assert_eq!(via_escaped.output.attachments[0].saved, "vid/my clip.mp4");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn video_catalog_covers_expected_extensions_only() {
    use super::AttachmentKind;

    let root = test_root("video-catalog");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");

    for extension in ["mov", "webm", "mkv"] {
        let source = root.join(format!("clip.{extension}"));
        fs::write(&source, b"video").expect("video source");
        let planned = plan(
            &vault,
            Some("clip"),
            source.to_str().expect("utf8 path"),
            test_now(),
        )
        .expect("video extension plans");
        assert_eq!(
            planned.output.attachments[0].kind,
            AttachmentKind::Video,
            "{extension}"
        );
        assert_eq!(
            planned.output.attachments[0].saved,
            format!("vid/clip.{extension}")
        );
        assert_eq!(
            planned.output.lines,
            [format!("  - ![[vid/clip.{extension}|400]]")]
        );
    }

    for extension in ["m4v", "avi", "ogv"] {
        let source = root.join(format!("clip.{extension}"));
        fs::write(&source, b"not a player").expect("file source");
        let planned = plan(
            &vault,
            Some("clip"),
            source.to_str().expect("utf8 path"),
            test_now(),
        )
        .expect("file extension plans");
        assert_eq!(
            planned.output.attachments[0].kind,
            AttachmentKind::File,
            "{extension}"
        );
        assert_eq!(
            planned.output.lines,
            [format!("  - [[file/clip.{extension}]]")]
        );
    }
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn mixed_image_video_and_file_clipboard_keeps_all_kinds_in_order() {
    use super::AttachmentKind;

    let root = test_root("video-mixed");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let image = root.join("shot.png");
    let video = root.join("clip.mp4");
    let document = root.join("notes.pdf");
    fs::write(&image, b"image").expect("image source");
    fs::write(&video, b"video").expect("video source");
    fs::write(&document, b"document").expect("document source");

    let planned = plan(
        &vault,
        Some("clip"),
        &format!(
            "{}\n{}\n{}",
            image.display(),
            video.display(),
            document.display()
        ),
        test_now(),
    )
    .expect("mixed attachments");
    assert_eq!(planned.output.mode, ClipMode::Attachments);
    assert_eq!(
        planned
            .output
            .attachments
            .iter()
            .map(|attachment| attachment.kind.clone())
            .collect::<Vec<_>>(),
        [
            AttachmentKind::Image,
            AttachmentKind::Video,
            AttachmentKind::File,
        ]
    );
    assert_eq!(
        planned.output.lines,
        [
            "  - ![[img/shot.png|400]]",
            "  - ![[vid/clip.mp4|400]]",
            "  - [[file/notes.pdf]]",
        ]
    );
    assert_eq!(
        planned
            .output
            .attachments
            .iter()
            .map(|attachment| attachment.size_bytes)
            .collect::<Vec<_>>(),
        [5, 5, 8]
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn counted_history_carries_a_video_entry() {
    use super::AttachmentKind;

    let root = test_root("video-history");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let video = root.join("clip.mp4");
    fs::write(&video, b"video").expect("video source");
    let planned = plan_history(
        &vault,
        &[
            "hello".to_string(),
            video.display().to_string(),
            "one\ntwo".to_string(),
        ],
        test_now(),
    )
    .expect("history with video");
    assert_eq!(planned.output.mode, ClipMode::History);
    assert_eq!(planned.output.attachments.len(), 1);
    assert_eq!(planned.output.attachments[0].kind, AttachmentKind::Video);
    assert_eq!(
        planned.output.lines,
        [
            "  - hello",
            "  - ![[vid/clip.mp4|400]]",
            "  - one",
            "  - two",
        ]
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn vid_copies_reuse_identical_files_and_suffix_clashes() {
    let root = test_root("video-reuse");
    let vault = root.join("vault");
    let first_dir = root.join("first");
    let second_dir = root.join("second");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&first_dir).expect("first dir");
    fs::create_dir_all(&second_dir).expect("second dir");
    let first = first_dir.join("clip.mp4");
    let second = second_dir.join("clip.mp4");
    fs::write(&first, b"one").expect("first source");
    fs::write(&second, b"two").expect("second source");

    let initial = plan(
        &vault,
        Some("clip"),
        first.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("initial video plan");
    assert_eq!(initial.output.attachments[0].saved, "vid/clip.mp4");
    initial.save().expect("save video");

    let reused = plan(
        &vault,
        Some("clip"),
        first.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("reuse plan");
    assert!(reused.output.attachments[0].reused);
    assert!(reused.save().expect("reuse saves nothing").is_empty());

    let differing = plan(
        &vault,
        Some("clip"),
        second.to_str().expect("utf8 path"),
        test_now(),
    )
    .expect("clash plan");
    let expected_hash = &sha256_hex(b"two")[..8];
    assert_eq!(
        differing.output.attachments[0].saved,
        format!("vid/clip-{expected_hash}.mp4")
    );
    differing.save().expect("save hashed video");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn attachment_plans_keep_only_a_path_and_dry_run_creates_nothing() {
    let root = test_root("streamed-plan");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let source = root.join("image.png");
    fs::write(&source, b"source bytes for bounded streaming")
        .expect("attachment source");

    let planned = plan(&vault, None, &source.display().to_string(), test_now())
        .expect("streaming plan");
    assert!(matches!(
        &planned.files[0].source,
        PlannedFileSource::Path(path) if path == &source
    ));
    assert_eq!(planned.files[0].size, 34);
    assert!(!vault.join("img/image.png").exists());
    assert!(!vault.join("img").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn source_change_after_planning_aborts_and_leaves_no_attachment() {
    let root = test_root("streamed-source-change");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let source = root.join("image.png");
    fs::write(&source, b"planned source bytes").expect("source");
    let planned = plan(&vault, None, &source.display().to_string(), test_now())
        .expect("streaming plan");
    fs::write(&source, b"mutated source bytes").expect("mutate source");

    let error = planned.save().expect_err("changed source must abort");
    assert!(error.contains("clipboard attachment changed after planning"));
    assert!(!vault.join("img/image.png").exists());
    assert_eq!(
        fs::read_dir(vault.join("img")).map_or(0, |entries| entries.count()),
        0,
        "failed streamed saves leave no temporary or destination files"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn reused_attachment_source_is_still_validated_after_planning() {
    let root = test_root("reused-source-change");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let source = root.join("image.png");
    fs::write(&source, b"planned bytes").expect("source");
    plan(&vault, None, &source.display().to_string(), test_now())
        .expect("initial plan")
        .save()
        .expect("initial save");

    let reused = plan(&vault, None, &source.display().to_string(), test_now())
        .expect("reuse plan");
    assert!(reused.output.attachments[0].reused);
    fs::write(&source, b"mutated bytes").expect("mutate source");
    let error = reused.save().expect_err("changed reused source must abort");
    assert!(error.contains("clipboard attachment changed after planning"));
    assert_eq!(
        fs::read(vault.join("img/image.png"))
            .expect("reused copy stays intact"),
        b"planned bytes"
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn deduped_secondary_source_is_validated_before_any_copy() {
    let root = test_root("deduped-secondary-source-change");
    let vault = root.join("vault");
    let first_dir = root.join("first");
    let second_dir = root.join("second");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&first_dir).expect("first dir");
    fs::create_dir_all(&second_dir).expect("second dir");
    let first = first_dir.join("image.png");
    let second = second_dir.join("image.png");
    fs::write(&first, b"same bytes").expect("first source");
    fs::write(&second, b"same bytes").expect("second source");
    let planned = plan(
        &vault,
        None,
        &format!("{}\n{}", first.display(), second.display()),
        test_now(),
    )
    .expect("deduplicated plan");
    assert_eq!(planned.files.len(), 1);
    fs::write(&second, b"new bytes!").expect("mutate secondary source");

    let error = planned.save().expect_err("changed secondary source aborts");
    assert!(error.contains("clipboard attachment changed after planning"));
    assert!(!vault.join("img/image.png").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn fanout_plan_validates_a_deduped_source_from_a_later_item() {
    let root = test_root("fanout-secondary-source-change");
    let vault = root.join("vault");
    let first_dir = root.join("first");
    let second_dir = root.join("second");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&first_dir).expect("first dir");
    fs::create_dir_all(&second_dir).expect("second dir");
    let first = first_dir.join("image.png");
    let second = second_dir.join("image.png");
    fs::write(&first, b"same bytes").expect("first source");
    fs::write(&second, b"same bytes").expect("second source");

    let mut reservations = ClipReservations::default();
    let first_plan = super::plan_with_reservations(
        &vault,
        &first.display().to_string(),
        test_now(),
        "",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("first fanout plan");
    let second_plan = super::plan_with_reservations(
        &vault,
        &second.display().to_string(),
        test_now(),
        "",
        super::ClipRowStyle::ParentLine,
        false,
        &mut reservations,
    )
    .expect("second fanout plan");
    assert_eq!(first_plan.files.len(), 1);
    assert!(second_plan.files.is_empty());
    fs::write(&second, b"new bytes!").expect("mutate secondary source");

    let error = second_plan
        .save()
        .expect_err("later fanout source change must abort");
    assert!(error.contains("clipboard attachment changed after planning"));
    assert!(!vault.join("img/image.png").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn attachment_size_limits_refuse_before_hashing_and_warn_below_limit() {
    let root = test_root("attachment-size-limits");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let too_large = root.join("large.mp4");
    fs::File::create(&too_large)
        .expect("sparse source")
        .set_len(95)
        .expect("sparse size");
    let limits = AttachmentLimits {
        warning_bytes: 50,
        limit_bytes: 95,
    };
    let error = super::plan_with_limits(
        &vault,
        &too_large.display().to_string(),
        test_now(),
        "",
        limits,
    )
    .expect_err("limit-sized source must be refused");
    assert_eq!(error.capture_code(), Some("attachment_too_large"));
    assert!(error.to_string().contains("95 B or more"));
    assert!(!vault.join("vid/large.mp4").exists());

    let warning_source = root.join("warning.png");
    fs::write(&warning_source, [7u8; 64]).expect("warning source");
    let planned = super::plan_with_limits(
        &vault,
        &warning_source.display().to_string(),
        test_now(),
        "",
        limits,
    )
    .expect("warning size stays importable");
    assert_eq!(planned.warnings.len(), 1);
    assert_eq!(planned.warnings[0].code, "attachment_large");
    assert!(planned.warnings[0].message.contains("warns at 50 B"));
    planned.save().expect("save warned attachment");
    assert!(vault.join("img/warning.png").exists());
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn gitignored_attachments_refuse_and_reincluded_paths_pass() {
    let root = test_root("attachment-gitignore");
    let vault = root.join("vault");
    let home = root.join("home");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&home).expect("isolated home");
    let status = Command::new("git")
        .arg("-C")
        .arg(&vault)
        .args(["init", "--quiet"])
        .env("HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git init");
    assert!(status.success());
    fs::write(vault.join(".gitignore"), "*\n!*/\n!*.png\n").expect("gitignore");

    let ignored = root.join("IMG_0042.heic");
    let allowed = root.join("photo.png");
    fs::write(&ignored, b"heic").expect("ignored source");
    fs::write(&allowed, b"png").expect("allowed source");
    let _env = TestEnvGuard::set(&[
        ("HOME", Some(home.as_os_str())),
        ("GIT_CONFIG_NOSYSTEM", Some(OsStr::new("1"))),
    ]);

    let error =
        super::plan_explicit_paths(&vault, &[ignored.display().to_string()])
            .expect_err("ignored destination must refuse");
    assert_eq!(error.code, "not_synced");
    assert!(error.message.contains("img/IMG_0042.heic"));
    assert!(error.message.contains(".gitignore"));

    let allowed_plan =
        super::plan_explicit_paths(&vault, &[allowed.display().to_string()])
            .expect("re-included png should pass");
    assert_eq!(allowed_plan.output.attachments[0].saved, "img/photo.png");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn ignored_guard_skips_non_git_vaults_and_missing_git() {
    let root = test_root("attachment-no-git");
    let vault = root.join("vault");
    let home = root.join("home");
    let empty_path = root.join("no-bin");
    fs::create_dir_all(&vault).expect("vault");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&empty_path).expect("empty PATH");
    fs::write(vault.join(".gitignore"), "*\n").expect("gitignore");
    let source = root.join("photo.png");
    fs::write(&source, b"bytes").expect("source");

    // No `.git` entry means the ignore guard is intentionally skipped.
    super::plan_explicit_paths(&vault, &[source.display().to_string()])
        .expect("non-git vault");

    // A git metadata entry with no executable `git` also fails open.
    fs::create_dir(vault.join(".git")).expect("git marker");
    let _env = TestEnvGuard::set(&[
        ("HOME", Some(home.as_os_str())),
        ("GIT_CONFIG_NOSYSTEM", Some(OsStr::new("1"))),
        ("PATH", Some(empty_path.as_os_str())),
    ]);
    super::plan_explicit_paths(&vault, &[source.display().to_string()])
        .expect("missing git fails open");
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn a_file_clip_fences_text_and_shares_only_identical_bytes() {
    let root = test_root("as-file");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let mut reservations = ClipReservations::default();
    let mut plan = |text: &str, as_file: bool| {
        super::plan_with_reservations(
            &vault,
            text,
            test_now(),
            "",
            super::ClipRowStyle::NewAnchor,
            as_file,
            &mut reservations,
        )
        .expect("plan clip")
        .output
    };
    // The text a plain `%c` would save verbatim, and its fenced twin.
    let text = "# Title\n\n``` inline `````";
    let verbatim = plan(text, false);
    let fenced = plan(text, true);
    let repeated = plan(text, true);
    // Bytes decide: a plain note already holding the fence is that file.
    let same_bytes = plan(&format!("``````\n{text}\n``````"), false);
    assert_eq!(verbatim.mode, ClipMode::Snippet);
    assert_eq!(fenced.mode, ClipMode::Snippet);
    assert_ne!(verbatim.snippet, fenced.snippet);
    assert_eq!(repeated, fenced);
    assert_eq!(same_bytes.snippet, fenced.snippet);
    assert_ne!(same_bytes.snippet_preview, fenced.snippet_preview);
    assert_eq!(verbatim.snippet_preview, fenced.snippet_preview);
    assert_eq!(
        reservations
            .files
            .files
            .iter()
            .map(|file| match &file.source {
                PlannedFileSource::Inline(bytes) =>
                    String::from_utf8(bytes.clone()).expect("UTF-8 snippet"),
                PlannedFileSource::Path(path) => panic!("{}", path.display()),
            })
            .collect::<Vec<_>>(),
        [format!("{text}\n"), format!("``````\n{text}\n``````\n")]
    );
    let _ = fs::remove_dir_all(root);
}
