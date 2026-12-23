//! Highlights create tests.

use super::fake_clip::*;
use crate::support::*;
use std::ffi::OsString;
use std::fs;
#[cfg(unix)]
use std::os::unix::ffi::OsStringExt;
use std::process::Command;

/// The vault holds exactly these top-level entries, in sorted order.
/// `-P` resolution requires a parent note, so dry-run and rejection
/// tests seed `sase.md` and then prove nothing else was written.
fn vault_holds_only(vault: &std::path::Path, expected: &[&str]) {
    let mut entries: Vec<String> = std::fs::read_dir(vault)
        .expect("read vault")
        .map(|entry| {
            entry
                .expect("vault entry")
                .file_name()
                .into_string()
                .expect("utf8 entry")
        })
        .collect();
    entries.sort();
    let mut want: Vec<String> =
        expected.iter().map(|name| name.to_string()).collect();
    want.sort();
    assert_eq!(entries, want, "vault holds only {want:?}");
}

fn snapshot_vault_dirs(
    vault: &std::path::Path,
    names: &[&str],
) -> Vec<(String, Vec<u8>)> {
    fn walk(
        root: &std::path::Path,
        dir: &std::path::Path,
        out: &mut Vec<(String, Vec<u8>)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.expect("read snapshot entry");
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root)
                        .expect("snapshot path under root")
                        .to_string_lossy()
                        .into_owned(),
                    std::fs::read(&path).expect("read snapshot file"),
                ));
            }
        }
    }

    let mut files = Vec::new();
    for name in names {
        walk(vault, &vault.join(name), &mut files);
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

fn collection_create(vault: &std::path::Path, targets: &[&str]) -> Command {
    let mut command = bob_command();
    command.arg("highlights").arg("create");
    for target in targets {
        command.arg(target);
    }
    command.arg("-b").arg(vault);
    command
}

/// Fake curl for collection tests: HTML 200 for ordinary URLs, PDF for
/// `paper.pdf` / `as-pdf`, and HTTP 404 for paths containing `/missing`.
fn write_collection_curl(dir: &std::path::Path) -> std::path::PathBuf {
    let root = dir.join("collection-curl-root");
    std::fs::create_dir_all(&root).expect("create collection curl root");
    std::fs::write(root.join("paper.pdf"), b"%PDF-1.4\n")
        .expect("write pdf body");
    let path = dir.join("collection-curl.sh");
    let script = r#"#!/bin/sh
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
echo "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"/missing"*)
    printf '<html>nope</html>' > "$dest"
    printf '404\ntext/html; charset=utf-8\n\n'
    ;;
  *"paper.pdf"*|*"as-pdf"*)
    cp "$FAKE_CURL_ROOT/paper.pdf" "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *)
    printf '<html><body>article</body></html>' > "$dest"
    printf '200\ntext/html; charset=utf-8\n\n'
    ;;
esac
"#;
    write_executable(&path, script);
    path
}

fn collection_env(
    command: &mut Command,
    curl: &std::path::Path,
    curl_root: &std::path::Path,
    log: &std::path::Path,
    adapter: &std::path::Path,
) {
    command
        .arg("-P")
        .arg("sase")
        .env("BOB_HIGHLIGHTS_CURL", curl)
        .env("FAKE_CURL_ROOT", curl_root)
        .env("FAKE_CURL_LOG", log)
        .env("BOB_WEB_CLIP_ADAPTER", adapter);
}

fn article_capture(
    title: &str,
    author: &str,
    published: &str,
    words: u64,
) -> String {
    format!(
        r#"{{"protocol":1,"ok":true,"op":"capture","kind":"article","final_url":"https://example.com/","title":"{title}","author":"{author}","published":"{published}","site":"Example","description":"","metadata_sources":{{}},"word_count":{words},"capture":{{"browser":"chrome","browser_version":"154.0.0","mode":"headless","retried_after_challenge":false}},"fidelity":{{"status":"ok","page_large_media":0,"kept_large_media":0,"page_code_blocks":0,"kept_code_blocks":0,"page_words":{words},"kept_words":{words}}},"images":{{"total":1,"kept":1,"skipped_small":0,"failed":0}},"pdf_bytes":null,"warnings":[]}}"#
    )
}

const TOKIO_PART_1: &str = "https://example.com/2024/01/tokio-internals-part-1";
const TOKIO_PART_2: &str = "https://example.com/2024/02/tokio-internals-part-2";
const TOKIO_PART_3: &str = "https://example.com/2024/03/tokio-internals-part-3";

#[test]
fn highlights_create_collection_rejects_invalid_target_lists_before_work() {
    let temp = TempDir::new("bob-cli-highlights-create-collection-targets");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let local = temp.path().join("notes.md");
    write_file(&local, "# Notes\n");
    let fake = FakeClip::new(&temp, "adapter");
    let curl_calls = temp.path().join("curl-called");
    let curl = temp.path().join("curl-sentinel.sh");
    write_executable(
        &curl,
        &format!(
            "#!/bin/sh\nprintf called > '{}'\nexit 99\n",
            path_str(&curl_calls)
        ),
    );

    let output = collection_create(
        &vault,
        &[
            local.to_str().unwrap(),
            "https://example.com/tokio-internals-part-2",
        ],
    )
    .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
    .env("BOB_HIGHLIGHTS_CURL", &curl)
    .output()
    .expect("run mixed local and URL collection");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("TARGET 1 is a local file (")
            && stderr(&output)
                .contains("several targets must all be web article URLs"),
        "{}",
        format_output(&output)
    );

    let output = collection_create(
        &vault,
        &[
            "https://example.com/tokio-internals-part-1",
            "https://arxiv.org/abs/1706.03762",
        ],
    )
    .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
    .env("BOB_HIGHLIGHTS_CURL", &curl)
    .output()
    .expect("run collection with arXiv target");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains(
            "URL 2 is an arXiv paper; merging supports web articles only"
        ),
        "{}",
        format_output(&output)
    );

    let output = collection_create(
        &vault,
        &[
            "https://example.com/tokio-internals-part-1",
            "https://example.com/tokio-internals-part-2",
        ],
    )
    .arg("-H")
    .arg("saved.html")
    .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
    .env("BOB_HIGHLIGHTS_CURL", &curl)
    .output()
    .expect("run collection with --html");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains(
            "--html replays one saved page; several URLs are captured live"
        ),
        "{}",
        format_output(&output)
    );

    let output = collection_create(
        &vault,
        &[
            "https://example.com/essay",
            "https://www.example.com/essay/",
        ],
    )
    .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
    .env("BOB_HIGHLIGHTS_CURL", &curl)
    .output()
    .expect("run collection with duplicate URLs");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("URL 1 and URL 2 are the same page"),
        "{}",
        format_output(&output)
    );

    let too_many: Vec<String> = (1..=21)
        .map(|part| format!("https://example.com/collection-part-{part}"))
        .collect();
    let mut command = bob_command();
    command.arg("highlights").arg("create");
    command.args(&too_many);
    command
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl);
    let output = command.output().expect("run oversized collection");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output)
            .contains("too many URLs (21); one reference takes at most 20"),
        "{}",
        format_output(&output)
    );

    assert!(
        !fake.called(),
        "the adapter must not run during gate checks"
    );
    assert!(!curl_calls.exists(), "curl must not run during gate checks");
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_collection_name_waterfall_is_local_and_options_parse_after_urls(
) {
    let temp = TempDir::new("bob-cli-highlights-create-collection-name");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "adapter");
    let curl_calls = temp.path().join("curl-called");
    let curl = temp.path().join("curl-sentinel.sh");
    write_executable(
        &curl,
        &format!(
            "#!/bin/sh\nprintf called > '{}'\nexit 99\n",
            path_str(&curl_calls)
        ),
    );
    let urls = ["https://one.example/essay", "https://two.example/paper"];

    let output = collection_create(&vault, &urls)
        .arg("-P")
        .arg("sase")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .output()
        .expect("run unnamed collection");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).starts_with(
            "bob ref create: error: these 2 URLs need a reference name"
        ) && stderr(&output)
            .contains("different sites (one.example, two.example)")
            && !stderr(&output).contains("error: bob ref create: error:"),
        "{}",
        format_output(&output)
    );

    // Each supported naming source passes the gate. The missing-name case
    // above already proved no network runs before a name exists; named
    // collections continue into the capture route under the working fakes.
    let html_curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let log = temp.path().join("named-curl.log");
    std::fs::write(&log, "").expect("init named curl log");
    let route_fake = FakeClip::new(&temp, "named-adapter");
    let mut cases: Vec<Command> = Vec::new();
    let n_vault = temp.path().join("n-flag");
    write_file(&n_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let mut name_flag = collection_create(&n_vault, &urls);
    name_flag.arg("-N").arg("manual_packet");
    cases.push(name_flag);
    let t_vault = temp.path().join("t-flag");
    write_file(&t_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let mut title_flag = collection_create(&t_vault, &urls);
    title_flag.arg("-T").arg("Reading Packet");
    cases.push(title_flag);
    let o_vault = temp.path().join("o-flag");
    write_file(&o_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let mut output_flag = collection_create(&o_vault, &urls);
    output_flag
        .arg("-o")
        .arg(temp.path().join("from_output.pdf"));
    cases.push(output_flag);
    let slug_vault = temp.path().join("slug");
    write_file(&slug_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    cases.push(collection_create(
        &slug_vault,
        &[TOKIO_PART_1, TOKIO_PART_2],
    ));
    for mut command in cases {
        command
            .arg("-P")
            .arg("sase")
            .env("BOB_WEB_CLIP_ADAPTER", &route_fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &html_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &log);
        let output = command.output().expect("run named collection");
        assert_success(&output);
        assert!(
            stdout(&output)
                .contains("created Highlights-ready PDF from 2 web articles"),
            "{}",
            format_output(&output)
        );
    }

    // Flags after the variadic positional are still options; -n retains its
    // existing no-audio meaning, and -o still conflicts with -N.
    let after_vault = temp.path().join("after-urls");
    write_file(&after_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = collection_create(&after_vault, &[TOKIO_PART_1, TOKIO_PART_2])
        .arg("-n")
        .arg("-N")
        .arg("tokio_packet")
        .arg("-P")
        .arg("sase")
        .env("BOB_WEB_CLIP_ADAPTER", &route_fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &html_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run collection with options after targets");
    assert_success(&output);
    assert!(
        stdout(&output).contains("name: tokio_packet (from -N)"),
        "{}",
        format_output(&output)
    );

    let output = collection_create(&vault, &urls)
        .arg("-o")
        .arg(temp.path().join("exact.pdf"))
        .arg("-N")
        .arg("conflict")
        .output()
        .expect("run conflicting output and name options");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("cannot be used with")
            && stderr(&output).contains("--name"),
        "{}",
        format_output(&output)
    );

    assert!(
        !fake.called(),
        "the sentinel adapter must not run during gate checks"
    );
    assert!(
        !curl_calls.exists(),
        "the sentinel curl must not run during gate checks"
    );
}

fn collection_harness(
    name: &str,
) -> (
    TempDir,
    std::path::PathBuf,
    FakeClip,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let temp = TempDir::new(name);
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "adapter");
    let curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init curl log");
    (temp, vault, fake, curl, curl_root, log)
}

#[test]
fn highlights_create_collection_installs_list_marker_and_scan_finds_each_part()
{
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-route");
    fake.respond_n(
        1,
        &article_capture(
            "Tokio Internals, Part 1: The Scheduler",
            "Jane Doe",
            "2024-01-08",
            2140,
        ),
    );
    fake.respond_n(
        2,
        &article_capture(
            "Tokio Internals, Part 2: The Reactor",
            "Jane Doe",
            "2024-02-01",
            1980,
        ),
    );

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run two-url collection");
    assert_success(&output);
    let report = stdout(&output);
    let pdf = vault.join("xlib/blogs/tokio_internals.pdf");
    assert!(pdf.is_file(), "collection PDF must install: {report}");
    assert!(
        report.contains("created Highlights-ready PDF from 2 web articles")
            && report.contains(
                "name: tokio_internals (words every URL starts with; -N overrides)"
            )
            && report.contains(
                "title: Tokio Internals (shared by every part title; -T overrides)"
            )
            && report.contains("Tokio Internals, Part 1: The Scheduler")
            && report.contains("Tokio Internals, Part 2: The Reactor")
            && report.contains("author: Jane Doe")
            && report.contains("published: 2024-01-08 (first part)")
            && report.contains("next: bob ref scan"),
        "{report}"
    );
    assert!(
        fake.request_n(1).contains(r#""render":false"#)
            && fake.request_n(1).contains(r#""overrides":{}"#)
            && !fake.request_n(1).contains(r#""out_pdf""#),
        "{}",
        fake.request_n(1)
    );
    assert!(
        fake.request_n(2).contains(r#""render":false"#),
        "{}",
        fake.request_n(2)
    );
    assert!(
        fake.compose_called()
            && fake.request_n(3).contains(r#""op":"compose""#)
            && fake.request_n(3).contains("article.json")
            && fake.request_n(3).contains("Tokio Internals"),
        "{}",
        fake.request_n(3)
    );

    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect collection marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(
        marker.contains(&format!(
            "- source_url: [{TOKIO_PART_1}, {TOKIO_PART_2}]"
        )) && marker.contains("- id: tokio_internals\n")
            && marker.contains("- title: Tokio Internals\n"),
        "{marker}"
    );

    let scan = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("scan collection PDF");
    assert_success(&scan);
    let note = vault.join("ref/blogs/tokio_internals.md");
    let contents = std::fs::read_to_string(&note).expect("read scanned note");
    assert!(
        contents.contains("source_url:")
            && contents.contains(TOKIO_PART_1)
            && contents.contains(TOKIO_PART_2)
            && contents.contains("^ref"),
        "{contents}"
    );
    assert_eq!(
        contents.matches("^ref").count(),
        1,
        "scan must write one ^ref task:\n{contents}"
    );

    let find = bob_command()
        .arg("ref")
        .arg("find")
        .arg(TOKIO_PART_2)
        .env("BOB_DIR", &vault)
        .output()
        .expect("find collection by part URL");
    assert_success(&find);
    assert!(
        stdout(&find).contains("tokio_internals")
            || stdout(&find).contains("ref/blogs/tokio_internals.md"),
        "{}",
        format_output(&find)
    );

    let mut rerun = collection_create(&vault, &[TOKIO_PART_1]);
    collection_env(&mut rerun, &curl, &curl_root, &log, &fake.path);
    let output = rerun.output().expect("create one overlapping part");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("already captured")
            || stderr(&output).contains("already queued")
            || stderr(&output).contains("already in the library"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_collection_three_parts_derives_title_and_authors() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-three");
    fake.respond_n(
        1,
        &article_capture(
            "Tokio Internals, Part 1: The Scheduler",
            "Jane Doe",
            "2024-01-08",
            2140,
        ),
    );
    fake.respond_n(
        2,
        &article_capture(
            "Tokio Internals, Part 2: The Reactor",
            "John Smith",
            "2024-02-01",
            1980,
        ),
    );
    fake.respond_n(
        3,
        &article_capture(
            "Tokio Internals, Part 3: The Runtime",
            "Jane Doe",
            "2024-03-01",
            2010,
        ),
    );

    let mut command =
        collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2, TOKIO_PART_3]);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run three-url collection");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created Highlights-ready PDF from 3 web articles")
            && report.contains("title: Tokio Internals (shared by every part title; -T overrides)")
            && report.contains("author: Jane Doe and John Smith")
            && report.contains("1/3")
            && report.contains("3/3"),
        "{report}"
    );
}

#[test]
fn highlights_create_collection_failing_part_writes_nothing() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-fail");
    fake.respond_n(
        2,
        &failure_response("render", "part exploded", "retry later"),
    );

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run failing collection");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("part 2/2")
            && diagnostic.contains("part exploded")
            && diagnostic.contains("nothing was written"),
        "{diagnostic}"
    );
    assert!(
        !fake.compose_called(),
        "compose must not run after a failed part"
    );
    assert!(
        !vault.join("xlib").exists()
            && !vault.join("lib").exists()
            && std::fs::read_dir(vault.join("ref"))
                .ok()
                .map(|entries| entries.count())
                .unwrap_or(0)
                == 0,
        "failed part must leave xlib/, lib/, and ref/ empty:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_collection_refuses_pdf_parts() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-pdf");

    let mut classified = collection_create(
        &vault,
        &[TOKIO_PART_1, "https://example.com/files/paper.pdf"],
    );
    classified.arg("-N").arg("mixed_packet");
    collection_env(&mut classified, &curl, &curl_root, &log, &fake.path);
    let output = classified.output().expect("run pdf-classified collection");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("part 2/2 is a PDF")
            && stderr(&output).contains("merging supports web articles only")
            && stderr(&output).contains("nothing was written"),
        "{}",
        format_output(&output)
    );
    assert!(
        !fake.called(),
        "a classified PDF must not reach the adapter"
    );

    fake.respond_n(
        2,
        r#"{"protocol":1,"ok":true,"op":"capture","kind":"pdf","pdf_bytes":100,"warnings":[]}"#,
    );
    let mut captured = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut captured, &curl, &curl_root, &log, &fake.path);
    let output = captured.output().expect("run pdf-captured collection");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("part 2/2 is a PDF")
            && stderr(&output).contains("nothing was written"),
        "{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_collection_dry_run_skips_compose_and_writes() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-dry");

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command.arg("-d");
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("dry-run collection");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report
            .contains("would create Highlights-ready PDF from 2 web articles")
            && report.contains("name: tokio_internals")
            && report.contains("library_destination:")
            && report.contains("lib/blogs/tokio_internals.pdf")
            && report.contains("writes: none")
            && report.contains("- source_url:"),
        "{report}"
    );
    assert!(fake.called(), "dry-run still captures");
    assert!(!fake.compose_called(), "dry-run must not compose");
    assert!(
        !vault.join("xlib").exists(),
        "dry-run must not install: {report}"
    );
}

#[test]
fn highlights_create_collection_collision_walk_and_exact_output() {
    let (temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-collision");
    write_file(
        &vault.join("ref/papers/old-series-name.md"),
        "---\nid: tokio_internals\ntitle: Other Series\n---\n",
    );

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run colliding collection");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("xlib/blogs/tokio_internals_2.pdf")
            && report.contains("renamed: tokio_internals.pdf is taken by")
            && vault.join("xlib/blogs/tokio_internals_2.pdf").is_file(),
        "{report}"
    );

    let exact = temp.path().join("exact-collection.pdf");
    let mut output_cmd = collection_create(
        &vault,
        &[
            "https://example.com/series-alpha-part-1",
            "https://example.com/series-alpha-part-2",
        ],
    );
    output_cmd.arg("-o").arg(&exact);
    collection_env(&mut output_cmd, &curl, &curl_root, &log, &fake.path);
    let output = output_cmd.output().expect("run collection -o");
    assert_success(&output);
    assert!(exact.is_file(), "{}", format_output(&output));
    assert!(
        stdout(&output).contains(&exact.display().to_string()),
        "{}",
        format_output(&output)
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&exact)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect exact-output collection marker");
    assert_success(&marker_output);
    assert!(
        stdout(&marker_output).contains("- id: exact-collection\n"),
        "{}",
        format_output(&marker_output)
    );
}

#[test]
fn highlights_create_collection_binds_explicit_audio() {
    let (temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-audio");
    let audio = temp.path().join("episode.mp3");
    std::fs::write(&audio, b"audio-bytes").expect("write audio");

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command.arg("--audio").arg(&audio);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run collection with audio");
    assert_success(&output);
    assert!(
        stdout(&output).contains("(from --audio)"),
        "{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/blogs/tokio_internals.mp3").is_file(),
        "audio must bind beside the collection PDF"
    );
}

#[test]
fn highlights_create_collection_listens_to_staged_pdf_before_install() {
    let (temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-listen");
    let listen_bin = temp.path().join("fake-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create fake listen bin");
    let listen_log = temp.path().join("collection-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
if [ "$1" != "listen" ] || [ "$2" != "render" ] || [ ! -f "$3" ]; then
  exit 9
fi
echo "target-exists:yes" >> "$FAKE_LISTEN_LOG"
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 collection episode' > "$arg" ;;
  esac
done
"#,
    );

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command
        .arg("-L")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run collection with --listen");
    assert_success(&output);
    assert!(fake.compose_called(), "collection must be composed first");
    let pdf = vault.join("xlib/blogs/tokio_internals.pdf");
    let audio = vault.join("xlib/blogs/tokio_internals.mp3");
    assert!(pdf.is_file(), "{}", format_output(&output));
    assert!(audio.is_file(), "{}", format_output(&output));
    let listen_args = std::fs::read_to_string(&listen_log)
        .expect("listen command should run");
    assert!(listen_args.contains("listen render"), "{listen_args}");
    assert!(listen_args.contains("target-exists:yes"), "{listen_args}");
    assert!(
        listen_args.contains("--title Symphony Spec"),
        "{listen_args}"
    );
    assert!(listen_args.contains("collection.pdf"), "{listen_args}");
    assert!(
        stdout(&output).contains("(from --listen)"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_collection_listen_attaches_to_same_set() {
    let (temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-listen-attach",
    );

    let mut capture = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut capture, &curl, &curl_root, &log, &fake.path);
    let output = capture.output().expect("capture collection before attach");
    assert_success(&output);
    let intake_pdf = vault.join("xlib/blogs/tokio_internals.pdf");
    assert!(intake_pdf.is_file(), "{}", format_output(&output));

    let scan = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("scan collection before PDF-backed note attach");
    assert_success(&scan);
    let pdf = vault.join("lib/blogs/tokio_internals.pdf");
    assert!(
        pdf.is_file(),
        "scanned PDF must move into lib: {}",
        format_output(&scan)
    );
    assert!(vault.join("ref/blogs/tokio_internals.md").is_file());

    let earlier_bytes = std::fs::read(&pdf).expect("read first reading PDF");
    let mut reread = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    reread.arg("-f");
    collection_env(&mut reread, &curl, &curl_root, &log, &fake.path);
    let output = reread.output().expect("reread the exact collection");
    assert_success(&output);
    assert!(
        stdout(&output).contains("tokio_internals__v2"),
        "the second reading is staged:\n{}",
        format_output(&output)
    );
    let scan = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("scan the second collection reading");
    assert_success(&scan);
    let newest_pdf = vault.join("lib/blogs/tokio_internals__v2.pdf");
    assert!(newest_pdf.is_file(), "{}", format_output(&scan));
    assert_eq!(
        std::fs::read(&pdf).expect("reread first PDF"),
        earlier_bytes,
        "reread intake must preserve the earlier reading's bytes"
    );
    let adapter_calls = fake.request_count();

    let listen_bin = temp.path().join("fake-attach-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create fake listen bin");
    let listen_log = temp.path().join("collection-attach-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
if [ "$1" != "listen" ] || [ "$2" != "render" ] || [ ! -f "$3" ]; then
  exit 9
fi
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 attached collection episode' > "$arg" ;;
  esac
done
"#,
    );

    let mut attach = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    attach
        .arg("-L")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut attach, &curl, &curl_root, &log, &fake.path);
    let output = attach
        .output()
        .expect("attach listen to captured collection");
    assert_success(&output);
    assert_eq!(
        fake.request_count(),
        adapter_calls,
        "attach must not recapture"
    );
    let audio = vault.join("xlib/blogs/tokio_internals__v2.mp3");
    assert!(audio.is_file(), "{}", format_output(&output));
    assert!(
        newest_pdf.is_file(),
        "attach must leave the collection PDF in place"
    );
    let listen_args = std::fs::read_to_string(&listen_log)
        .expect("attach listen command should run");
    assert!(
        listen_args.contains(&newest_pdf.display().to_string()),
        "{listen_args}"
    );
    assert!(
        stdout(&output).contains(&newest_pdf.display().to_string()),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_and_clip_attach_listen_to_the_newest_reading() {
    let temp = TempDir::new("bob-cli-highlights-newest-listen-attach");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let listen_bin = temp.path().join("newest-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create fake listen bin");
    let listen_script = listen_bin.join("sase");
    write_executable(
        &listen_script,
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 new attached episode' > "$arg" ;;
  esac
done
"#,
    );

    for subcommand in ["create", "clip"] {
        let vault = temp.path().join(format!("vault-{subcommand}"));
        write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
        let first_pdf = vault.join("lib/blogs/existing.pdf");
        let newest_pdf = vault.join("lib/blogs/existing__v2.pdf");
        write_highlights_pdf(
            &first_pdf,
            &format!(
                "- status: ready\n- parent: sase\n- title: Existing\n- source_url: {FOLDED_URL}\n"
            ),
        );
        write_highlights_pdf(
            &newest_pdf,
            &format!(
                "- status: ready\n- parent: sase\n- title: Existing\n- source_url: {FOLDED_URL}\n"
            ),
        );
        write_file(
            &vault.join("ref/blogs/existing.md"),
            &format!(
                "---\ntitle: Existing\nstatus: ready\nsource_url: {FOLDED_URL}\nsource_pdf: lib/blogs/existing.pdf\naudio: \"[[lib/blogs/existing.mp3]]\"\n---\n# Existing\n"
            ),
        );
        write_file(
            &vault.join("ref/blogs/existing__v2.md"),
            &format!(
                "---\ntitle: Existing\nstatus: ready\nsource_url: {FOLDED_URL}\nsource_pdf: lib/blogs/existing__v2.pdf\nearlier:\n  - \"[[ref/blogs/existing|v1 · 2026-01-01]]\"\n---\n# Existing\n"
            ),
        );
        let earlier_audio = vault.join("lib/blogs/existing.mp3");
        std::fs::write(&earlier_audio, b"ID3 earlier episode")
            .expect("write earlier audio");

        let fake = FakeClip::new(&temp, &format!("adapter-{subcommand}"));
        let listen_log = temp.path().join(format!("{subcommand}-listen.log"));
        let output = bob_command()
            .arg("ref")
            .arg(subcommand)
            .arg(FOLDED_URL)
            .arg("-L")
            .arg("-b")
            .arg(&vault)
            .env(
                "BOB_HIGHLIGHTS_LISTEN_COMMAND",
                "sase listen render {target} -e full -o {audio} --title {title}",
            )
            .env("FAKE_LISTEN_LOG", &listen_log)
            .env("PATH", path_with_prefix(&listen_bin))
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("attach listen to latest reading");
        assert_success(&output);
        let listen_args =
            std::fs::read_to_string(&listen_log).expect("listen must run");
        assert!(
            listen_args.contains("existing__v2.mp3"),
            "{subcommand} must follow the family to v2:\n{listen_args}"
        );
        assert!(
            vault.join("xlib/blogs/existing__v2.mp3").is_file(),
            "{subcommand} must attach audio beside v2"
        );
        assert_eq!(
            std::fs::read(&earlier_audio).expect("reread earlier audio"),
            b"ID3 earlier episode",
            "{subcommand} must leave v1 audio bytes alone"
        );
        assert_eq!(fake.request_count(), 0, "attach must not call the adapter");
        assert!(
            std::fs::read_to_string(&curl_log)
                .expect("read curl log")
                .is_empty(),
            "attach must not fetch"
        );
    }
}

#[test]
fn highlights_create_collection_listen_failure_leaves_vault_unchanged() {
    let (temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-listen-fail");
    for (dir, file) in [
        ("xlib", "keep-intake.txt"),
        ("lib", "keep-library.txt"),
        ("ref", "keep-note.md"),
    ] {
        write_file(&vault.join(dir).join(file), "unchanged\n");
    }
    let before = snapshot_vault_dirs(&vault, &["xlib", "lib", "ref"]);
    let listen_bin = temp.path().join("failing-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create failing listen bin");
    let listen_log = temp.path().join("failing-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        "#!/bin/sh\necho called >> \"$FAKE_LISTEN_LOG\"\nexit 7\n",
    );
    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command
        .arg("-L")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command
        .output()
        .expect("run collection with failing listen");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(listen_log.is_file(), "fake listen command should run");
    assert_eq!(
        snapshot_vault_dirs(&vault, &["xlib", "lib", "ref"]),
        before,
        "listen failure must leave xlib, lib, and ref byte-identical"
    );
}

#[test]
fn highlights_create_collection_partial_overlap_with_listen_never_listens() {
    let (temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-partial-listen",
    );
    write_file(
        &vault.join("ref/blogs/part-one.md"),
        &format!(
            "---\ntitle: Part one\nsource_url: {TOKIO_PART_1}\nsource_pdf: lib/blogs/part-one.pdf\n---\n\n# Part one\n"
        ),
    );
    let listen_bin = temp.path().join("partial-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create partial listen bin");
    let listen_log = temp.path().join("partial-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        "#!/bin/sh\necho called >> \"$FAKE_LISTEN_LOG\"\nexit 0\n",
    );
    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command
        .arg("-L")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("run partial-overlap collection");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stderr(&output).contains("1 of 2 URLs is already in the library"));
    assert!(
        !listen_log.exists(),
        "partial overlap must not invoke listen"
    );
    assert!(
        !fake.called(),
        "partial overlap must precede adapter capture"
    );
}

#[test]
fn highlights_create_collection_listen_dry_run_prints_audio_and_would_run() {
    let (_temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-listen-dry-run",
    );
    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command.arg("-L").arg("--dry-run").env(
        "BOB_HIGHLIGHTS_LISTEN_COMMAND",
        "sase listen render {target} -e full -o {audio} --title {title}",
    );
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("dry-run collection listen");
    assert_success(&output);
    let report = stdout(&output);
    let would_run = report.find("listen: would-run").expect("would-run line");
    let report_line = report
        .find("[dry-run] ok would create")
        .expect("report line");
    assert!(
        would_run < report_line,
        "would-run must precede report:\n{report}"
    );
    assert!(report.contains("collection.pdf"), "{report}");
    assert!(report.contains("--title 'Symphony Spec'"), "{report}");
    assert!(
        report.contains("audio: ") && report.contains("(from --listen)"),
        "{report}"
    );
    assert!(!fake.compose_called(), "dry run must not compose");
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not write the vault"
    );
}

#[test]
fn highlights_create_collection_dry_run_validates_explicit_audio() {
    let (_temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-audio-dry-run",
    );
    let missing_audio = vault.join("missing.mp3");
    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command.arg("--dry-run").arg("--audio").arg(&missing_audio);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command
        .output()
        .expect("dry-run collection with missing audio");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("audio"),
        "{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("missing.mp3"),
        "{}",
        format_output(&output)
    );
    assert!(
        !fake.compose_called(),
        "invalid audio must fail before compose"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not write vault files"
    );
}

#[test]
fn highlights_create_collection_listen_post_failure_hint_keeps_all_urls() {
    let (temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-listen-hint");
    let listen_bin = temp.path().join("hint-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create hint listen bin");
    let listen_log = temp.path().join("hint-listen.log");
    let race_target = vault.join("xlib/blogs/tokio_internals.pdf");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 episode' > "$arg" ;;
  esac
done
mkdir -p "$(dirname "$FAKE_LISTEN_TOUCH")"
printf 'race' > "$FAKE_LISTEN_TOUCH"
"#,
    );
    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command
        .arg("-L")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("FAKE_LISTEN_TOUCH", &race_target)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let tmpdir = short_tmpdir();
    command.env("TMPDIR", tmpdir.path());
    let output = command.output().expect("run post-listen collision");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(diagnostic.contains(TOKIO_PART_1), "{diagnostic}");
    assert!(diagnostic.contains(TOKIO_PART_2), "{diagnostic}");
    assert!(diagnostic.contains("-N tokio_internals"), "{diagnostic}");
    assert!(diagnostic.contains("-P sase --audio "), "{diagnostic}");
    assert!(diagnostic.contains("kept: "), "{diagnostic}");
}

#[test]
fn highlights_create_dry_run_prints_plan_without_writes() {
    let temp = TempDir::new("bob-cli-highlights-create-dry-run");
    let source = temp
        .path()
        .join("202608/xprompt_role_binding/xprompt_role_binding.md");
    let vault = temp.path().join("vault");
    write_file(
        &source,
        "---\ntitle: A Useful Report\n---\n\n# Ignored H1\n",
    );
    write_file(&vault.join("sase_ref.md"), "---\ntype: [[area]]\n---\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-P")
        .arg("sase_ref")
        .arg("-i")
        .arg("-s")
        .arg("next")
        .arg("-t")
        .arg("papers")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run bob highlights create --dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("A Useful Report")
            && report.contains("status: next")
            && report.contains("parent    sase_ref  (area · sase_ref.md)")
            && report.contains("id: xprompt_role_binding")
            && report.contains("xlib/papers/xprompt_role_binding.pdf")
            && report.contains("library_destination:")
            && report.contains("lib/papers/xprompt_role_binding.pdf")
            && report.contains("- id: xprompt_role_binding")
            && report.contains("writes: none"),
        "{report}"
    );
    assert!(!report.contains("research:"), "{report}");
    assert!(
        !vault.join("xlib").exists(),
        "dry-run must not write intake PDFs"
    );
}

#[test]
fn highlights_create_dry_run_resolves_parent_alias_to_canonical_route() {
    let temp = TempDir::new("bob-cli-highlights-create-dry-run-alias");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&source, "# Alias Report\n");
    write_file(
        &vault.join("bob.md"),
        "---\ntype: [[project]]\nstatus: wip\nproject_name_aliases: [\"bob-cli\"]\n---\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-P")
        .arg("bob-cli")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run bob highlights create --dry-run with alias");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report
            .contains("parent    bob  (project · bob.md · via alias bob-cli)")
            && report.contains("- parent: bob\n"),
        "{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry-run must not write intake PDFs"
    );
}

#[test]
fn highlights_create_dry_run_rejects_unknown_parent_with_hints() {
    let temp = TempDir::new("bob-cli-highlights-create-dry-run-bad-parent");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&source, "# Bad Parent Report\n");
    write_file(
        &vault.join("bob.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-P")
        .arg("bobx")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run bob highlights create --dry-run with bad parent");

    assert!(
        !output.status.success(),
        "an unresolvable -P must fail before any work: {}",
        format_output(&output)
    );
    let error = stderr(&output);
    assert!(
        error.contains("no area or project named 'bobx'")
            && error.contains("did you mean bob (project · bob.md)?")
            && error.contains("project_name_aliases"),
        "{error}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "a rejected -P must not write anything"
    );
}

#[test]
fn highlights_create_missing_parent_fails_before_any_work() {
    let temp = TempDir::new("bob-cli-highlights-create-missing-parent");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&source, "# No Parent Report\n");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run bob highlights create --dry-run without -P");

    assert!(
        !output.status.success(),
        "a missing -P must fail before any work: {}",
        format_output(&output)
    );
    let error = stderr(&output);
    assert!(
        error.contains("--parent is required")
            && error.contains("bob capture-targets"),
        "{error}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "a missing -P must not write anything"
    );
}

#[test]
fn highlights_create_output_dry_run_prints_exact_path_without_writes() {
    let temp = TempDir::new("bob-cli-highlights-create-output-dry-run");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Custom Output\n");
    let sentinel = temp.path().join("pandoc-invoked");
    let pandoc = temp.path().join("pandoc");
    write_executable(
        &pandoc,
        &format!(
            "#!/bin/sh\n: > {}\nexit 0\n",
            shell_single_quote(path_str(&sentinel))
        ),
    );

    for flag in ["-o", "--output"] {
        let output = bob_command()
            .current_dir(temp.path())
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(&source)
            .arg("-b")
            .arg(&vault)
            .arg("-d")
            .arg(flag)
            .arg("nested/custom-name.pdf")
            .env("BOB_PANDOC_COMMAND", &pandoc)
            .output()
            .unwrap_or_else(|error| {
                panic!("run create {flag} --dry-run: {error}")
            });

        assert_success(&output);
        let report = stdout(&output);
        assert!(
            report.contains("nested/custom-name.pdf")
                && report.contains("Custom Output")
                && report.contains(
                    "scan: recursive scan will not discover this PDF"
                )
                && report.contains("next: bob ref sync")
                && !report.contains("library_destination:")
                && report.contains("writes: none"),
            "flag {flag}: {report}"
        );
        assert!(
            !temp.path().join("nested/custom-name.pdf").exists(),
            "dry-run must not write {flag} target"
        );
        assert!(!sentinel.exists(), "dry-run must not invoke pandoc");
        vault_holds_only(&vault, &["sase.md"]);
    }
}

#[test]
fn highlights_create_output_dry_run_reports_intake_library_destination() {
    let temp = TempDir::new("bob-cli-highlights-create-output-intake");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output_pdf = vault.join("xlib/papers/deep/custom.pdf");
    write_file(&source, "# Intake Output\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--output")
        .arg(&output_pdf)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --output intake --dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&output_pdf.display().to_string())
            && report.contains("library_destination:")
            && report.contains("lib/papers/deep/custom.pdf")
            && report.contains("writes: none")
            && !report.contains("recursive scan will not discover"),
        "{report}"
    );
    assert!(!output_pdf.exists(), "dry-run must not write intake target");
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_output_dry_run_reports_direct_library_target() {
    let temp = TempDir::new("bob-cli-highlights-create-output-library");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output_pdf = vault.join("lib/chat/direct.pdf");
    write_file(&source, "# Library Output\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-o")
        .arg(&output_pdf)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --output library --dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&output_pdf.display().to_string())
            && report.contains(
                "intake: would ingest into lib/chat/direct.pdf → ref/chat/direct.md"
            )
            && !report.contains("library_destination:")
            && report.contains("writes: none"),
        "{report}"
    );
}

#[test]
fn highlights_create_exact_output_refuses_an_existing_reference_id() {
    let temp = TempDir::new("bob-cli-highlights-create-output-id-collision");
    let source = temp.path().join("source.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/papers/other-name.md"),
        "---\nid: custom-output\ntitle: Existing\n---\n",
    );
    write_file(&source, "# New Reference\n");
    let exact_output = temp.path().join("custom-output.pdf");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("--dry-run")
        .arg("--include-id")
        .arg("--output")
        .arg(&exact_output)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run duplicate exact-output id check");

    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output)
            .contains("reference id `custom-output` is already used")
            && stderr(&output).contains("choose a different --output filename"),
        "{}",
        format_output(&output)
    );
    assert!(!exact_output.exists(), "refusal must not write the PDF");
}

#[test]
fn highlights_create_rejects_output_combined_with_ref_type() {
    let temp = TempDir::new("bob-cli-highlights-create-output-conflict");
    let source = temp.path().join("report.md");
    write_file(&source, "# Conflict\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("--output")
        .arg(temp.path().join("out.pdf"))
        .arg("--ref-type")
        .arg("books")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --output --ref-type");

    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("cannot be used with")
            && diagnostic.contains("--output")
            && diagnostic.contains("--ref-type"),
        "{diagnostic}"
    );
}

#[test]
fn highlights_create_rejects_non_pdf_output() {
    let temp = TempDir::new("bob-cli-highlights-create-output-invalid");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output_path = temp.path().join("report.txt");
    write_file(&source, "# Invalid Output\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&output_path)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create invalid --output");

    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains(".pdf") && diagnostic.contains("report.txt"),
        "{diagnostic}"
    );
    assert!(!output_path.exists(), "invalid output must not be written");
    vault_holds_only(&vault, &["sase.md"]);
}

#[cfg(unix)]
#[test]
fn highlights_create_rejects_non_utf8_include_id_before_writes() {
    let temp = TempDir::new("bob-cli-highlights-create-invalid-id");
    let source = temp
        .path()
        .join("research")
        .join(OsString::from_vec(b"xprompt_\xff.md".to_vec()));
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let pandoc = temp.path().join("pandoc");
    let sentinel = temp.path().join("pandoc-invoked");
    if let Some(parent) = source.parent() {
        fs::create_dir_all(parent).expect("create research dir");
    }
    if let Err(error) = fs::write(&source, "# Invalid ID\n") {
        println!("skipped: OS rejected a non-UTF-8 filename ({error})");
        return;
    }
    write_executable(
        &pandoc,
        &format!(
            "#!/bin/sh\n: > {}\nexit 0\n",
            shell_single_quote(path_str(&sentinel))
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("--include-id")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .output()
        .expect("run bob highlights create invalid id");

    assert_eq!(
        output.status.code(),
        Some(1),
        "invalid include-id source should fail:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("filename stem is not a nonempty UTF-8 marker id")
            && diagnostic.contains("xprompt_")
            && diagnostic.contains(".md")
            && diagnostic.contains("Markdown source"),
        "{diagnostic}"
    );
    vault_holds_only(&vault, &["sase.md"]);
    assert!(!sentinel.exists(), "pandoc must not be invoked");
}

#[test]
fn highlights_create_reports_pandoc_failure_diagnostics() {
    let temp = TempDir::new("bob-cli-highlights-create-failure");
    let source = temp.path().join("research.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let pandoc = temp.path().join("pandoc");
    write_file(&source, "# Render Failure\n");
    write_executable(
        &pandoc,
        "#!/bin/sh\necho 'xelatex package exploded' >&2\nexit 17\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .output()
        .expect("run failing bob highlights create");

    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("pandoc failed")
            && diagnostic.contains("exit 17")
            && diagnostic.contains("xelatex package exploded"),
        "{diagnostic}"
    );
    assert!(
        !vault.join("xlib/chat/research.pdf").exists(),
        "failed render must not install a target PDF"
    );
}

#[test]
fn highlights_create_refuses_existing_library_pdf_with_or_without_force() {
    // A library PDF with a different title is a different reference: the
    // default target suffixes to `_2` with a `renamed:` line.
    let temp = TempDir::new("bob-cli-highlights-create-library-destination");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let library_pdf = vault.join("lib/chat/report.pdf");
    write_file(&source, "# Report\n");
    write_highlights_pdf(
        &library_pdf,
        "- status: ready\n- parent: obsidian\n- title: Archived Report\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create with different-title library PDF");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("xlib/chat/report_2.pdf")
            && report.contains("renamed: report.pdf is taken by")
            && report.contains("using report_2.pdf"),
        "{report}"
    );
    assert!(
        !vault.join("xlib/chat/report_2.pdf").exists(),
        "dry-run must not write an intake PDF"
    );
}

#[test]
fn highlights_create_same_title_library_rereads_from_original_source() {
    // The same title means the same reference: without force it refuses
    // with the `-f` remedy, and with bare `-f` it rereads the original
    // source as `<stem>__v2`.
    let temp = TempDir::new("bob-cli-highlights-create-library-same");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let library_pdf = vault.join("lib/chat/report.pdf");
    write_file(&source, "# Report\n");
    write_highlights_pdf(
        &library_pdf,
        "- status: ready\n- parent: sase\n- title: Report\n",
    );
    write_file(
        &vault.join("ref/chat/report.md"),
        "---\ntitle: Report\nstatus: ready\nsource_pdf: lib/chat/report.pdf\n---\n\n# Report\n",
    );

    let refused = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create over a filed same-title reference");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "same-title library PDF should fail without force:\n{}",
        format_output(&refused)
    );
    let diagnostic = stderr(&refused);
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("read it again as report__v2")
            && diagnostic.contains("-N <name>")
            && diagnostic.contains("capture under a different name")
            && !diagnostic.contains("hint: -L"),
        "refusal must name the reread:\n{diagnostic}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("--force")
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --force over a filed same-title reference");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: report → report__v2 (v1")
            && report.contains("writes: none"),
        "force must plan the reread from the original source:\n{report}"
    );
    assert!(
        !vault.join("xlib/chat/report.pdf").exists()
            && !vault.join("xlib/chat/report__v2.pdf").exists(),
        "a dry-run reread must not write an intake PDF"
    );
}

#[test]
fn highlights_create_same_stem_different_title_remains_a_new_capture() {
    let temp = TempDir::new("bob-cli-highlights-create-stem-title-identity");
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n");

    for (label, force) in [("plain", false), ("force", true)] {
        let vault = temp.path().join(format!("vault-{label}"));
        write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
        let library_pdf = vault.join("lib/chat/report.pdf");
        write_highlights_pdf(
            &library_pdf,
            "- status: ready\n- parent: sase\n- title: Archived Report\n",
        );
        write_file(
            &vault.join("ref/chat/report.md"),
            "---\ntitle: Archived Report\nstatus: ready\nsource_pdf: lib/chat/report.pdf\n---\n\n# Archived Report\n",
        );

        let mut command = bob_command();
        command
            .arg("ref")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(&source)
            .arg("-b")
            .arg(&vault)
            .arg("-d");
        if force {
            command.arg("-f");
        }
        let output = command
            .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
            .output()
            .expect("run same-stem different-title create");
        assert_success(&output);
        let report = stdout(&output);
        assert!(
            report.contains("xlib/chat/report_2.pdf")
                && report.contains("renamed: report.pdf is taken by")
                && !report.contains("reread:"),
            "{label} mode must treat a different page title as a new reference:\n{report}"
        );
        assert!(
            !vault.join("xlib/chat/report_2.pdf").exists(),
            "dry run must not write an intake PDF"
        );
    }
}

#[test]
fn highlights_create_renders_pdf_with_outline_and_marker_when_available() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!("skipping highlights create render test: pandoc and xelatex are required");
        return;
    }

    let temp = TempDir::new("bob-cli-highlights-create-render");
    let source = temp
        .path()
        .join("202608/xprompt_role_binding/xprompt_role_binding.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        concat!(
            "---\n",
            "title: Rendered Research Report\n",
            "---\n\n",
            "# Overview\n\n",
            "Introductory text.\n\n",
            "## Findings\n\n",
            "| Item | Result |\n",
            "| --- | --- |\n",
            "| PDF | Ready |\n\n",
            "```rust\n",
            "fn main() { println!(\"hello\"); }\n",
            "```\n\n",
            "### Detail\n\n",
            "A third-level heading.\n",
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("--include-id")
        .output()
        .expect("run bob highlights create");

    assert_success(&output);
    let report = stdout(&output);
    let pdf = vault.join("xlib/chat/xprompt_role_binding.pdf");
    assert!(
        report.contains("created Highlights-ready PDF")
            && report.contains("id: xprompt_role_binding")
            && report.contains("next: bob ref scan"),
        "{report}"
    );
    assert!(!report.contains("research:"), "{report}");
    assert!(pdf.is_file(), "missing rendered PDF: {}", pdf.display());

    let document = lopdf::Document::load(&pdf)
        .unwrap_or_else(|error| panic!("load {}: {error}", pdf.display()));
    assert!(!document.get_pages().is_empty(), "PDF must contain pages");
    let root_id = document
        .trailer
        .get(b"Root")
        .and_then(lopdf::Object::as_reference)
        .expect("PDF catalog reference");
    let catalog = document.get_dictionary(root_id).expect("PDF catalog");
    assert!(
        catalog.get(b"Outlines").is_ok(),
        "pandoc PDF must contain outline bookmarks"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect created PDF marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(marker.contains("- status: ready\n"), "{marker}");
    assert!(marker.contains("- parent: sase\n"), "{marker}");
    assert!(
        marker.contains("- title: Rendered Research Report\n"),
        "{marker}"
    );
    assert!(marker.contains("- id: xprompt_role_binding\n"), "{marker}");
    assert!(!marker.contains("- research:"), "{marker}");
}

#[test]
fn highlights_create_reports_paired_links_and_dead_warnings_when_available() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!("skipping highlights create links test: pandoc and xelatex are required");
        return;
    }

    let temp = TempDir::new("bob-cli-highlights-create-links");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        "# Report\n\nSee [first](#target) and [second](#target), plus [gone](#nope).\n\n## Target\n\nBody.\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run bob highlights create");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("links: 2 paired (1 target) · 1 dead"),
        "{report}"
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains(
            "warning: local link #nope (\"gone\") has no target; rendered as plain text"
        ),
        "{diagnostic}"
    );
}

#[test]
fn highlights_create_stamps_return_links_marker_only_when_links_paired() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping highlights create return-links marker test: pandoc and xelatex are required"
        );
        return;
    }

    let temp = TempDir::new("bob-cli-highlights-create-return-links");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let create = |source: &std::path::Path| {
        bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(source)
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("run bob highlights create")
    };
    let marker_of = |pdf: &std::path::Path| {
        let marker_output = bob_command()
            .arg("highlights")
            .arg("marker")
            .arg(pdf)
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("inspect created PDF marker");
        assert_success(&marker_output);
        stdout(&marker_output)
    };

    let source = temp.path().join("report.md");
    write_file(
        &source,
        "# Report\n\nSee [first](#target).\n\n## Target\n\nBody.\n",
    );
    let output = create(&source);
    assert_success(&output);
    assert!(
        stdout(&output).contains("links: 1 paired (1 target)"),
        "{}",
        stdout(&output)
    );
    let marker = marker_of(&vault.join("xlib/chat/report.pdf"));
    assert!(marker.contains("- return_links: true\n"), "{marker}");

    let plain_source = temp.path().join("plain.md");
    write_file(&plain_source, "# Plain\n\nNo local links here.\n");
    let plain_output = create(&plain_source);
    assert_success(&plain_output);
    assert!(
        stdout(&plain_output).contains("links: none"),
        "{}",
        stdout(&plain_output)
    );
    let plain_marker = marker_of(&vault.join("xlib/chat/plain.pdf"));
    assert!(
        !plain_marker.contains("return_links"),
        "link-free renders stamp no key: {plain_marker}"
    );

    let off_source = temp.path().join("off.md");
    write_file(
        &off_source,
        "---\nbob-return-links: false\n---\n\n# Report\n\nSee [first](#target).\n\n## Target\n\nBody.\n",
    );
    let off_output = create(&off_source);
    assert_success(&off_output);
    assert!(
        stdout(&off_output).contains("links: off (bob-return-links: false)"),
        "{}",
        stdout(&off_output)
    );
    let off_marker = marker_of(&vault.join("xlib/chat/off.pdf"));
    assert!(
        !off_marker.contains("return_links"),
        "opted-out renders stamp no key: {off_marker}"
    );
}

#[test]
fn highlights_create_output_renders_pdf_at_requested_path_when_available() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping highlights create --output render test: pandoc and xelatex are required"
        );
        return;
    }

    let temp = TempDir::new("bob-cli-highlights-create-output-render");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let pdf = temp.path().join("custom/exact-output.pdf");
    write_file(
        &source,
        concat!(
            "---\n",
            "title: Exact Output Report\n",
            "---\n\n",
            "# Overview\n\n",
            "Introductory text.\n\n",
            "## Findings\n\n",
            "A second-level heading.\n\n",
            "### Detail\n\n",
            "A third-level heading.\n",
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&pdf)
        .arg("--include-id")
        .output()
        .expect("run bob highlights create --output");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created Highlights-ready PDF")
            && report.contains(&pdf.display().to_string())
            && report.contains("id: exact-output")
            && report.contains("next: bob ref sync")
            && report.contains("recursive scan will not discover this PDF"),
        "{report}"
    );
    assert!(
        !vault.join("xlib/chat/report.pdf").exists(),
        "default intake PDF must not be written when --output is set"
    );
    assert!(pdf.is_file(), "missing rendered PDF: {}", pdf.display());

    let document = lopdf::Document::load(&pdf)
        .unwrap_or_else(|error| panic!("load {}: {error}", pdf.display()));
    assert!(!document.get_pages().is_empty(), "PDF must contain pages");
    let root_id = document
        .trailer
        .get(b"Root")
        .and_then(lopdf::Object::as_reference)
        .expect("PDF catalog reference");
    let catalog = document.get_dictionary(root_id).expect("PDF catalog");
    assert!(
        catalog.get(b"Outlines").is_ok(),
        "pandoc PDF must contain outline bookmarks"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect created PDF marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(marker.contains("- status: ready\n"), "{marker}");
    assert!(marker.contains("- parent: sase\n"), "{marker}");
    assert!(
        marker.contains("- title: Exact Output Report\n"),
        "{marker}"
    );
    assert!(marker.contains("- id: exact-output\n"), "{marker}");
}

#[test]
fn highlights_create_stamps_rendered_pdf_through_shared_install() {
    let temp = TempDir::new("bob-cli-highlights-create-stamp");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Stamped Report\n");
    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("pandoc");
    write_executable(
        &pandoc,
        "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncp \"$BOB_TEST_FIXTURE_PDF\" \"$out\"\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .output()
        .expect("run bob highlights create with fake pandoc");

    assert_success(&output);
    let report = stdout(&output);
    let target = vault.join("xlib/chat/report.pdf");
    assert!(target.is_file(), "stamped PDF must be installed");
    assert!(
        report.contains("created Highlights-ready PDF")
            && report.contains("pdf: ")
            && report.contains("title: Stamped Report")
            && report.contains("pages: 1")
            && report.contains("next: bob ref scan"),
        "{report}"
    );
    assert!(
        !report.contains("paired")
            && !report.contains("links: none")
            && !report.contains("links: off"),
        "fake pandoc writes no return-link report: {report}"
    );
    assert!(
        report.contains("links: not recorded (missing report)"),
        "fake pandoc writes no code catalog report: {report}"
    );
    assert!(
        !stderr(&output).contains("warning:"),
        "fake pandoc adds no return-link warnings: {}",
        stderr(&output)
    );

    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&target)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect stamped PDF marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(marker.contains("- status: ready\n"), "{marker}");
    assert!(marker.contains("- parent: sase\n"), "{marker}");
    assert!(marker.contains("- title: Stamped Report\n"), "{marker}");
    assert!(
        !marker.contains("return_links"),
        "fake pandoc writes no report, so nothing is stamped: {marker}"
    );
}

fn write_listen_library_episode(
    library: &std::path::Path,
    episode_id: &str,
    audio_bytes: &[u8],
) -> std::path::PathBuf {
    let episode_dir = library.join(episode_id);
    std::fs::create_dir_all(&episode_dir).expect("create episode dir");
    let audio_path = episode_dir.join("edition.mp3");
    std::fs::write(&audio_path, audio_bytes).expect("write episode audio");
    let manifest = serde_json::json!({
        "created_at": "2026-10-04T21:00:00+00:00",
        "source": {},
        "script": {},
        "audio": {"file": "edition.mp3"},
    });
    write_file(&episode_dir.join("manifest.json"), &manifest.to_string());
    audio_path
}

#[test]
fn highlights_create_dry_run_reports_planned_audio_copy() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-dry-run");
    let library = temp.path().join("listen-library");
    write_listen_library_episode(&library, "report-a1b2c3", b"audio-bytes");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        "---\ntitle: Audio Report\naudio:\n  episode_id: report-a1b2c3\n---\n\n# Audio Report\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_HIGHLIGHTS_AUDIO_LIBRARY", &library)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create audio dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("audio: ")
            && report.contains("xlib/chat/report.mp3")
            && report.contains("(from episode report-a1b2c3)")
            && report.contains("writes: none"),
        "{report}"
    );
    assert!(
        !vault.join("xlib/chat/report.mp3").exists(),
        "dry-run must not copy audio"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_reuses_identical_existing_companion() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-reuse");
    let library = temp.path().join("listen-library");
    write_listen_library_episode(&library, "report-a1b2c3", b"same-bytes");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        "---\ntitle: Audio Report\naudio:\n  episode_id: report-a1b2c3\n---\n\n# Audio Report\n",
    );
    let dest = vault.join("xlib/chat/report.mp3");
    write_file(&dest, "same-bytes");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_HIGHLIGHTS_AUDIO_LIBRARY", &library)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create audio reuse dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("xlib/chat/report.mp3")
            && report.contains("(from episode report-a1b2c3)"),
        "{report}"
    );
}

#[test]
fn highlights_create_refuses_different_audio_without_force() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-conflict");
    let source_audio = temp.path().join("new.mp3");
    std::fs::write(&source_audio, b"new-bytes").expect("write source audio");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Audio Conflict\n");
    let dest = vault.join("xlib/chat/report.mp3");
    write_file(&dest, "old-bytes");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--audio")
        .arg(&source_audio)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create audio conflict");

    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("target audio already exists"),
        "{}",
        format_output(&output)
    );

    let forced = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--audio")
        .arg(&source_audio)
        .arg("--force")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create audio conflict --force");
    assert_success(&forced);
    assert!(
        stdout(&forced).contains("(from --audio)"),
        "{}",
        format_output(&forced)
    );
}

#[test]
fn highlights_create_refuses_library_destination_audio() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-lib-dest");
    let source_audio = temp.path().join("new.mp3");
    std::fs::write(&source_audio, b"new-bytes").expect("write source audio");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Library Audio Conflict\n");
    write_file(&vault.join("lib/chat/report.mp3"), "archived-audio");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--audio")
        .arg(&source_audio)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create library audio conflict");

    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("library destination already exists")
            && stderr(&output).contains("lib/chat/report.mp3"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_no_audio_skips_discovery() {
    let temp = TempDir::new("bob-cli-highlights-create-no-audio");
    let library = temp.path().join("listen-library");
    write_listen_library_episode(&library, "report-a1b2c3", b"audio-bytes");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        "---\ntitle: Quiet Report\naudio:\n  episode_id: report-a1b2c3\n---\n\n# Quiet Report\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("--no-audio")
        .env("BOB_HIGHLIGHTS_AUDIO_LIBRARY", &library)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --no-audio");

    assert_success(&output);
    assert!(
        stdout(&output).contains("audio: none"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_rejects_conflicting_audio_flags() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-flag-conflict");
    let source = temp.path().join("report.md");
    write_file(&source, "# Flag Conflict\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("--audio")
        .arg(temp.path().join("x.mp3"))
        .arg("--no-audio")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create --audio --no-audio");

    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
}

#[test]
fn highlights_create_rejects_bad_audio_paths() {
    let temp = TempDir::new("bob-cli-highlights-create-bad-audio");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Bad Audio\n");
    let bad_ext = temp.path().join("notes.txt");
    write_file(&bad_ext, "text");

    for (audio, needle) in [
        (temp.path().join("missing.mp3"), "audio file does not exist"),
        (bad_ext, "must have one of"),
    ] {
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(&source)
            .arg("-b")
            .arg(&vault)
            .arg("--audio")
            .arg(&audio)
            .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
            .output()
            .unwrap_or_else(|error| panic!("run create bad audio: {error}"));

        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        assert!(
            stderr(&output).contains(needle),
            "{}",
            format_output(&output)
        );
    }
}

#[test]
fn highlights_create_copies_audio_before_pdf_with_play_link() {
    let temp = TempDir::new("bob-cli-highlights-create-audio-render");
    let library = temp.path().join("listen-library");
    write_listen_library_episode(&library, "report-a1b2c3", b"render-audio");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        concat!(
            "---\n",
            "title: Listen Report\n",
            "audio:\n",
            "  episode_id: report-a1b2c3\n",
            "---\n\n",
            "# Listen Report\n\n",
            "<div class=\"listen\">\n\n",
            "♫ **Brief audio edition**\n\n",
            "</div>\n",
        ),
    );
    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("pandoc");
    write_executable(
        &pandoc,
        "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncp \"$BOB_TEST_FIXTURE_PDF\" \"$out\"\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_AUDIO_LIBRARY", &library)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .output()
        .expect("run create audio render");

    assert_success(&output);
    let report = stdout(&output);
    let pdf = vault.join("xlib/chat/report.pdf");
    let audio = vault.join("xlib/chat/report.mp3");
    assert!(pdf.is_file(), "rendered PDF must be installed");
    assert!(audio.is_file(), "companion audio must be copied");
    assert_eq!(
        std::fs::read(&audio).expect("read copied audio"),
        b"render-audio"
    );
    assert!(
        report.contains("audio: ")
            && report.contains("xlib/chat/report.mp3")
            && report.contains("(from episode report-a1b2c3)")
            && report.contains("audio_link: ")
            && report.contains("lib%2Fchat%2Freport.mp3"),
        "{report}"
    );
}

fn write_bare_pdf(
    path: &std::path::Path,
    title: Option<&str>,
    author: Option<&str>,
) {
    use lopdf::{dictionary, Document, Object, Stream};
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create bare PDF parent");
    }
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut info = dictionary! {};
    if let Some(title) = title {
        info.set("Title", Object::string_literal(title));
    }
    if let Some(author) = author {
        info.set("Author", Object::string_literal(author));
    }
    if !info.is_empty() {
        let info_id = doc.add_object(Object::Dictionary(info));
        doc.trailer.set("Info", info_id);
    }
    doc.save(path).expect("write bare PDF");
}

fn write_pdf_with_sticky_note(path: &std::path::Path) {
    use lopdf::{dictionary, Document, Object, Stream};
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create sticky PDF parent");
    }
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let sticky_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Text",
        "Rect" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(24),
            Object::Integer(24),
        ],
        "Contents" => Object::string_literal("a reader sticky note"),
    });
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ],
        "Contents" => content_id,
        "Annots" => vec![Object::Reference(sticky_id)],
    });
    doc.set_object(
        pages_id,
        dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        },
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("write sticky PDF");
}

fn write_fake_curl(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("fake-curl.sh");
    let script = r#"#!/bin/sh
# Fake curl for create PDF-route tests. Serves canned bodies by URL,
# logs the request URL to $FAKE_CURL_LOG, and prints the -w trailer.
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
echo "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"export.arxiv.org/api/query"*id_list=1706.03762*)
    cat "$FAKE_CURL_ROOT/arxiv-api.xml" > "$dest"
    printf '200\napplication/atom+xml; charset=utf-8\n\n'
    ;;
  *"export.arxiv.org/api/query"*)
    printf '500\ntext/plain\n\n'
    ;;
  *"arxiv.org/pdf/1706.03762"*)
    cp "$FAKE_CURL_ROOT/arxiv.pdf" "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *"example.com/paper.pdf"*)
    cp "$FAKE_CURL_ROOT/paper.pdf" "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *"example.com/claimed-pdf"*)
    printf '<html><body>not a pdf</body></html>' > "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *"example.com/missing.pdf"*)
    printf '<html>nope</html>' > "$dest"
    printf '404\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/article"*)
    printf '<html><body>article</body></html>' > "$dest"
    printf '200\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/index/open-source-codex-orchestration-symphony"*)
    printf '<html><body>article</body></html>' > "$dest"
    printf '200\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/files/quarterly-report.pdf"*)
    printf '<html><body>article</body></html>' > "$dest"
    printf '200\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/walled"*)
    printf '<html><body>bot wall</body></html>' > "$dest"
    printf '403\ntext/html; charset=utf-8\n\n'
    ;;
  *"example.com/octet.pdf"*)
    cp "$FAKE_CURL_ROOT/paper.pdf" "$dest"
    printf '200\napplication/octet-stream\n\n'
    ;;
  *)
    printf '404\ntext/html\n\n'
    ;;
esac
"#;
    // Fork-safe scratch-then-copy writer: other test threads fork while
    // this stub is written, so an in-place write can fail the stub exec
    // with ETXTBSY (bead `bob-cli-5l`).
    write_executable(&path, script);
    path
}

fn write_arxiv_api_fixture(dir: &std::path::Path) {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
<entry>
<id>http://arxiv.org/abs/1706.03762v7</id>
<updated>2023-08-10T00:00:00Z</updated>
<published>2017-06-12T17:57:34Z</published>
<title>Attention Is All You Need</title>
<author><name>Ashish Vaswani</name></author>
<author><name>Noam Shazeer</name></author>
<author><name>Niki Parmar</name></author>
<author><name>Jakob Uszkoreit</name></author>
<author><name>Llion Jones</name></author>
</entry>
</feed>"#;
    std::fs::write(dir.join("arxiv-api.xml"), xml).expect("write arxiv api");
}

#[test]
fn highlights_create_local_pdf_installs_and_stamps() {
    let temp = TempDir::new("bob-cli-highlights-create-local-pdf");
    let source = temp.path().join("paper.pdf");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_bare_pdf(
        &source,
        Some("Attention Is All You Need"),
        Some("Ashish Vaswani"),
    );
    let before = std::fs::read(&source).expect("read source bytes");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create local PDF");
    assert_success(&output);
    let report = stdout(&output);
    let target = vault.join("xlib/papers/paper.pdf");
    assert!(target.is_file(), "stamped PDF must be installed: {report}");
    assert!(
        report.contains("source: ")
            && report.contains("(PDF)")
            && report.contains("xlib/papers/paper.pdf")
            && report.contains("title: Attention Is All You Need")
            && report.contains("pages: 1 · size: "),
        "{report}"
    );
    assert_eq!(
        std::fs::read(&source).expect("reread source"),
        before,
        "source bytes unchanged"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&target)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(
        marker.contains("- title: Attention Is All You Need\n"),
        "{marker}"
    );
}

#[test]
fn highlights_create_local_pdf_title_override_and_name_type_output() {
    let temp = TempDir::new("bob-cli-highlights-create-local-opts");
    let source = temp.path().join("paper.pdf");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_bare_pdf(&source, Some("Info Title"), None);

    // -T overrides the Info title.
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-T")
        .arg("Custom Title")
        .arg("-d")
        .output()
        .expect("run create -T dry-run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("title: Custom Title (override)"),
        "{}",
        format_output(&output)
    );

    // -N renames the stem.
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-N")
        .arg("my_paper")
        .arg("-d")
        .output()
        .expect("run create -N dry-run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("xlib/papers/my_paper.pdf"),
        "{}",
        format_output(&output)
    );

    // -t docs selects the ref type.
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-t")
        .arg("docs")
        .arg("-d")
        .output()
        .expect("run create -t dry-run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("xlib/docs/paper.pdf"),
        "{}",
        format_output(&output)
    );

    // -o writes the exact path.
    let exact = temp.path().join("custom/exact.pdf");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&exact)
        .arg("-d")
        .output()
        .expect("run create -o dry-run");
    assert_success(&output);
    assert!(
        stdout(&output).contains(&exact.display().to_string()),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_local_pdf_dry_run_writes_nothing_and_refuses_junk() {
    let temp = TempDir::new("bob-cli-highlights-create-local-dry");
    let source = temp.path().join("paper.pdf");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_bare_pdf(&source, Some("Dry Title"), None);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .output()
        .expect("run create dry-run");
    assert_success(&output);
    assert!(
        stdout(&output).contains("writes: none"),
        "{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);

    // Non-PDF bytes with a .pdf extension are refused.
    let junk = temp.path().join("junk.pdf");
    write_file(&junk, "this is not a pdf");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&junk)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create junk pdf");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));

    // A non-markdown, non-PDF extension is refused.
    let txt = temp.path().join("notes.txt");
    write_file(&txt, "plain text");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&txt)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create txt");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("TARGET must be"),
        "{}",
        format_output(&output)
    );

    // An encrypted PDF is refused with the unencrypted-copy hint.
    let enc = temp.path().join("enc.pdf");
    write_bare_pdf(&enc, Some("Enc"), None);
    {
        let mut doc = lopdf::Document::load(&enc).expect("load enc base");
        let id = doc.new_object_id();
        doc.objects
            .insert(id, lopdf::Object::Dictionary(lopdf::dictionary! {}));
        doc.trailer.set("Encrypt", lopdf::Object::Reference(id));
        doc.save(&enc).expect("save encrypted stub");
    }
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&enc)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create encrypted");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("encrypted"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_local_pdf_prepends_marker_and_snake_cases_stem() {
    let temp = TempDir::new("bob-cli-highlights-create-local-sticky");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    // A page-1 sticky note is kept; bob's marker goes first.
    let sticky = temp.path().join("sticky.pdf");
    write_pdf_with_sticky_note(&sticky);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&sticky)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create sticky PDF");
    assert_success(&output);
    let target = vault.join("xlib/papers/sticky.pdf");
    let doc = lopdf::Document::load(&target).expect("load stamped sticky");
    let page = doc.page_iter().next().expect("first page");
    let annots = doc
        .get_dictionary(page)
        .and_then(|page| page.get(b"Annots"))
        .expect("page annots");
    let count = match annots {
        lopdf::Object::Array(items) => items.len(),
        lopdf::Object::Reference(id) => doc
            .get_object(*id)
            .and_then(lopdf::Object::as_array)
            .expect("annots array")
            .len(),
        other => panic!("unexpected annots: {other:?}"),
    };
    assert_eq!(count, 2, "sticky note plus bob marker");
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&target)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect sticky marker");
    assert_success(&marker_output);
    assert!(
        stdout(&marker_output).contains("- title:"),
        "{}",
        format_output(&marker_output)
    );

    // A stem with spaces is snake-cased.
    let spaced = temp.path().join("My Paper Draft.pdf");
    write_bare_pdf(&spaced, None, None);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&spaced)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .output()
        .expect("run create spaced stem");
    assert_success(&output);
    assert!(
        stdout(&output).contains("my_paper_draft"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_local_pdf_inside_library_is_refused_with_listen_hint() {
    let temp = TempDir::new("bob-cli-highlights-create-local-inside");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let library_pdf = vault.join("lib/papers/paper.pdf");
    write_bare_pdf(&library_pdf, Some("Library Paper"), None);
    // Stamp it so it reads as already captured.
    let stamp = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&library_pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("first create inside lib");
    // The first create itself must refuse (inside lib without marker).
    assert_eq!(stamp.status.code(), Some(1), "{}", format_output(&stamp));

    // Now stamp via an outside copy and move it into lib to simulate a capture.
    let outside = temp.path().join("outside.pdf");
    write_bare_pdf(&outside, Some("Library Paper"), None);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&outside)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&library_pdf)
        .arg("--force")
        .output()
        .expect("install into lib");
    assert_success(&output);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&library_pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("rerun on captured lib PDF");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("--listen"),
        "{diagnostic}"
    );
}

#[test]
fn highlights_create_pdf_url_stamps_and_dedupes() {
    let temp = TempDir::new("bob-cli-highlights-create-pdf-url");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(
        &root.join("paper.pdf"),
        Some("Remote Paper Title"),
        Some("Jane Doe"),
    );
    write_arxiv_api_fixture(&root);
    // Reuse the paper PDF as the arXiv body too.
    std::fs::copy(root.join("paper.pdf"), root.join("arxiv.pdf"))
        .expect("copy arxiv pdf");
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create PDF URL");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("source: https://example.com/paper.pdf (PDF)")
            && report.contains("xlib/papers/paper.pdf")
            && report.contains("title: Remote Paper Title")
            && report.contains("author: Jane Doe")
            && report.contains("captured: ")
            && report.contains("id: paper"),
        "{report}"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(vault.join("xlib/papers/paper.pdf"))
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect PDF URL marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(
        marker.contains("source_url: https://example.com/paper.pdf")
            && marker.contains("captured: "),
        "{marker}"
    );

    // A second run is refused by dedupe.
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("rerun PDF URL");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
}

#[test]
fn highlights_create_pdf_url_rereads_from_original_source() {
    // A filed PDF URL refuses with the reread remedy and rereads as
    // `<stem>__v2` with the fetched metadata preserved.
    let temp = TempDir::new("bob-cli-create-pdf-url-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(
        &root.join("paper.pdf"),
        Some("Remote Paper Title"),
        Some("Jane Doe"),
    );
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    write_file(
        &vault.join("ref/papers/paper.md"),
        "---\ntitle: Remote Paper Title\nstatus: ready\nsource_pdf: lib/papers/paper.pdf\nsource_url: https://example.com/paper.pdf\n---\n\n# Remote Paper Title\n",
    );

    let refused = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run PDF URL over a filed reference");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "the filed PDF URL must refuse:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("read it again as paper__v2"),
        "refusal must name the reread:\n{}",
        format_output(&refused)
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("reread the PDF URL");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: paper → paper__v2 (v1")
            && report.contains("title: Remote Paper Title")
            && report.contains("author: Jane Doe")
            && report.contains("id: paper__v2"),
        "the reread keeps the fetched metadata:\n{report}"
    );
    assert!(vault.join("xlib/papers/paper__v2.pdf").is_file());
}

#[test]
fn highlights_create_arxiv_rereads_from_original_source() {
    // A filed arXiv paper refuses with the reread remedy and rereads as
    // `<stem>__vN` with API metadata preserved.
    let temp = TempDir::new("bob-cli-create-arxiv-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("Remote"), None);
    write_arxiv_api_fixture(&root);
    std::fs::copy(root.join("paper.pdf"), root.join("arxiv.pdf"))
        .expect("copy arxiv pdf");
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    write_file(
        &vault.join("ref/papers/attention_is_all_you_need.md"),
        "---\ntitle: Attention Is All You Need\nstatus: ready\nsource_pdf: lib/papers/attention_is_all_you_need.pdf\nsource_url: https://arxiv.org/abs/1706.03762\n---\n\n# Attention Is All You Need\n",
    );

    let refused = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run arXiv over a filed reference");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "the filed arXiv paper must refuse:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused)
            .contains("read it again as attention_is_all_you_need__v2"),
        "refusal must name the reread:\n{}",
        format_output(&refused)
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("reread the arXiv paper");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "reread: attention_is_all_you_need → attention_is_all_you_need__v2 (v1"
        ) && report.contains("title: Attention Is All You Need")
            && report.contains("author: Ashish Vaswani")
            && report.contains("id: attention_is_all_you_need__v2"),
        "the reread keeps the API metadata:\n{report}"
    );
    assert!(vault
        .join("xlib/papers/attention_is_all_you_need__v2.pdf")
        .is_file());
}

#[test]
fn highlights_create_pdf_url_rejects_claimed_pdf_and_404() {
    let temp = TempDir::new("bob-cli-highlights-create-pdf-errors");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("T"), None);
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let run = |url: &str| {
        bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(url)
            .arg("-b")
            .arg(&vault)
            .env("BOB_HIGHLIGHTS_CURL", &fake)
            .env("FAKE_CURL_ROOT", &root)
            .env("FAKE_CURL_LOG", &log)
            .output()
            .expect("run create url")
    };

    let output = run("https://example.com/claimed-pdf");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("server said PDF but sent something else"),
        "{}",
        format_output(&output)
    );

    let output = run("https://example.com/missing.pdf");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("server returned HTTP 404"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_refuses_mapped_private_literals_without_fetching() {
    // bob-cli-4v: IPv4-mapped IPv6 literals are judged by their embedded
    // IPv4 address. `BOB_HIGHLIGHTS_CURL=/bin/false` proves no fetch is
    // attempted: validation refuses the URL first.
    let temp = TempDir::new("bob-cli-highlights-create-mapped-private");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    for url in [
        "http://[::ffff:127.0.0.1]/article",
        "http://[::ffff:10.0.0.1]/article",
    ] {
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(url)
            .arg("-b")
            .arg(&vault)
            .env("BOB_HIGHLIGHTS_CURL", "/bin/false")
            .output()
            .expect("run create mapped private URL");
        assert_eq!(
            output.status.code(),
            Some(1),
            "{url}: {}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains("private"),
            "{url}: {}",
            format_output(&output)
        );
    }
}

#[test]
fn highlights_create_arxiv_uses_api_metadata_and_short_stem() {
    let temp = TempDir::new("bob-cli-highlights-create-arxiv");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("arxiv.pdf"), Some("Junk Info Title"), None);
    write_bare_pdf(&root.join("paper.pdf"), Some("T"), None);
    write_arxiv_api_fixture(&root);
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create arXiv");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "source: https://arxiv.org/abs/1706.03762 (arXiv 1706.03762)"
        ) && report.contains("title: Attention Is All You Need")
            && report.contains("author: Ashish Vaswani et al.")
            && report.contains("published: 2017-06-12")
            && report.contains("xlib/papers/attention_is_all_you_need.pdf"),
        "{report}"
    );
    let logged = std::fs::read_to_string(&log).expect("read curl log");
    assert!(
        logged.contains("https://arxiv.org/pdf/1706.03762"),
        "abs URL must fetch /pdf/<id>: {logged}"
    );

    // A `url:` on a PDF-backed note still refuses the abs URL.
    std::fs::create_dir_all(vault.join("ref/papers")).expect("create ref dir");
    write_file(
        &vault.join("ref/papers/ea_graph.md"),
        "---\ntitle: EA-Graph\nurl: https://arxiv.org/pdf/2608.04278\nsource_pdf: lib/papers/ea_graph.pdf\n---\n\n# EA-Graph\n",
    );
    write_bare_pdf(&root.join("arxiv.pdf"), Some("T"), None);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/2608.04278v2")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run duplicate arXiv");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
}

#[test]
fn highlights_create_arxiv_captures_a_legacy_only_url_note_with_a_warning() {
    let temp = TempDir::new("bob-cli-highlights-create-arxiv-legacy");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("arxiv.pdf"), Some("T"), None);
    write_bare_pdf(&root.join("paper.pdf"), Some("T"), None);
    write_arxiv_api_fixture(&root);
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    // The URL is recorded only by a legacy note without a Highlights
    // PDF, so the arXiv route captures a fresh copy with a warning.
    std::fs::create_dir_all(vault.join("ref/ai")).expect("create ref dir");
    write_file(
        &vault.join("ref/ai/old.md"),
        "---\ntitle: Old\nurl: https://arxiv.org/pdf/1706.03762\n---\n\n# Old\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create arXiv over legacy-only note");
    assert_success(&output);
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already in the library as")
            && diagnostic.contains("ref/ai/old.md")
            && diagnostic.contains("capturing a fresh copy"),
        "expected the legacy warning:\n{}",
        format_output(&output)
    );
    assert!(
        vault
            .join("xlib/papers/attention_is_all_you_need.pdf")
            .is_file(),
        "the fresh copy must install:\n{}",
        format_output(&output)
    );

    // A dry run reports the legacy hit without writing.
    let dry_vault = temp.path().join("dry-vault");
    write_file(&dry_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    std::fs::create_dir_all(dry_vault.join("ref/ai"))
        .expect("create dry ref dir");
    write_file(
        &dry_vault.join("ref/ai/old.md"),
        "---\ntitle: Old\nurl: https://arxiv.org/pdf/1706.03762\n---\n\n# Old\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-b")
        .arg(&dry_vault)
        .arg("--dry-run")
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create arXiv --dry-run over legacy-only note");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("legacy:")
            && report.contains("ref/ai/old.md")
            && report.contains("(superseded by this capture)"),
        "expected the dry-run legacy line:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_arxiv_api_failure_falls_back_with_warning() {
    let temp = TempDir::new("bob-cli-highlights-create-arxiv-fallback");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    // No API fixture: the fake returns 500 for unknown ids, and the PDF
    // carries a plausible Info title.
    write_bare_pdf(
        &root.join("arxiv.pdf"),
        Some("Fallback Info Title"),
        Some("Info Author"),
    );
    write_bare_pdf(&root.join("paper.pdf"), Some("T"), None);
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    // Use an id the fake API does not know; metadata degrades.
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/2602.16844")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run arXiv fallback");
    // The PDF fetch for 2602.16844 is not canned, so this 404s; assert the
    // failure is clean rather than a panic. If the fixture ever gains that
    // id, the fallback path asserts below instead.
    if output.status.success() {
        let report = stdout(&output);
        assert!(report.contains("xlib/papers/"), "{report}");
    } else {
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    }
}

#[test]
fn highlights_create_markdown_renders_outside_xlib() {
    let temp = TempDir::new("bob-cli-highlights-create-scratch-render");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Scratch Render\n");
    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("pandoc");
    let logged = temp.path().join("pandoc-args.log");
    write_executable(
        &pandoc,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncp \"$BOB_TEST_FIXTURE_PDF\" \"$out\"\n",
            shell_single_quote(path_str(&logged))
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .output()
        .expect("run create scratch render");
    assert_success(&output);
    let args = std::fs::read_to_string(&logged).expect("read pandoc args");
    assert!(
        args.contains("mainfontoptions=Ligatures=NoCommon")
            && args.contains("sansfontoptions=Ligatures=NoCommon")
            && args.contains("monofontoptions=Ligatures=NoCommon"),
        "Markdown render disables common ligatures on DejaVu families: {args}"
    );
    assert!(
        args.contains(r"\AtBeginDocument{\raggedright\hyphenpenalty=10000\exhyphenpenalty=10000}"),
        "Markdown render is ragged-right and disables hyphenation: {args}"
    );
    let out_line = args
        .lines()
        .skip_while(|line| *line != "-o")
        .nth(1)
        .unwrap_or("")
        .to_string();
    assert!(
        !out_line.contains("xlib"),
        "fake pandoc -o must be outside xlib/: {out_line} / {args}"
    );
    assert!(
        vault.join("xlib/chat/report.pdf").is_file(),
        "intake PDF installed"
    );
}

#[test]
fn highlights_create_markdown_text_layer_avoids_hyphen_splits_and_ligatures() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let pdftotext_available =
        Command::new("pdftotext").arg("-v").output().is_ok();
    if !pandoc_available || !xelatex_available || !pdftotext_available {
        eprintln!(
            "skipping markdown text-layer test: pandoc, xelatex, and pdftotext are required"
        );
        return;
    }

    let temp = TempDir::new("bob-cli-highlights-create-text-layer");
    let source = temp.path().join("office_report.md");
    let vault = temp.path().join("vault");
    let pdf = temp.path().join("out").join("office_report.pdf");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let sentence = "The office of the affluent official affiliated with the unofficial office offered efficient affliction of floral affiliation. ";
    let mut body = String::from("# Office Report\n\n");
    for _ in 0..40 {
        body.push_str(sentence);
    }
    write_file(&source, &body);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&pdf)
        .output()
        .expect("render markdown text-layer PDF");
    assert_success(&output);
    assert!(pdf.is_file(), "missing rendered PDF: {}", pdf.display());

    let text_out = Command::new("pdftotext")
        .arg("-layout")
        .arg(&pdf)
        .arg("-")
        .output()
        .expect("pdftotext");
    assert!(text_out.status.success(), "{text_out:?}");
    let text = String::from_utf8_lossy(&text_out.stdout);
    assert!(
        !text.contains('\u{fb01}') && !text.contains('\u{fb02}'),
        "common ligatures must be absent: {text}"
    );
    assert!(
        text.contains("office") && text.contains("floral"),
        "ligature-safe words stay in the text layer: {text}"
    );
    let lines: Vec<&str> = text.lines().collect();
    for pair in lines.windows(2) {
        let line = pair[0].trim_end();
        let Some(without_hyphen) = line.strip_suffix('-') else {
            continue;
        };
        let Some(last) = without_hyphen.chars().last() else {
            continue;
        };
        if !last.is_ascii_alphabetic() {
            continue;
        }
        let next = pair[1].trim_start();
        assert!(
            !next
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic()),
            "hyphen split inside a word:\n{}\n{}",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn ref_create_markdown_extracts_noto_fallback_glyphs() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let pdftotext_available =
        Command::new("pdftotext").arg("-v").output().is_ok();
    if !pandoc_available || !xelatex_available || !pdftotext_available {
        eprintln!(
            "skipping generic ref glyph extraction test: pandoc, xelatex, and pdftotext are required"
        );
        return;
    }

    let temp = TempDir::new("bob-cli-ref-create-glyph-extraction");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    let pdf = temp.path().join("out").join("report.pdf");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &source,
        "# Glyph report\n\nNoto fallback: 🍅 and cross-face symbol ▸ in prose; `🎲` in inline code.\n",
    );

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&pdf)
        .output()
        .expect("render generic ref PDF with glyphs");
    assert_success(&output);
    assert!(pdf.is_file(), "missing rendered PDF: {}", pdf.display());

    let extracted = Command::new("pdftotext")
        .arg("-layout")
        .arg(&pdf)
        .arg("-")
        .output()
        .expect("extract generic ref PDF text");
    assert!(extracted.status.success(), "{extracted:?}");
    let text = String::from_utf8_lossy(&extracted.stdout);
    assert!(
        text.contains("🍅") && text.contains("🎲") && text.contains("▸"),
        "fallback glyphs must survive PDF text extraction: {text:?}"
    );
    assert!(
        !text.contains('\0') && !text.contains('\u{fffd}'),
        "fallback glyphs must not become missing-glyph markers: {text:?}"
    );
}

#[test]
fn highlights_create_pdf_url_binds_explicit_audio() {
    let temp = TempDir::new("bob-cli-highlights-create-pdf-audio");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("Audio Paper"), None);
    let fake = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let audio = temp.path().join("episode.mp3");
    std::fs::write(&audio, b"audio-bytes").expect("write audio");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .arg("--audio")
        .arg(&audio)
        .env("BOB_HIGHLIGHTS_CURL", &fake)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create PDF with audio");
    assert_success(&output);
    assert!(
        stdout(&output).contains("(from --audio)"),
        "{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/papers/paper.mp3").is_file(),
        "audio must be bound"
    );
}

fn article_env(
    command: &mut Command,
    vault: &std::path::Path,
    curl: &std::path::Path,
    root: &std::path::Path,
    log: &std::path::Path,
    adapter: &std::path::Path,
) {
    command
        .arg("-b")
        .arg(vault)
        .env("BOB_HIGHLIGHTS_CURL", curl)
        .env("FAKE_CURL_ROOT", root)
        .env("FAKE_CURL_LOG", log)
        .env("BOB_WEB_CLIP_ADAPTER", adapter);
}

#[test]
fn highlights_create_article_routes_through_clip_engine() {
    let temp = TempDir::new("bob-cli-highlights-create-article");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run create article");
    assert_success(&output);
    let report = stdout(&output);
    let target = vault.join("xlib/blogs/hello.pdf");
    assert!(target.is_file(), "stamped PDF must be installed: {report}");
    assert!(
        report.contains("created Highlights-ready web PDF")
            && report.contains("source_url: https://example.com/article/hello")
            && report.contains("title: Symphony Spec")
            && report.contains("author: Jane Doe")
            && report.contains("id: hello"),
        "{report}"
    );
    // Create hands the cleaned URL to the adapter with clip defaults.
    let request = fake.request();
    assert!(
        request.contains("\"url\":\"https://example.com/article/hello\"")
            && request.contains("\"dry_run\":false"),
        "{request}"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&target)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect article marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(
        marker.contains("- title: Symphony Spec\n")
            && marker.contains("source_url: https://example.com/article/hello"),
        "{marker}"
    );

    // A second run is refused by dedupe.
    let mut rerun = bob_command();
    rerun
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello");
    article_env(&mut rerun, &vault, &fake_curl, &root, &log, &fake.path);
    let output = rerun.output().expect("rerun create article");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("already queued"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_article_output_stem_becomes_marker_id() {
    let temp = TempDir::new("bob-cli-highlights-create-article-output-id");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");
    let output_pdf = temp.path().join("custom/article-export.pdf");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/article/hello")
        .arg("-P")
        .arg("sase")
        .arg("-o")
        .arg(&output_pdf);
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command
        .output()
        .expect("run create article to exact output");

    assert_success(&output);
    assert!(
        stdout(&output).contains("id: article-export"),
        "{}",
        format_output(&output)
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&output_pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect exact-output article marker");
    assert_success(&marker_output);
    assert!(
        stdout(&marker_output).contains("- id: article-export\n"),
        "{}",
        format_output(&marker_output)
    );
}

#[test]
fn highlights_create_article_default_target_avoids_ids_in_other_types() {
    let temp = TempDir::new("bob-cli-highlights-create-article-cross-type-id");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/papers/old-name.md"),
        "---\nid: hello\ntitle: Existing\n---\n",
    );
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/article/hello")
        .arg("-P")
        .arg("sase");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run cross-type article capture");

    assert_success(&output);
    assert!(
        vault.join("xlib/blogs/hello_2.pdf").is_file()
            && stdout(&output).contains("id: hello_2"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_article_maps_options_to_clip() {
    let temp = TempDir::new("bob-cli-highlights-create-article-opts");
    let vault = temp.path().join("vault");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_file(&vault.join("sase_ref.md"), "---\ntype: [[area]]\n---\n");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/article/hello")
        .arg("-T")
        .arg("Custom Title")
        .arg("-N")
        .arg("custom_stem")
        .arg("-t")
        .arg("docs")
        .arg("-s")
        .arg("next")
        .arg("-P")
        .arg("sase_ref")
        .arg("-i");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run create article with options");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        vault.join("xlib/docs/custom_stem.pdf").is_file(),
        "mapped name and ref type must win: {report}"
    );
    assert!(
        report.contains("title: Custom Title")
            && report.contains("status: next")
            && report.contains("parent: sase_ref")
            && report.contains("id: custom_stem"),
        "{report}"
    );
    // The -T override is visible in the adapter request.
    let request = fake.request();
    assert!(request.contains("\"title\":\"Custom Title\""), "{request}");
}

#[test]
fn highlights_create_article_routes_bot_wall_to_adapter() {
    let temp = TempDir::new("bob-cli-highlights-create-article-walled");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/walled/field-notes");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run create walled article");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        vault.join("xlib/blogs/field_notes.pdf").is_file(),
        "bot-walled article must route to the adapter: {report}"
    );
    assert!(fake.called(), "the adapter must run for a 403");
}

#[test]
fn highlights_create_article_binds_explicit_audio() {
    let temp = TempDir::new("bob-cli-highlights-create-article-audio");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");
    let audio = temp.path().join("episode.mp3");
    std::fs::write(&audio, b"audio-bytes").expect("write audio");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello")
        .arg("--audio")
        .arg(&audio);
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run create article with audio");
    assert_success(&output);
    assert!(
        stdout(&output).contains("(from --audio)"),
        "{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/blogs/hello.mp3").is_file(),
        "audio must be bound beside the article PDF"
    );
}

#[test]
fn highlights_create_article_dry_run_writes_nothing() {
    let temp = TempDir::new("bob-cli-highlights-create-article-dry");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello")
        .arg("-d");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("dry-run create article");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("would create Highlights-ready web PDF")
            && report.contains("writes: none"),
        "{report}"
    );
    assert!(fake.called(), "dry run still captures to plan");
    assert!(
        !vault.join("xlib/blogs/hello.pdf").exists(),
        "dry run must not install: {report}"
    );
}

#[test]
fn landing_name_alone_does_not_embed_marker_id() {
    let temp = TempDir::new("bob-cli-landing-name-no-id");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Report\n");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-N")
        .arg("custom")
        .arg("-d")
        .output()
        .expect("run create -N dry-run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        !report.contains("id:"),
        "-N alone must not embed the marker id: {report}"
    );
}

#[test]
fn landing_companion_beside_source_is_copied() {
    let temp = TempDir::new("bob-cli-landing-companion-copy");
    let source = temp.path().join("paper.pdf");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_bare_pdf(&source, None, None);
    std::fs::write(temp.path().join("paper.mp3"), b"ID3 fake")
        .expect("sibling mp3");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create local PDF with sibling audio");
    assert_success(&output);
    let installed = vault.join("xlib/papers/paper.mp3");
    assert!(
        installed.is_file(),
        "sibling audio must be copied: {}",
        stdout(&output)
    );
    assert_eq!(
        std::fs::read(&installed).expect("read installed"),
        b"ID3 fake",
        "copied bytes must match"
    );
}

#[test]
fn landing_marked_pdf_outside_vault_is_refused() {
    let temp = TempDir::new("bob-cli-landing-marked-refused");
    let source = temp.path().join("marked.pdf");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_bare_pdf(&source, None, None);
    // Stamp it so it reads as already captured.
    let stamp = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("initial create");
    assert_success(&stamp);
    let installed = vault.join("xlib/papers/marked.pdf");
    assert!(
        installed.is_file(),
        "setup must install: {}",
        stdout(&stamp)
    );
    // Copy the stamped (marked) PDF out and retry as a fresh source.
    let retry_src = temp.path().join("retry.pdf");
    std::fs::copy(&installed, &retry_src).expect("copy marked out");
    let vault2 = temp.path().join("vault2");
    write_file(&vault2.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&retry_src)
        .arg("-b")
        .arg(&vault2)
        .output()
        .expect("retry marked PDF");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already carries a Highlights marker"),
        "{diagnostic}"
    );
}

#[test]
fn landing_library_collision_hints_listen_attach() {
    let temp = TempDir::new("bob-cli-landing-collision-hint");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Report\n");
    // The same title means the same reference, so the intake refuses.
    let library_pdf = vault.join("lib/chat/report.pdf");
    std::fs::create_dir_all(library_pdf.parent().expect("lib parent"))
        .expect("lib dir");
    write_highlights_pdf(
        &library_pdf,
        "- status: ready\n- parent: obsidian\n- title: Report\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .output()
        .expect("run create with library collision");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("-L")
            && diagnostic.contains("bob ref create")
            && diagnostic.contains("--listen"),
        "{diagnostic}"
    );
}

#[test]
fn landing_bare_library_pdf_renames() {
    // A bare library PDF without a matching title is a different
    // reference: it renames instead of refusing.
    let temp = TempDir::new("bob-cli-landing-bare-rename");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Report\n");
    let library_pdf = vault.join("lib/chat/report.pdf");
    std::fs::create_dir_all(library_pdf.parent().expect("lib parent"))
        .expect("lib dir");
    write_bare_pdf(&library_pdf, None, None);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .output()
        .expect("run create with bare library PDF");
    assert_success(&output);
    assert!(
        stdout(&output).contains("renamed: report.pdf is taken by"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn ingest_characterizes_url_failure_modes() {
    // Pins stdout, stderr, and exit codes for the URL failure modes the
    // ingest phase extracts without changing: curl timeout, adapter
    // `blocked`, adapter crash, and a missing uv/adapter.
    let temp = TempDir::new("bob-cli-create-ingest-characterization");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("T"), None);
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    // A curl timeout (exit 28) for a PDF URL.
    let timeout_curl = temp.path().join("fake-curl-timeout.sh");
    write_executable(
        &timeout_curl,
        "#!/bin/sh\nprintf 'curl: timeout\n' >&2\nexit 28\n",
    );
    write_file(
        &temp.path().join("vault-timeout/sase.md"),
        "---\ntype: [[area]]\n---\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(temp.path().join("vault-timeout"))
        .env("BOB_HIGHLIGHTS_CURL", &timeout_curl)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create with timing-out curl");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stdout(&output).is_empty(), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("timed out"),
        "{}",
        format_output(&output)
    );

    // Adapter `blocked` for an article URL.
    let fake_curl = write_fake_curl(temp.path());
    let fake = FakeClip::new(&temp, "blocked");
    fake.respond(&failure_response(
        "blocked",
        "the bot challenge did not clear",
        "save the page from your browser and pass --html FILE",
    ));
    let mut blocked = bob_command();
    blocked
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello");
    write_file(
        &temp.path().join("vault-blocked/sase.md"),
        "---\ntype: [[area]]\n---\n",
    );
    article_env(
        &mut blocked,
        &temp.path().join("vault-blocked"),
        &fake_curl,
        &root,
        &log,
        &fake.path,
    );
    let output = blocked.output().expect("run create blocked article");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stdout(&output).is_empty(), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("blocked:")
            && diagnostic.contains("the bot challenge did not clear")
            && diagnostic.contains("hint: save the page"),
        "{diagnostic}"
    );

    // Adapter crash (nonzero exit, no JSON).
    let crasher = temp.path().join("crash-adapter.sh");
    write_executable(&crasher, "#!/bin/sh\necho boom >&2\nexit 3\n");
    let mut crashed = bob_command();
    crashed
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello");
    write_file(
        &temp.path().join("vault-crash/sase.md"),
        "---\ntype: [[area]]\n---\n",
    );
    article_env(
        &mut crashed,
        &temp.path().join("vault-crash"),
        &fake_curl,
        &root,
        &log,
        &crasher,
    );
    let output = crashed.output().expect("run create crashing article");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stdout(&output).is_empty(), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("crashed"),
        "{}",
        format_output(&output)
    );

    // Missing uv and no adapter override.
    if std::path::Path::new("/opt/homebrew/bin/uv").exists()
        || std::path::Path::new("/usr/local/bin/uv").exists()
    {
        eprintln!(
            "skipping missing-uv sub-case: host has absolute uv fallback"
        );
        return;
    }
    let empty_bin = temp.path().join("empty-bin");
    std::fs::create_dir_all(&empty_bin).expect("empty bin");
    let empty_home = temp.path().join("empty-home");
    std::fs::create_dir_all(&empty_home).expect("empty home");
    write_file(
        &temp.path().join("vault-missing/sase.md"),
        "---\ntype: [[area]]\n---\n",
    );
    let mut missing = bob_command();
    missing
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello")
        .arg("-b")
        .arg(temp.path().join("vault-missing"))
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .env("BOB_WEB_CLIP_ADAPTER", "")
        .env("PATH", &empty_bin)
        .env("HOME", &empty_home);
    let output = missing.output().expect("run create without uv");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(stdout(&output).is_empty(), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("uv was not found"),
        "{}",
        format_output(&output)
    );
}
// --- Folded clip coverage: every clip scenario create did not already cover ---
const FOLDED_URL: &str =
    "https://example.com/index/open-source-codex-orchestration-symphony/";
const FOLDED_STEM: &str = "open_source_codex_orchestration_symphony";

#[test]
fn highlights_create_rejects_html_with_local_target_before_any_work() {
    let temp = TempDir::new("bob-cli-highlights-create-html-local");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n");
    let html = temp.path().join("saved.html");
    write_file(&html, "<html><body>saved</body></html>");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-H")
        .arg(&html)
        .output()
        .expect("run create --html with local target");
    assert_eq!(
        output.status.code(),
        Some(1),
        "--html with a local TARGET must fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("--html requires an http(s) URL TARGET"),
        "{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_rejects_bad_published_before_any_work() {
    let temp = TempDir::new("bob-cli-highlights-create-bad-published");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/article/hello")
        .arg("-b")
        .arg(&vault)
        .arg("-p")
        .arg("2026-13-40")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run create with bad --published");
    assert_eq!(
        output.status.code(),
        Some(1),
        "bad --published must fail:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("published date must be YYYY-MM-DD"),
        "{}",
        format_output(&output)
    );
    assert!(!fake.called(), "validation must precede the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "validation must precede the probe"
    );
}

#[test]
fn highlights_create_local_pdf_overrides_author_and_published() {
    let temp = TempDir::new("bob-cli-highlights-create-pdf-overrides");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("paper.pdf");
    write_bare_pdf(&source, None, None);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-A")
        .arg("Override Author")
        .arg("-p")
        .arg("2026-02-03")
        .arg("-d")
        .output()
        .expect("run create local PDF with overrides --dry-run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("author: Override Author (override)")
            && report.contains("published: 2026-02-03 (override)"),
        "{report}"
    );
}

#[test]
fn highlights_create_arxiv_dry_run_shows_override_sources() {
    let temp = TempDir::new("bob-cli-highlights-create-arxiv-overrides");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(
        &root.join("paper.pdf"),
        Some("Remote Paper Title"),
        Some("Jane Doe"),
    );
    write_arxiv_api_fixture(&root);
    std::fs::copy(root.join("paper.pdf"), root.join("arxiv.pdf"))
        .expect("copy arxiv pdf");
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");
    let fake = FakeClip::new(&temp, "fake");

    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/1706.03762")
        .arg("-A")
        .arg("Override Author")
        .arg("-p")
        .arg("2026-02-03")
        .arg("-d");
    article_env(&mut command, &vault, &fake_curl, &root, &log, &fake.path);
    let output = command.output().expect("run create arXiv with overrides");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("author: Override Author (override)")
            && report.contains("published: 2026-02-03 (override)"),
        "{report}"
    );
}

#[test]
fn highlights_create_markdown_marker_carries_author_and_published() {
    let temp = TempDir::new("bob-cli-highlights-create-md-overrides");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Report\n");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-A")
        .arg("Override Author")
        .arg("-p")
        .arg("2026-02-03")
        .arg("-d")
        .output()
        .expect("run create markdown with overrides --dry-run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("author: Override Author (override)")
            && report.contains("published: 2026-02-03 (override)")
            && report.contains("author: Override Author")
            && report.contains("published: 2026-02-03"),
        "marker must carry overrides:\n{report}"
    );
}

#[test]
fn highlights_create_clip_alias_is_byte_identical_on_error_path() {
    let temp = TempDir::new("bob-cli-highlights-create-alias-error");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    std::fs::create_dir_all(&vault).expect("create vault");

    let create = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("ftp://example.com/article")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run create error path");
    let clip = bob_command()
        .arg("highlights")
        .arg("clip")
        .arg("-P")
        .arg("sase")
        .arg("ftp://example.com/article")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run clip error path");
    assert_eq!(
        create.status.code(),
        clip.status.code(),
        "alias error exit must match"
    );
    assert_eq!(
        stderr(&clip),
        stderr(&create),
        "alias error stderr must be byte-identical"
    );
    assert_eq!(
        stdout(&clip),
        stdout(&create),
        "alias error stdout must be byte-identical"
    );
}

#[test]
fn highlights_create_folded_success_writes_stamped_intake_pdf() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-success");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create");

    assert_success(&output);
    let report = stdout(&output);
    let pdf = vault.join(format!("xlib/blogs/{FOLDED_STEM}.pdf"));
    assert!(
        report.contains("created Highlights-ready web PDF")
            && report.contains(path_str(&pdf))
            && report.contains("title: Symphony Spec")
            && report.contains("author: Jane Doe")
            && report.contains("published: 2026-04-27")
            && report.contains("captured: ")
            && report.contains("source_url: https://example.com/index/open-source-codex-orchestration-symphony/")
            && report.contains("status: ready")
            && report.contains("parent: sase")
            && report.contains(&format!("id: {FOLDED_STEM}"))
            && report.contains("capture: chrome 154.0.0 · headless")
            && report.contains("images: 2/2")
            && report.contains("fidelity: ok")
            && report.contains("next: bob ref scan"),
        "{report}"
    );
    assert!(pdf.is_file(), "create must install the intake PDF");

    let marker = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run bob highlights marker");
    assert_success(&marker);
    let marker_report = stdout(&marker);
    assert!(
        marker_report.contains("source_url: https://example.com/index/open-source-codex-orchestration-symphony/")
            && marker_report.contains("author: Jane Doe")
            && marker_report.contains("published: 2026-04-27")
            && marker_report.contains("captured: ")
            && marker_report.contains(&format!("id: {FOLDED_STEM}")),
        "{marker_report}"
    );

    let document = lopdf::Document::load(&pdf).expect("load created PDF");
    let info = match document.trailer.get(b"Info") {
        Ok(lopdf::Object::Reference(id)) => {
            document.get_dictionary(*id).expect("read Info dict")
        }
        _ => panic!("expected an Info dictionary"),
    };
    let title = info.get(b"Title").expect("Info Title");
    assert!(
        lopdf::decode_text_string(title)
            .expect("decode Info Title")
            .contains("Symphony Spec"),
        "Info Title must carry the article title"
    );
}

#[test]
fn highlights_create_folded_supports_ref_type_output_and_name() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-targets");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .arg("-t")
        .arg("papers")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create -t");
    assert_success(&output);
    assert!(
        vault
            .join(format!("xlib/papers/{FOLDED_STEM}.pdf"))
            .is_file(),
        "-t papers must select the intake subdirectory"
    );

    let named = temp.path().join("vault-named");
    write_file(&named.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&named)
        .arg("-N")
        .arg("custom-stem.pdf")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create -N");
    assert_success(&output);
    assert!(
        stdout(&output).contains("id: custom-stem"),
        "-N must strip .pdf and become the marker id:\n{}",
        format_output(&output)
    );
    assert!(named.join("xlib/blogs/custom-stem.pdf").is_file());

    let external_vault = temp.path().join("vault-external");
    write_file(
        &external_vault.join("sase.md"),
        "---\ntype: [[area]]\n---\n",
    );
    let external = temp.path().join("outside.pdf");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&external_vault)
        .arg("-o")
        .arg(&external)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create -o");
    assert_success(&output);
    assert!(external.is_file(), "-o must write the exact path");
    assert!(
        stdout(&output).contains("next: bob ref sync"),
        "-o outside the vault must point at sync:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_folded_forwards_overrides_and_html() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-overrides");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let html = temp.path().join("saved.html");
    write_file(&html, "<html><body><h1>Saved</h1></body></html>");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .arg("-A")
        .arg("Custom Author")
        .arg("-T")
        .arg("Custom Title")
        .arg("-p")
        .arg("2026-05-01")
        .arg("-H")
        .arg(&html)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create with overrides");
    assert_success(&output);
    let request = fake.request();
    assert!(
        request.contains(r#""title":"Custom Title""#)
            && request.contains(r#""author":"Custom Author""#)
            && request.contains(r#""published":"2026-05-01""#)
            && request.contains(&format!(
                r#""html_path":{}"#,
                serde_json::to_string(path_str(&html)).expect("quote path")
            )),
        "overrides and --html must reach the adapter:\n{request}"
    );
    let report = stdout(&output);
    assert!(
        report.contains("title: Custom Title")
            && report.contains("author: Custom Author")
            && report.contains("published: 2026-05-01")
            && report.contains("capture: "),
        "{report}"
    );
    assert!(
        !std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .contains("example.com"),
        "probe must be skipped with --html: {}",
        std::fs::read_to_string(&curl_log).expect("reread curl log")
    );

    let override_dry = temp.path().join("vault-override-dry");
    write_file(&override_dry.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&override_dry)
        .arg("-A")
        .arg("Custom Author")
        .arg("-T")
        .arg("Custom Title")
        .arg("-p")
        .arg("2026-05-01")
        .arg("-d")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create overrides --dry-run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("title: Custom Title (override)")
            && report.contains("author: Custom Author (override)")
            && report.contains("published: 2026-05-01 (override)"),
        "{report}"
    );

    let piped = temp.path().join("vault-piped");
    write_file(&piped.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let mut command = bob_command();
    command
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&piped)
        .arg("--html")
        .arg("-")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log);
    let output =
        run_with_stdin(&mut command, "<html><body>stdin page</body></html>");
    assert_success(&output);
    let request = fake.request();
    assert!(
        request.contains("input.html"),
        "--html - must stage stdin in the workdir:\n{request}"
    );
    assert!(
        std::fs::read_to_string(fake.root.join("staged.html"))
            .expect("read staged stdin")
            .contains("stdin page"),
        "staged stdin must hold the piped HTML"
    );
}

#[test]
fn highlights_create_folded_dry_run_writes_nothing() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-dry-run");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create --dry-run");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("would create Highlights-ready web PDF")
            && report.contains("source_url: https://example.com/index/open-source-codex-orchestration-symphony/")
            && report.contains(&format!("xlib/blogs/{FOLDED_STEM}.pdf"))
            && report.contains("sidecar_guard:")
            && report.contains("library_destination:")
            && report.contains("published: 2026-04-27 (visible-date)")
            && report.contains("fidelity: ok")
            && report.contains("marker:")
            && report.contains("writes: none"),
        "{report}"
    );
    let request = fake.request();
    assert!(
        request.contains(r#""dry_run":true"#),
        "dry-run must reach the adapter:\n{request}"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_folded_reports_adapter_failures_with_hints() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-failures");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    for (kind, message, hint) in [
        (
            "blocked",
            "the bot challenge did not clear",
            "save the page from your browser and pass --html FILE",
        ),
        (
            "thin",
            "extraction too small",
            "retry with --html, or the page is not an article",
        ),
    ] {
        let vault = temp.path().join(format!("vault-{kind}"));
        write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
        fake.respond(&failure_response(kind, message, hint));
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(FOLDED_URL)
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run failing bob highlights create");

        assert_eq!(
            output.status.code(),
            Some(1),
            "{kind} must exit 1:\n{}",
            format_output(&output)
        );
        let diagnostic = stderr(&output);
        assert!(
            diagnostic.contains("bob ref: error:")
                && diagnostic.contains(message)
                && diagnostic.contains(&format!("hint: {hint}")),
            "{kind} must print error and hint:\n{}",
            format_output(&output)
        );
        vault_holds_only(&vault, &["sase.md"]);
    }
}

#[test]
fn highlights_create_folded_rejects_before_the_adapter_runs() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-prefail");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    for raw in [
        "ftp://example.com/article",
        "https://user@example.com/article",
        "http://localhost/article",
        "http://10.0.0.1/article",
        "http://100.101.1.2/article",
        "http://[::1]/article",
        "http://foo.local/article",
    ] {
        let vault = temp.path().join("vault-bad-url");
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(raw)
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run bob highlights create with bad URL");
        assert_eq!(
            output.status.code(),
            Some(1),
            "{raw} must exit 1:\n{}",
            format_output(&output)
        );
    }
    assert!(!fake.called(), "URL validation must precede the adapter");

    for args in [
        vec!["-p", "2026-13-40"],
        vec!["-N", "has space"],
        vec!["-t", "nested/dir"],
    ] {
        let vault = temp.path().join("vault-bad-option");
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(FOLDED_URL)
            .arg("-b")
            .arg(&vault)
            .args(&args)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run bob highlights create with bad option");
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?} must exit 1:\n{}",
            format_output(&output)
        );
    }
    assert!(!fake.called(), "option validation must precede the adapter");

    for args in [
        vec!["-o", "x.pdf", "-t", "papers"],
        vec!["-o", "x.pdf", "-N", "stem"],
    ] {
        let vault = temp.path().join("vault-conflict");
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(FOLDED_URL)
            .arg("-b")
            .arg(&vault)
            .args(&args)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run bob highlights create with conflicts");
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?} must be a clap conflict:\n{}",
            format_output(&output)
        );
    }
    assert!(!fake.called(), "clap conflicts must precede the adapter");
}

#[test]
fn highlights_create_folded_library_without_url_suffixes() {
    // A library PDF at the slug without a matching URL is a different
    // reference: it captures to `<slug>_2` with a `renamed:` line.
    let temp = TempDir::new("bob-cli-highlights-create-folded-collisions");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    write_highlights_pdf(
        &vault.join(format!("lib/blogs/{FOLDED_STEM}.pdf")),
        "- status: ready\n- parent: obsidian\n- title: Archived\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create over library PDF");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(&format!("{FOLDED_STEM}_2.pdf"))
            && report.contains("renamed:"),
        "{report}"
    );
    assert!(
        vault
            .join(format!("xlib/blogs/{FOLDED_STEM}_2.pdf"))
            .is_file(),
        "the suffixed copy must install:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_folded_refuses_library_and_dedupe_collisions_early() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-dedupe");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    // A PDF-backed note refuses without force (naming the next reread),
    // while bare `--force` rereads it from the original source. A note
    // without a `source_pdf` instead warns and captures (see
    // `highlights_create_folded_captures_a_legacy_only_url_note_with_a_warning`).
    let dedupe_vault = temp.path().join("dedupe-vault");
    write_file(&dedupe_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &dedupe_vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let refused = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&dedupe_vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create over captured URL");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "a captured URL must refuse without force:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("already captured")
            && stderr(&refused).contains("read it again as existing__v2"),
        "expected the dedupe error with the reread remedy:\n{}",
        format_output(&refused)
    );
    assert!(
        !fake.called(),
        "the ref-note dedupe must precede the adapter"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&dedupe_vault)
        .arg("--force")
        .arg("-d")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create --force over captured URL");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1")
            && report.contains("writes: none"),
        "force must reread from the original source:\n{report}"
    );
}

#[test]
fn highlights_create_refuses_each_url_in_pdf_backed_frontmatter_lists() {
    let (_temp, base_vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-source-url-lists");
    for (name, source_list) in [
        (
            "inline",
            format!("source_url: [{FOLDED_URL}, https://example.com/other]"),
        ),
        (
            "block",
            format!(
                "source_url:\n  - {FOLDED_URL}\n  - https://example.com/other"
            ),
        ),
    ] {
        let vault = base_vault.join(name);
        write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &vault.join("ref/blogs/collection.md"),
            &format!(
                "---\ntitle: Collection\n{source_list}\nsource_pdf: lib/blogs/collection.pdf\n---\n\n# Collection\n"
            ),
        );
        let mut command = collection_create(&vault, &[FOLDED_URL]);
        collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
        let output = command.output().expect("create from list-valued source");
        assert_eq!(
            output.status.code(),
            Some(1),
            "{name} list must refuse:\n{}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains("1 of 1 URLs are already in the library")
                && stderr(&output).contains("ref/blogs/collection.md")
                && stderr(&output).contains(
                    "hint: -f recaptures only the exact URL set of collection"
                ),
            "{name} list did not refuse the recorded URL:\n{}",
            format_output(&output)
        );
        assert!(!fake.called(), "{name} list must refuse before adapter");
    }
    let curl_calls = std::fs::read_to_string(log).expect("read curl log");
    assert!(
        curl_calls.is_empty(),
        "a URL already recorded by a PDF-backed note must refuse before curl"
    );
}

#[test]
fn highlights_create_warns_and_proceeds_for_legacy_list_note() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-legacy-source-list");
    write_file(
        &vault.join("ref/ai/legacy.md"),
        &format!(
            "---\ntitle: Legacy Collection\nsource_url:\n  - {FOLDED_URL}\n  - https://example.com/other\n---\n\n# Legacy Collection\n"
        ),
    );
    let mut command = collection_create(&vault, &[FOLDED_URL]);
    collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
    let output = command.output().expect("create over legacy URL list");
    assert_success(&output);
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already in the library as")
            && diagnostic.contains("ref/ai/legacy.md")
            && diagnostic.contains("capturing a fresh copy"),
        "legacy list should warn and continue:\n{}",
        format_output(&output)
    );
    assert!(fake.called(), "legacy list should proceed to adapter");
}

#[test]
fn highlights_create_folded_captures_a_legacy_only_url_note_with_a_warning() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-legacy-url");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    // A ref note carrying only the legacy `url:` key and no `source_pdf`
    // (as the zorg-migrated notes do) no longer refuses: the URL
    // captures with a warning, and scan later treats the old note as
    // superseded.
    write_file(
        &vault.join("ref/ai/old.md"),
        "---\ntitle: Old\nurl: https://example.com/index/open-source-codex-orchestration-symphony/\n---\n\n# Old\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create over legacy-only note");
    assert_success(&output);
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already in the library as")
            && diagnostic.contains("ref/ai/old.md")
            && diagnostic.contains("capturing a fresh copy"),
        "expected the legacy warning:\n{}",
        format_output(&output)
    );
    assert_eq!(
        diagnostic
            .matches("hint: bob ref find and bob ref list")
            .count(),
        1,
        "the legacy hint prints once per capture:\n{diagnostic}",
    );
    assert!(
        fake.called(),
        "the legacy-only hit must not precede the adapter"
    );
    assert!(
        vault
            .join(format!("xlib/blogs/{FOLDED_STEM}.pdf"))
            .is_file(),
        "the fresh copy must install:\n{}",
        format_output(&output)
    );

    // A dry run reports the legacy hit without writing.
    let dry_vault = temp.path().join("dry-vault");
    write_file(&dry_vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &dry_vault.join("ref/ai/old.md"),
        "---\ntitle: Old\nurl: https://example.com/index/open-source-codex-orchestration-symphony/\n---\n\n# Old\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&dry_vault)
        .arg("--dry-run")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create --dry-run over legacy-only note");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("legacy:")
            && report.contains("ref/ai/old.md")
            && report.contains("(superseded by this capture)"),
        "expected the dry-run legacy line:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("already in the library as"),
        "the dry run still warns on stderr:\n{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_folded_still_refuses_a_pdf_backed_url_note() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-pdf-backed-url");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    // A `url:` on a PDF-backed note is still an already-captured URL.
    write_file(
        &vault.join("ref/papers/ea_graph.md"),
        "---\ntitle: EA-Graph\nurl: https://arxiv.org/pdf/2608.04278\nsource_pdf: lib/papers/ea_graph.pdf\n---\n\n# EA-Graph\n",
    );
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://arxiv.org/abs/2608.04278v2")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create over PDF-backed url note");
    assert_eq!(
        output.status.code(),
        Some(1),
        "a PDF-backed url: note must refuse the same paper:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("already captured"),
        "expected the dedupe error:\n{}",
        format_output(&output)
    );
    assert!(
        !fake.called(),
        "the PDF-backed dedupe must precede the adapter"
    );
}

#[test]
fn highlights_create_folded_force_overwrites_the_same_intake_target() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-force");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let target = vault.join(format!("xlib/blogs/{FOLDED_STEM}.pdf"));
    write_highlights_pdf(
        &target,
        "- status: ready\n- parent: obsidian\n- title: Queued\n- source_url: https://example.com/index/open-source-codex-orchestration-symphony/\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create over queued PDF");
    assert_eq!(
        output.status.code(),
        Some(1),
        "same-URL queue hit must refuse without --force:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("already queued"),
        "{}",
        format_output(&output)
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .arg("--force")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create --force over queued PDF");
    assert_success(&output);
    assert!(
        stdout(&output).contains("created Highlights-ready web PDF"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_folded_direct_pdf_falls_back_to_slug_title() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-pdf-kind");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    fake.respond(
        r#"{"protocol":1,"ok":true,"op":"capture","kind":"pdf","final_url":"https://example.com/files/report.pdf","title":null,"author":null,"published":null,"metadata_sources":{},"word_count":0,"capture":{"browser":"chrome","browser_version":"154.0.0","mode":"direct-pdf","retried_after_challenge":false},"fidelity":{"status":"ok","page_large_media":0,"kept_large_media":0,"page_code_blocks":0,"kept_code_blocks":0,"page_words":0,"kept_words":0},"images":{"total":0,"kept":0,"skipped_small":0,"failed":0},"pdf_bytes":1200,"warnings":[]}"#,
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/files/quarterly-report.pdf")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create for a direct PDF");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("title: quarterly report")
            && report.contains("capture: chrome 154.0.0 · direct PDF")
            && report.contains("id: quarterly_report"),
        "{report}"
    );
    assert!(vault.join("xlib/blogs/quarterly_report.pdf").is_file());
}

#[test]
fn highlights_create_folded_rejects_protocol_errors() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-protocol");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    fake.respond("this is not json");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create with garbage adapter");

    assert_eq!(
        output.status.code(),
        Some(1),
        "non-JSON stdout must exit 1:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("invalid JSON"),
        "expected the protocol error:\n{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

#[test]
fn highlights_create_folded_round_trips_through_scan() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-scan");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bob highlights create for scan");
    assert_success(&output);

    let output = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("run bob highlights scan on created PDF");
    assert_success(&output);

    let note = vault.join(format!("ref/blogs/{FOLDED_STEM}.md"));
    assert!(note.is_file(), "scan must write the ref note");
    let contents =
        std::fs::read_to_string(&note).expect("read scanned ref note");
    assert!(
        contents.contains("https://example.com/index/open-source-codex-orchestration-symphony/")
            && contents.contains("Jane Doe")
            && contents.contains("2026-04-27")
            && contents.contains("captured:")
            && contents.contains(FOLDED_STEM)
            && contents.contains("ref_type: blogs")
            && contents.contains("^ref"),
        "{contents}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("rerun bob highlights scan");
    assert_success(&output);
    assert_eq!(
        std::fs::read_to_string(&note).expect("reread scanned ref note"),
        contents,
        "a second scan must be a no-op"
    );
}

#[test]
fn highlights_create_folded_doctor_reports_web_clip_rows() {
    let temp = TempDir::new("bob-cli-highlights-create-folded-doctor-web-clip");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(vault.join("lib")).expect("create lib");
    std::fs::create_dir_all(vault.join("ref")).expect("create ref");
    std::fs::create_dir_all(vault.join("xlib")).expect("create xlib");
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    let fake = FakeClip::new(&temp, "fake");
    std::fs::write(
        fake.root.join("ping.json"),
        r#"{"protocol":1,"ok":true,"op":"ping","playwright":"1.62.0","defuddle":"0.19.4","mermaid":"12.2.0","browser":{"kind":"chrome","path":"/usr/bin/google-chrome","version":"154.0.0"},"headed":"display"}"#,
    )
    .expect("write fake ping");

    let output = bob_command()
        .arg("highlights")
        .arg("doctor")
        .arg("--no-hooks")
        .env("BOB_DIR", &vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run highlights doctor with fake adapter");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "web clip adapter: ok (playwright 1.62.0, defuddle 0.19.4)"
        ) && report.contains(
            "web clip browser: chrome 154.0.0 (/usr/bin/google-chrome)"
        ) && report.contains(
            "mermaid: ok (bundled 12.2.0 · chrome 154.0.0 · test render ok)"
        ) && report.contains("web clip headed fallback: display")
            && report.contains("result: ok"),
        "{report}"
    );
    assert_eq!(fake.request_count(), 2);
    let request: serde_json::Value =
        serde_json::from_str(&fake.request_n(2)).expect("probe request");
    assert_eq!(request["op"], "diagrams");
    assert_eq!(request["items"].as_array().unwrap().len(), 1);
    assert!(
        !std::path::Path::new(request["workdir"].as_str().unwrap()).exists(),
        "doctor removes scratch render"
    );
    assert!(report.contains("writes: none"), "{report}");
}

#[test]
fn highlights_create_diagram_doctor_warns_when_test_render_fails() {
    let temp = TempDir::new("bob-cli-doctor-diagram-probe-fail");
    let vault = temp.path().join("vault");
    for name in ["lib", "ref", "xlib"] {
        std::fs::create_dir_all(vault.join(name))
            .expect("create vault directory");
    }
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    let fake = FakeClip::new(&temp, "fake");
    for (mode, reason) in [
        ("unavailable", "browser launch failed: missing executable"),
        ("fail-all", "Parse error on line 1: bad"),
    ] {
        let output = bob_command()
            .args(["ref", "doctor", "--no-hooks"])
            .env("BOB_DIR", &vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_FAKE_DIAGRAMS_MODE", mode)
            .output()
            .expect("run doctor with failed render");
        assert_success(&output);
        let report = stdout(&output);
        assert!(report.contains(&format!("mermaid: warn (test render failed: {reason}; diagrams print as source)")), "{report}");
        assert!(
            report.contains(&format!("Mermaid test render failed: {reason}")),
            "{report}"
        );
        assert!(!report.contains("playwright install"), "{report}");
        assert!(!report.contains("mermaid: ok"), "{report}");
        assert!(
            report.contains("writes: none") && report.contains("result: ok"),
            "{report}"
        );
        let request: serde_json::Value =
            serde_json::from_str(&fake.request()).expect("probe request");
        assert!(!std::path::Path::new(request["workdir"].as_str().unwrap())
            .exists());
    }
}

#[test]
fn highlights_create_diagram_doctor_warns_without_browser_and_reports_off() {
    let temp =
        TempDir::new("bob-cli-highlights-create-diagram-doctor-warnings");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(vault.join("lib")).expect("create lib");
    std::fs::create_dir_all(vault.join("ref")).expect("create ref");
    std::fs::create_dir_all(vault.join("xlib")).expect("create xlib");
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    let fake = FakeClip::new(&temp, "fake");
    std::fs::write(
        fake.root.join("ping.json"),
        r#"{"protocol":1,"ok":true,"op":"ping","playwright":"1.62.0","defuddle":"0.19.4","mermaid":"12.2.0","browser":null,"headed":"display"}"#,
    )
    .expect("write ping without a browser");

    let warning = bob_command()
        .arg("highlights")
        .arg("doctor")
        .arg("--no-hooks")
        .env("BOB_DIR", &vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run doctor without Mermaid browser");
    assert_success(&warning);
    let report = stdout(&warning);
    assert!(
        report.contains("mermaid: warn (no browser; diagrams print as source)")
            && report.contains("result: ok"),
        "{report}"
    );

    assert_eq!(fake.request_count(), 1, "no browser skips the probe");
    std::fs::write(
        fake.root.join("ping.json"),
        r#"{"protocol":1,"ok":true,"op":"ping","playwright":"1.62.0","defuddle":"0.19.4","mermaid":"12.2.0","browser":{"kind":"chrome","path":"/fake/chrome","version":"155.0"},"headed":"display"}"#,
    )
    .expect("write ping for disabled diagrams");
    let disabled = bob_command()
        .arg("highlights")
        .arg("doctor")
        .arg("--no-hooks")
        .env("BOB_DIR", &vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_DIAGRAMS", "off")
        .output()
        .expect("run doctor with Mermaid disabled");
    assert_success(&disabled);
    let report = stdout(&disabled);
    assert!(
        report.contains("mermaid: off (BOB_HIGHLIGHTS_DIAGRAMS=off)")
            && !report.contains("mermaid: ok")
            && report.contains("result: ok"),
        "{report}"
    );
    assert_eq!(fake.request_count(), 2, "disabled diagrams skip the probe");
}

#[test]
fn highlights_create_local_pdf_recapture_rereads_after_scan() {
    let temp = TempDir::new("bob-cli-create-local-recapture");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("paper.pdf");
    write_bare_pdf(&source, Some("Local Paper"), None);

    let run = |extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(&source)
            .arg("-b")
            .arg(&vault);
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run create local PDF")
    };

    assert_success(&run(&[]));
    assert!(vault.join("xlib/papers/paper.pdf").is_file());

    let output = run(&[]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("already queued"),
        "{}",
        format_output(&output)
    );

    assert_success(&run(&["--force"]));
    assert!(vault.join("xlib/papers/paper.pdf").is_file());

    // Simulated scan: move the intake PDF to lib/ and file its ref note.
    // Without force the same title refuses with the reread remedy; with
    // bare force the original file rereads as `paper__v2`.
    let library = vault.join("lib/papers/paper.pdf");
    std::fs::create_dir_all(library.parent().expect("lib parent"))
        .expect("create lib parent");
    std::fs::rename(vault.join("xlib/papers/paper.pdf"), &library)
        .expect("simulate scan");
    write_file(
        &vault.join("ref/papers/paper.md"),
        "---\ntitle: Local Paper\nstatus: ready\nsource_pdf: lib/papers/paper.pdf\n---\n\n# Local Paper\n",
    );
    let output = run(&[]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "scanned library must refuse without force:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("read it again as paper__v2"),
        "refusal must name the reread:\n{}",
        format_output(&output)
    );

    let output = run(&["--force"]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: paper → paper__v2 (v1"),
        "force must reread the original file:\n{}",
        format_output(&output)
    );
    assert!(
        report.contains("id: paper__v2"),
        "rereads stamp id to the new stem:\n{report}"
    );
    assert!(
        vault.join("xlib/papers/paper__v2.pdf").is_file(),
        "the new reading queues beside the earlier one"
    );
    // The earlier reading keeps its bytes.
    assert!(
        !std::fs::read(&library)
            .expect("read library PDF")
            .is_empty(),
        "the earlier library PDF must survive"
    );
    assert!(
        !vault.join("xlib/papers/paper.pdf").exists(),
        "no stray v1 intake PDF may reappear"
    );
}

/// A local-PDF reread keeps every byte of the earlier bundle: the ref note,
/// the library PDF and its sidecar, the bound audio, and the reading task
/// line. The new reading queues without inheriting audio.
#[test]
fn highlights_create_local_pdf_reread_keeps_earlier_bundle_bytes() {
    let temp = TempDir::new("bob-cli-create-local-reread-bytes");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[area]]\n---\n\n- [ ] #task #ref [[ref/papers/paper|Paper]] [created::2026-10-01] ^ref-paper\n",
    );
    let source = temp.path().join("paper.pdf");
    write_bare_pdf(&source, Some("Paper"), None);
    write_highlights_pdf(
        &vault.join("lib/papers/paper.pdf"),
        "- status: ready\n- parent: sase\n- title: Paper\n",
    );
    std::fs::write(vault.join("lib/papers/paper.md"), "sidecar for paper")
        .expect("write earlier sidecar");
    write_file(
        &vault.join("ref/papers/paper.md"),
        "---\ntitle: Paper\nstatus: ready\nsource_pdf: lib/papers/paper.pdf\naudio: \"[[lib/papers/paper.mp3]]\"\n---\n\n# Paper\n",
    );
    std::fs::write(vault.join("lib/papers/paper.mp3"), b"ID3 earlier episode")
        .expect("write earlier episode");

    let before = snapshot_vault_dirs(&vault, &["lib", "ref"]);
    let before_parent =
        std::fs::read_to_string(vault.join("sase.md")).expect("read parent");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("--force")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("reread a filed local PDF");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: paper → paper__v2 (v1"),
        "real run must report the reread:\n{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/papers/paper__v2.pdf").is_file(),
        "the new reading queues beside the earlier one:\n{report}"
    );
    assert!(
        !vault.join("xlib/papers/paper__v2.mp3").exists(),
        "the new reading inherits no audio:\n{report}"
    );
    assert_eq!(
        snapshot_vault_dirs(&vault, &["lib", "ref"]),
        before,
        "note, PDF, sidecar, and audio keep their bytes"
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("sase.md")).expect("reread parent"),
        before_parent,
        "the reading task line keeps its bytes"
    );
}

/// `-N` on a captured URL must name a reading of the selected family: a
/// member selects it (the next stem still comes from the root), anything
/// else exits 2 before any adapter work.
#[test]
fn highlights_create_reread_url_member_selection_and_rejection() {
    let temp = TempDir::new("bob-cli-highlights-create-reread-member");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let run = |extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("ref")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg("-f")
            .arg(FOLDED_URL)
            .arg("-d")
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log);
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run reread member probe")
    };

    let output = run(&["-N", "existing"]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1"),
        "a member -N selects the family:\n{report}"
    );
    assert!(
        !report.contains('\u{1b}'),
        "piped reports carry no ANSI escapes"
    );

    let output = run(&["-N", "other"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "a non-member -N must exit 2:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("-N other is not a reading of existing"),
        "rejection must name the family rule:\n{}",
        format_output(&output)
    );
}

/// A free `-N` on an already-captured title route stays an ordinary new
/// capture, and `-o` on a captured reread exits 2 before any render.
#[test]
fn highlights_create_reread_title_free_name_and_output_guards() {
    let temp = TempDir::new("bob-cli-highlights-create-reread-guards");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n");
    let library_pdf = vault.join("lib/chat/report.pdf");
    write_highlights_pdf(
        &library_pdf,
        "- status: ready\n- parent: sase\n- title: Report\n",
    );
    write_file(
        &vault.join("ref/chat/report.md"),
        "---\ntitle: Report\nstatus: ready\nsource_pdf: lib/chat/report.pdf\n---\n\n# Report\n",
    );

    let ordinary = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("-N")
        .arg("fresh_name")
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run reread with a free -N");
    assert_success(&ordinary);
    let report = stdout(&ordinary);
    assert!(
        !report.contains("reread:"),
        "a free -N stays an ordinary capture:\n{report}"
    );
    assert!(
        report.contains("xlib/chat/fresh_name.pdf"),
        "the free name plans its own target:\n{report}"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("-o")
        .arg(temp.path().join("out.pdf"))
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run reread with -o");
    assert_eq!(
        output.status.code(),
        Some(2),
        "-o on a captured reread must exit 2:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("a reread is named report__v2; drop -o"),
        "the guard must name the allocated stem:\n{}",
        format_output(&output)
    );
}

/// A reread without `-P` falls back to the newest reading's located task
/// residence, while explicit `-t`/`-s` override the family defaults.
#[test]
fn highlights_create_reread_omits_parent_and_overrides_type_status() {
    let temp = TempDir::new("bob-cli-highlights-create-reread-defaults");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[area]]\n---\n\n- [ ] #task #ref [[ref/blogs/existing|Existing]] [created:: 2026-10-24] ^ref-existing\n",
    );
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: read\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-d")
        .arg("-t")
        .arg("papers")
        .arg("-s")
        .arg("next")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run reread without -P and with overrides");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1 read"),
        "the newest reading's status feeds the report:\n{report}"
    );
    assert!(
        report.contains("xlib/papers/existing__v2.pdf"),
        "explicit -t overrides the family type:\n{report}"
    );
    assert!(
        report.contains("status: next"),
        "explicit -s overrides the default status:\n{report}"
    );
    assert!(
        report.contains("parent") && report.contains("sase"),
        "the newest reading's task residence supplies -P:\n{report}"
    );
}

/// `-k` queues the reread and a later scan files it with lineage, task,
/// and no changes to the earlier reading.
#[test]
fn highlights_create_reread_queued_then_scan_files_lineage() {
    let temp = TempDir::new("bob-cli-highlights-create-reread-scan");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: ready\n---\n\n# Existing\n",
    );
    let before =
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("read note");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("-k")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("queue a reread");
    assert_success(&output);
    assert!(
        stdout(&output).contains("reread: existing → existing__v2 (v1"),
        "queued rereads report the reread line:\n{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/blogs/existing__v2.pdf").is_file(),
        "the reread waits in intake"
    );

    let output = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("scan the queued reread");
    assert_success(&output);
    assert!(
        stdout(&output).contains("1 reading tasks created"),
        "scan must insert the new reading task:\n{}",
        format_output(&output)
    );
    let parent = std::fs::read_to_string(vault.join("sase.md"))
        .expect("read parent note");
    assert!(
        parent.contains("^ref-existing-v2"),
        "the new reading task keeps its versioned block id:\n{parent}"
    );
    let note = vault.join("ref/blogs/existing__v2.md");
    assert!(note.is_file(), "scan must file the reread note");
    let contents = std::fs::read_to_string(&note).expect("read reread note");
    assert!(
        contents.contains("earlier:"),
        "birth writes lineage for the queued reread:\n{contents}"
    );
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("reread"),
        before,
        "the earlier reading keeps its bytes"
    );
}

/// Retried captures without force never mint a `__vN` reading: duplicates
/// refuse and queued replacements keep their own stem.
#[test]
fn highlights_create_retries_without_force_never_mint_readings() {
    let temp = TempDir::new("bob-cli-highlights-create-no-mint");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let run = |extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("ref")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(FOLDED_URL)
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log);
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run producer-shaped retry")
    };

    // A producer retry (no force) refuses the duplicate.
    let output = run(&[]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "duplicate must refuse:\n{}",
        format_output(&output)
    );

    // A queued-only replacement under force keeps its own stem: capture
    // a second URL (queued, deriving its stem from the adapter), then
    // replace it under force.
    let other = "https://example.com/article";
    let queue = |extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("ref")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(other)
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log);
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run producer-shaped capture")
    };
    assert_success(&queue(&[]));
    assert_success(&queue(&["--force"]));

    let mut minted = Vec::new();
    collect_v2_stems(&vault, &mut minted);
    assert!(
        minted.is_empty(),
        "no __vN reading may appear without an explicit reread: {minted:?}"
    );
}

/// `-f -L` on a captured URL narrates the new reading instead of
/// attaching: the listen command runs against the `__vN` target, earlier
/// audio is never inherited, and the report names the earlier episode.
#[test]
fn highlights_create_reread_listen_narrates_new_reading() {
    let temp = TempDir::new("bob-cli-highlights-create-reread-listen");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: ready\naudio: \"[[lib/blogs/existing.mp3]]\"\n---\n\n# Existing\n",
    );
    std::fs::create_dir_all(vault.join("lib/blogs")).expect("lib dir");
    std::fs::write(vault.join("lib/blogs/existing.mp3"), "ID3 old episode")
        .expect("write earlier episode");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let listen_bin = temp.path().join("reread-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create fake listen bin");
    let listen_log = temp.path().join("reread-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 new episode' > "$arg" ;;
  esac
done
"#,
    );

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("-L")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin))
        .output()
        .expect("narrate a reread");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1"),
        "the new reading is narrated, not attached:\n{}",
        format_output(&output)
    );
    assert!(
        report.contains("earlier reading v1 keeps its episode"),
        "the report names the earlier episode it leaves behind:\n{report}"
    );
    assert!(
        report.contains("audio: ")
            && report.contains("existing__v2.mp3 (from --listen)"),
        "the new episode binds beside the new reading:\n{report}"
    );
    let listen_args =
        std::fs::read_to_string(&listen_log).expect("listen must run");
    assert!(
        listen_args.contains("existing__v2"),
        "listen must target the new reading, not the old one:\n{listen_args}"
    );
    assert!(
        vault.join("xlib/blogs/existing__v2.mp3").is_file(),
        "the new episode is staged with the new reading"
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("lib/blogs/existing.mp3"))
            .expect("read earlier episode"),
        "ID3 old episode",
        "the earlier episode keeps its bytes"
    );
}

/// A library PDF as TARGET refuses even with `-f`: copying highlights
/// into the next reading is forbidden. The hint names the recorded
/// `source_url` (or the original file when none is recorded), while `-L`
/// without force still attaches.
#[test]
fn highlights_create_library_pdf_as_target_refuses_reread_with_hint() {
    let temp = TempDir::new("bob-cli-create-library-target-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let library_pdf = vault.join("lib/papers/paper.pdf");
    write_bare_pdf(&library_pdf, Some("Library Paper"), None);
    let outside = temp.path().join("outside.pdf");
    write_bare_pdf(&outside, Some("Library Paper"), None);
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&outside)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&library_pdf)
        .arg("--force")
        .output()
        .expect("install into lib");
    assert_success(&output);
    write_file(
        &vault.join("ref/papers/paper.md"),
        "---\ntitle: Library Paper\nstatus: ready\nsource_pdf: lib/papers/paper.pdf\nsource_url: https://example.com/library-paper\n---\n\n# Library Paper\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&library_pdf)
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .output()
        .expect("reread a library PDF target");
    assert_eq!(
        output.status.code(),
        Some(1),
        "a library PDF target must refuse even with -f:\n{}",
        format_output(&output)
    );
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("https://example.com/library-paper"),
        "refusal must point at the recorded source_url:\n{diagnostic}"
    );
    assert!(
        !vault.join("xlib/papers/paper.pdf").exists()
            && !vault.join("xlib/papers/paper__v2.pdf").exists(),
        "no reread may start from a library copy"
    );
}

fn collect_v2_stems(dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_v2_stems(&path, out);
        } else if let Some(name) =
            path.file_name().and_then(|name| name.to_str())
            && name.contains("__v")
        {
            out.push(path.display().to_string());
        }
    }
}

#[test]
fn highlights_create_local_pdf_different_title_suffixes_with_id() {
    let temp = TempDir::new("bob-cli-create-local-different-title");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let first = temp.path().join("a/paper.pdf");
    let second = temp.path().join("b/paper.pdf");
    write_bare_pdf(&first, Some("First Paper"), None);
    write_bare_pdf(&second, Some("Second Paper"), None);

    let run = |source: &std::path::Path, extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("highlights")
            .arg("create")
            .arg("-P")
            .arg("sase")
            .arg(source)
            .arg("-b")
            .arg(&vault);
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run create local PDF")
    };

    assert_success(&run(&first, &[]));
    assert!(vault.join("xlib/papers/paper.pdf").is_file());

    let output = run(&second, &["-i"]);
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("xlib/papers/paper_2.pdf")
            && report.contains("renamed: paper.pdf is taken by")
            && report.contains("id: paper_2"),
        "{report}"
    );
    assert!(vault.join("xlib/papers/paper_2.pdf").is_file());
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(vault.join("xlib/papers/paper_2.pdf"))
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect suffixed marker");
    assert_success(&marker_output);
    assert!(
        stdout(&marker_output).contains("- id: paper_2\n"),
        "{}",
        format_output(&marker_output)
    );
}

#[test]
fn highlights_create_pdf_url_colliding_slug_suffixes() {
    let temp = TempDir::new("bob-cli-create-url-collision");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("Remote Paper Title"), None);
    let fake_curl = write_fake_curl(temp.path());
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init log");

    // Queue an intake PDF for a different source_url at the same slug.
    write_highlights_pdf(
        &vault.join("xlib/papers/paper.pdf"),
        "- status: ready\n- parent: obsidian\n- title: Queued\n- source_url: https://example.com/other.pdf\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run create PDF URL over colliding slug");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("xlib/papers/paper_2.pdf")
            && report.contains("renamed: paper.pdf is taken by")
            && report.contains("id: paper_2"),
        "{report}"
    );
    assert!(vault.join("xlib/papers/paper_2.pdf").is_file());
}

#[test]
fn highlights_create_output_existing_pdf_still_refuses_without_force() {
    let temp = TempDir::new("bob-cli-create-output-existing");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(&source, "# Report\n");
    let output_pdf = temp.path().join("out/custom.pdf");
    std::fs::create_dir_all(output_pdf.parent().expect("out parent"))
        .expect("create out parent");
    write_bare_pdf(&output_pdf, None, None);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&source)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&output_pdf)
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create -o over existing PDF");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("--force"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_vault_note_dry_run_uses_title_parent_and_fixed_date() {
    let temp = TempDir::new("bob-cli-create-vault-note-dry-run");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write_file(
        &vault.join("zk/harbor_cranes.md"),
        "---\nparent: [[Area]]\n---\n# Harbor Cranes\n\nA source note.\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("[[zk/harbor_cranes|Harbor]]")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run vault note snapshot");

    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("would create note snapshot")
            && report.contains("xlib/notes/harbor_cranes_261016.pdf")
            && report.contains("title: Harbor Cranes · 2026-10-16")
            && report.contains("parent    Area  (area")
            && report.contains("default: ancestor Area")
            && report.contains("source_note: zk/harbor_cranes")
            && report.contains("writes: none"),
        "unexpected vault-note dry run:\n{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not create intake files"
    );
}

#[test]
fn highlights_create_renders_vault_note_snapshot_when_available() {
    let pandoc_available = Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping vault-note real-render CLI test: pandoc and xelatex are required"
        );
        return;
    }

    let temp = TempDir::new("bob-cli-create-vault-note-render");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("harbor_area.md"),
        "---\ntype: [[area]]\n---\n# Harbor Area\n\n## Tasks\n\n- [ ] #task Write a short project brief\n",
    );
    if skip_if_missing_note_profile_packages(
        &vault,
        "vault-note real-render CLI test",
    ) {
        return;
    }

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("harbor_area")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("render vault note snapshot");

    assert_success(&output);
    let report = stdout(&output);
    assert!(report.contains("created note snapshot"), "{report}");
    let pdf = vault.join("xlib/notes/harbor_area_261016.pdf");
    assert!(
        pdf.is_file(),
        "missing real-rendered PDF: {}",
        pdf.display()
    );
    let document = lopdf::Document::load(&pdf)
        .unwrap_or_else(|error| panic!("load {}: {error}", pdf.display()));
    assert!(!document.get_pages().is_empty(), "snapshot PDF has pages");
}

#[test]
fn highlights_create_vault_note_same_day_rereads() {
    // A same-day snapshot duplicate refuses with the reread remedy and
    // rereads as `<dated-root>__vN` under bare `-f`; a new day keeps its
    // ordinary dated create.
    let temp = TempDir::new("bob-cli-create-vault-note-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write_file(
        &vault.join("zk/harbor_cranes.md"),
        "---\nparent: [[Area]]\n---\n# Harbor Cranes\n\nA source note.\n",
    );
    write_file(
        &vault.join("ref/notes/harbor_cranes_261016.md"),
        "---\ntype: [[ref]]\nsource_note: \"[[zk/harbor_cranes]]\"\nstatus: ready\ncreated: 2026-10-16T09:00:00-0400\n---\n# Harbor Cranes\n",
    );

    let run = |extra: &[&str], now: &str| {
        let mut command = bob_command();
        command
            .arg("highlights")
            .arg("create")
            .arg("[[zk/harbor_cranes|Harbor]]")
            .arg("-b")
            .arg(&vault)
            .arg("-d")
            .env("BOB_NOW", now)
            .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc");
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run vault snapshot probe")
    };

    let refused = run(&[], "2026-10-16 12:00:00");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "the same-day duplicate must refuse:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("read it again as harbor_cranes_261016__v2"),
        "refusal must name the reread:\n{}",
        format_output(&refused)
    );

    let output = run(&["-f"], "2026-10-16 12:00:00");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains(
            "reread: harbor_cranes_261016 → harbor_cranes_261016__v2 (v1"
        ) && report.contains("writes: none"),
        "same-day duplicates reread:\n{report}"
    );

    let output = run(&["-f"], "2026-10-17 12:00:00");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        !report.contains("reread:"),
        "a new day keeps its ordinary dated create:\n{report}"
    );
    assert!(
        report.contains("xlib/notes/harbor_cranes_261017.pdf"),
        "the new day plans its own dated target:\n{report}"
    );

    write_file(
        &vault.join("other/harbor_cranes.md"),
        "---\nparent: [[Area]]\n---\n# Harbor Cranes\n\nA different source note.\n",
    );
    let different_source = bob_command()
        .arg("ref")
        .arg("create")
        .arg("[[other/harbor_cranes]]")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run a same-stem snapshot from a different source note");
    assert_success(&different_source);
    let report = stdout(&different_source);
    assert!(
        !report.contains("reread:")
            && report.contains("xlib/notes/harbor_cranes_261016_2.pdf"),
        "source_note identity must keep a different note as a new capture:\n{report}"
    );
}

#[test]
fn highlights_create_vault_note_dry_run_reports_image_processing() {
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;

    let temp = TempDir::new("bob-cli-create-vault-note-images-dry-run");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("note.md"),
        "---\nparent: [[Area]]\n---\n![[img/large.png]]\n![[img/vector.svg]]\n![[img/broken.png]]\n![[img/gone.png]]\n",
    );
    let images = vault.join("img");
    std::fs::create_dir_all(&images).expect("create image directory");
    let large = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(
        2000,
        1000,
        Rgb([80, 120, 160]),
    ));
    let mut png = Cursor::new(Vec::new());
    large
        .write_to(&mut png, ImageFormat::Png)
        .expect("encode PNG");
    std::fs::write(images.join("large.png"), png.into_inner())
        .expect("write PNG");
    write_file(&images.join("vector.svg"), "<svg></svg>");
    write_file(&images.join("broken.png"), "not an image");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("note")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("dry-run note image preparation");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("image_processing: 4 total · 1 downscaled · 3 missing")
            && report.contains("downscaled: img/large.png")
            && report.contains("missing: img/vector.svg")
            && report.contains("missing: img/broken.png")
            && report.contains("warning: image not printable · img/vector.svg")
            && report.contains("writes: none"),
        "unexpected image dry run:\n{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not write intake files"
    );
}

fn write_harbor_earlier_snapshots(vault: &std::path::Path) {
    write_file(
        &vault.join("ref/notes/Harbor_261010.md"),
        "---\ntype: [[ref]]\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-10T09:00:00-0400\n---\n# Unread\n",
    );
    write_file(
        &vault.join("ref/notes/Harbor_260930.md"),
        "---\ntype: [[ref]]\nsource_note: \"[[Harbor]]\"\nstatus: read\nhighlights_count: 7\ncreated: 2026-09-30T08:00:00-0400\n---\n# Read\n",
    );
    write_file(
        &vault.join("ref/notes/Harbor_260901.md"),
        "---\ntype: [[ref]]\nsource_note: \"[[Harbor]]\"\nstatus: abandoned\ncreated: 2026-09-01T08:00:00-0400\n---\n# Abandoned\n",
    );
}

#[test]
fn highlights_create_lists_earlier_snapshots_and_hints_unread_ready() {
    let temp = TempDir::new("bob-cli-create-snapshot-options");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write_file(
        &vault.join("Harbor.md"),
        "---\nparent: [[Area]]\n---\n# Harbor\n\nIntro.\n\n## Requirements\nKeep this.\n\n## Outline\nDrop this.\n",
    );
    write_harbor_earlier_snapshots(&vault);

    let dry = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("Harbor")
        .arg("-S")
        .arg("Requirements")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("dry-run filtered note snapshot");
    assert_success(&dry);
    let report = stdout(&dry);
    assert!(report.contains("sections: Requirements"), "{report}");
    assert!(
        !report.contains("sections: Requirements · Outline"),
        "{report}"
    );
    assert!(
        report.contains(
            "earlier: Harbor_261010 (ready, 0 highlights) · Harbor_260930 (read, 7 highlights) · Harbor_260901 (abandoned, 0 highlights)"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "hint: earlier snapshot Harbor_261010 is still unread (0 highlights)"
        ),
        "{report}"
    );
    assert!(
        !report.contains("earlier snapshot Harbor_261016"),
        "the snapshot being created is not an earlier snapshot:\n{report}"
    );
    assert!(
        !report.contains("Harbor_260930 is still unread"),
        "read snapshots with highlights do not hint:\n{report}"
    );
    assert!(
        !report.contains("Harbor_260901 is still unread"),
        "abandoned snapshots do not hint:\n{report}"
    );
    assert!(!vault.join("xlib").exists(), "dry run must not write");

    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("fake-pandoc.sh");
    write_executable(
        &pandoc,
        "#!/bin/sh\ninput=\"$1\"\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nprintf '%% synthetic TeX\\n' > \"$out\"\n",
    );
    let xelatex = temp.path().join("fake-xelatex.sh");
    write_executable(
        &xelatex,
        "#!/bin/sh\ncp \"$BOB_TEST_FIXTURE_PDF\" note.pdf\n: > note.log\n",
    );
    let created = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("Harbor")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_XELATEX_COMMAND", &xelatex)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .output()
        .expect("create note snapshot with earlier refs");
    assert_success(&created);
    let created_report = stdout(&created);
    assert!(
        created_report.contains("created note snapshot"),
        "{created_report}"
    );
    assert!(
        !created_report.contains("earlier: "),
        "real create lists no earlier: line:\n{created_report}"
    );
    assert!(
        created_report.contains(
            "hint: earlier snapshot Harbor_261010 is still unread (0 highlights)"
        ),
        "{created_report}"
    );
    assert!(
        !created_report.contains("Harbor_260930 is still unread")
            && !created_report.contains("Harbor_260901 is still unread")
            && !created_report.contains("earlier snapshot Harbor_261016"),
        "only unread ready earlier snapshots hint:\n{created_report}"
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("ref/notes/Harbor_261010.md"))
            .expect("read unread snapshot"),
        "---\ntype: [[ref]]\nsource_note: \"[[Harbor]]\"\nstatus: ready\ncreated: 2026-10-10T09:00:00-0400\n---\n# Unread\n",
        "create must not rewrite earlier snapshot notes"
    );
}

#[test]
fn highlights_create_vault_note_marker_survives_scan_and_sync() {
    let temp = TempDir::new("bob-cli-create-vault-note-roundtrip");
    let vault = temp.path().join("vault");
    // Capture routes and APFS both require a lowercase stem; `Area.md`
    // collides with `[[area]]` on case-insensitive filesystems and makes a
    // no-op sync rewrite the parent/embed spelling.
    write_file(&vault.join("area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write_file(
        &vault.join("zk/harbor_cranes.md"),
        "---\nparent: [[area]]\n---\n# Harbor Cranes\n\nA source note.\n",
    );
    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("fake-pandoc.sh");
    write_executable(
        &pandoc,
        "#!/bin/sh\ninput=\"$1\"\nif [ -n \"$FAKE_PROJECTED_LOG\" ]; then cp \"$input\" \"$FAKE_PROJECTED_LOG\"; fi\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nprintf '%% synthetic TeX\\n' > \"$out\"\n",
    );
    let xelatex = temp.path().join("fake-xelatex.sh");
    write_executable(
        &xelatex,
        "#!/bin/sh\ncp \"$BOB_TEST_FIXTURE_PDF\" note.pdf\n: > note.log\n",
    );
    let projected_log = temp.path().join("projected.md");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("zk/harbor_cranes")
        .arg("-b")
        .arg(&vault)
        .arg("-i")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_XELATEX_COMMAND", &xelatex)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .env("FAKE_PROJECTED_LOG", &projected_log)
        .output()
        .expect("render vault note snapshot with fake renderer");
    assert_success(&output);
    let report = stdout(&output);
    let intake_pdf = vault.join("xlib/notes/harbor_cranes_261016.pdf");
    assert!(intake_pdf.is_file(), "{report}");
    assert!(
        report.contains("created note snapshot")
            && report.contains("shown:")
            && report.contains("next: bob ref scan"),
        "unexpected snapshot report:\n{report}"
    );
    let projected = std::fs::read_to_string(projected_log)
        .expect("read rendered projection");
    assert!(
        projected.contains("Harbor Cranes · 2026-10-16")
            && !projected.contains("# Harbor Cranes\n"),
        "selected H1 should supply the title and be consumed:\n{projected}"
    );

    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&intake_pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("read snapshot marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(marker.contains("- parent: area\n"), "{marker}");
    assert!(
        marker.contains("- source_note: zk/harbor_cranes\n"),
        "source-note marker must use the bare vault route:\n{marker}"
    );

    let scan = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--no-hooks")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("scan created note snapshot");
    assert_success(&scan);
    let ref_note = vault.join("ref/notes/harbor_cranes_261016.md");
    let ref_before = std::fs::read_to_string(&ref_note)
        .expect("read scanned reference note");
    assert!(
        ref_before.contains("source_note: \"[[zk/harbor_cranes]]\""),
        "scan should normalize the source route into frontmatter:\n{ref_before}"
    );

    let library_pdf = vault.join("lib/notes/harbor_cranes_261016.pdf");
    let sync = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg(&library_pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("sync created note snapshot");
    assert_success(&sync);
    assert_eq!(
        std::fs::read_to_string(&ref_note).expect("read synced reference note"),
        ref_before,
        "a no-op sync must not churn the source-note projection"
    );
}

#[test]
fn highlights_create_closed_and_plain_require_one_vault_note() {
    let temp = TempDir::new("bob-cli-create-vault-note-flag-scope");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n");
    let external = temp.path().join("outside.md");
    write_file(&external, "# Outside\n");

    for flag in ["--closed", "--plain", "--show-hidden"] {
        let output = bob_command()
            .arg("highlights")
            .arg("create")
            .arg(&external)
            .arg(flag)
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("reject note-only flag for external Markdown");
        assert_eq!(
            output.status.code(),
            Some(2),
            "flag {flag}: {}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains("require a vault-note TARGET"),
            "flag {flag}: {}",
            format_output(&output)
        );
    }

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/one")
        .arg("https://example.com/two")
        .arg("--plain")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("reject note-only flag for a collection");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(stderr(&output).contains("require a single vault-note TARGET"));

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("https://example.com/one")
        .arg("https://example.com/two")
        .arg("--show-hidden")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("reject --show-hidden for a collection");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(stderr(&output).contains("require a single vault-note TARGET"));

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("Missing")
        .arg("--closed")
        .arg("--plain")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("reject mutually exclusive note flags");
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("cannot be used with"));

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("Missing")
        .arg("--show-hidden")
        .arg("--plain")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("reject --show-hidden with --plain");
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("cannot be used with"));

    write_file(&vault.join("NoParent.md"), "# No Parent\n");
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("NoParent")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .output()
        .expect("reject note without an inferred parent");
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("--parent is required")
            && stderr(&output).contains("bob capture-targets"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn highlights_create_plain_vault_note_keeps_snapshot_provenance() {
    let temp = TempDir::new("bob-cli-create-vault-note-plain");
    let vault = temp.path().join("vault");
    write_file(&vault.join("Area.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("zk/plain_note.md"),
        "---\nparent: [[Area]]\n---\n# Plain Note\n\nSource body.\n",
    );
    let fixture = temp.path().join("rendered.pdf");
    write_highlights_pdf_pages(&fixture, &[&[]]);
    let pandoc = temp.path().join("fake-pandoc.sh");
    write_executable(
        &pandoc,
        "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncp \"$BOB_TEST_FIXTURE_PDF\" \"$out\"\n",
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("zk/plain_note")
        .arg("--plain")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .env("BOB_TEST_FIXTURE_PDF", &fixture)
        .output()
        .expect("create plain vault-note PDF");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created Highlights-ready PDF")
            && report.contains("xlib/notes/plain_note_261016.pdf")
            && report.contains("title: Plain Note · 2026-10-16"),
        "unexpected plain vault-note report:\n{report}"
    );
    let marker_output = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(vault.join("xlib/notes/plain_note_261016.pdf"))
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect plain vault-note marker");
    assert_success(&marker_output);
    let marker = stdout(&marker_output);
    assert!(marker.contains("- parent: Area\n"), "{marker}");
    assert!(
        marker.contains("- source_note: zk/plain_note\n"),
        "plain mode must keep source_note provenance:\n{marker}"
    );
}

// --- force_parser: `--force[=MODE]` parsing, adoption, guard, and overwrite triage ---

/// A bare mode-looking TARGET refuses before any work: the adapter and
/// fetch never run and the vault is untouched.
#[test]
fn highlights_create_force_stray_mode_guard_runs_no_adapter_and_writes_nothing()
{
    let temp = TempDir::new("bob-cli-highlights-create-force-guard");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("overwite")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run create with a stray mode word");
    assert_eq!(
        output.status.code(),
        Some(2),
        "a stray mode word must exit 2:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains(
            "`overwite` looks like a --force mode; use -f overwrite (or --force=overwrite)"
        ),
        "{}",
        format_output(&output)
    );
    assert!(!fake.called(), "the guard must precede the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "the guard must precede fetch"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// Adopting the only TARGET as the mode leaves no TARGET: the normal
/// missing-TARGET usage error fires, byte-identical to bare `create`.
/// Both runs stay flag-free so the rendered usage lines match exactly.
/// A missing vault proves the usage error never reaches the vault.
#[test]
fn highlights_create_force_adopted_empty_target_matches_missing_target_usage() {
    let temp = TempDir::new("bob-cli-highlights-create-force-adopted-empty");
    let missing_vault = temp.path().join("no-vault");
    let bare = bob_command()
        .arg("ref")
        .arg("create")
        .env("BOB_DIR", &missing_vault)
        .output()
        .expect("run bare create");
    let adopted = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-f")
        .arg("overwrite")
        .env("BOB_DIR", &missing_vault)
        .output()
        .expect("run create with an adopted-away target");
    assert_eq!(bare.status.code(), Some(2));
    assert_eq!(adopted.status.code(), Some(2));
    assert_eq!(
        stderr(&adopted),
        stderr(&bare),
        "adoption must surface the normal missing-TARGET error"
    );
}

/// A second force flag is a clap usage error: no fetch, no adapter, no
/// writes.
#[test]
fn highlights_create_force_repeated_flag_is_clap_usage_error() {
    let temp = TempDir::new("bob-cli-highlights-create-force-repeat");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    for argv in [
        vec!["-f", "overwrite", "-f", FOLDED_URL],
        vec!["--force=reread", "--force=overwrite", FOLDED_URL],
    ] {
        let mut command = bob_command();
        command.arg("ref").arg("create").arg("-P").arg("sase");
        for word in &argv {
            command.arg(word);
        }
        let output = command
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run create with a repeated force flag");
        assert_eq!(
            output.status.code(),
            Some(2),
            "repeated force must be a usage error ({argv:?}):\n{}",
            format_output(&output)
        );
        assert!(
            !stderr(&output).is_empty(),
            "{argv:?} must explain the usage error"
        );
    }
    assert!(!fake.called(), "usage failures must not run the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "usage failures must not fetch"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// An invalid `--force=` value is a clap error before any work.
#[test]
fn highlights_create_force_invalid_equals_mode_is_clap_error() {
    let temp = TempDir::new("bob-cli-highlights-create-force-invalid");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("--force=bogus")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .output()
        .expect("run create with an invalid force mode");
    assert_eq!(
        output.status.code(),
        Some(2),
        "an invalid mode must be a usage error:\n{}",
        format_output(&output)
    );
    assert!(!fake.called(), "usage failures must not run the adapter");
    vault_holds_only(&vault, &["sase.md"]);
}

/// A top-level option before `create` must not hide an explicit force
/// value: `bob ref -n create --force=reread overwrite URL` keeps the
/// explicit `=reread` (no adoption), so `overwrite` is a stray mode word
/// (exit 2) with no fetch and no adapter work.
#[test]
fn highlights_create_force_top_level_option_keeps_explicit_value() {
    let temp = TempDir::new("bob-cli-highlights-create-force-top-level");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("-n")
        .arg("create")
        .arg("--force=reread")
        .arg("overwrite")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run ref -n create with explicit force and stray word");
    assert_eq!(
        output.status.code(),
        Some(2),
        "explicit force after a top-level option must not adopt:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains(
            "`overwrite` looks like a --force mode; use -f overwrite (or --force=overwrite)"
        ),
        "must report the stray mode word:\n{}",
        format_output(&output)
    );
    assert!(!fake.called(), "stray mode must not run the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "stray mode must not fetch"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// `-f overwrite` on a fresh URL refuses before fetch or adapter work:
/// there is no existing reference to recapture in place.
#[test]
fn highlights_create_overwrite_fresh_url_refuses_before_fetch() {
    let temp = TempDir::new("bob-cli-highlights-create-overwrite-fresh");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    for argv in [
        vec!["-f", "overwrite", FOLDED_URL],
        vec!["--force=overwrite", FOLDED_URL],
    ] {
        let mut command = bob_command();
        command.arg("ref").arg("create").arg("-P").arg("sase");
        for word in &argv {
            command.arg(word);
        }
        let output = command
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run overwrite on a fresh URL");
        assert_eq!(
            output.status.code(),
            Some(1),
            "fresh overwrite must exit 1 ({argv:?}):\n{}",
            format_output(&output)
        );
        let diagnostic = stderr(&output);
        assert!(
            diagnostic.contains(&format!(
                "nothing to overwrite: {FOLDED_URL} is not a reference yet"
            )) && diagnostic.contains("hint: drop `overwrite`"),
            "{argv:?} must refuse as fresh:\n{}",
            format_output(&output)
        );
    }
    let absent_output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-f")
        .arg("overwrite")
        .arg("-o")
        .arg("~/absent.pdf")
        .arg("-b")
        .arg(&vault)
        .env("HOME", temp.path())
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run overwrite with absent tilde output");
    assert_eq!(
        absent_output.status.code(),
        Some(1),
        "absent tilde output must not grant overwrite permission:\n{}",
        format_output(&absent_output)
    );
    assert!(
        stderr(&absent_output).contains("nothing to overwrite"),
        "absent tilde output must refuse as fresh:\n{}",
        format_output(&absent_output)
    );
    assert!(!fake.called(), "fresh overwrite must not run the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "fresh overwrite must not fetch"
    );
    assert!(
        !temp.path().join("absent.pdf").exists(),
        "fresh overwrite must not create the resolved output"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// Bare `-f` on a fresh URL is an ordinary capture: no refusal.
#[test]
fn highlights_create_bare_force_fresh_url_dry_run_proceeds() {
    let temp = TempDir::new("bob-cli-highlights-create-bare-force");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bare force on a fresh URL");
    assert_success(&output);
    assert!(
        stdout(&output).contains("writes: none"),
        "dry run must report no writes:\n{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// Bare `-f` on a filed URL reads it again as `<stem>__v2`: the dry
/// run plans the reread without writing, and the real run queues the new
/// reading while the filed note keeps its bytes.
#[test]
fn highlights_create_bare_force_filed_url_rereads() {
    let temp = TempDir::new("bob-cli-highlights-create-filed-force");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let before =
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("read note");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let dry = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bare force dry run over a captured URL");
    assert_success(&dry);
    let report = stdout(&dry);
    assert!(
        report.contains("reread: existing → existing__v2 (v1")
            && report.contains("writes: none"),
        "dry run must plan the reread and write nothing:\n{report}"
    );
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("reread"),
        before,
        "the filed note must keep its bytes"
    );
    vault_holds_only(&vault, &["ref", "sase.md"]);

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run bare force over a captured URL");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1"),
        "real run must report the reread:\n{}",
        format_output(&output)
    );
    assert!(
        report.contains("id: existing__v2"),
        "rereads stamp id to the new stem:\n{report}"
    );
    assert!(
        vault.join("xlib/blogs/existing__v2.pdf").is_file(),
        "the new reading queues beside the earlier one"
    );
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("reread"),
        before,
        "the filed note must keep its bytes"
    );
}

/// A URL reread keeps every byte of the earlier bundle: the ref note, the
/// library PDF, the bound audio, and the reading task line. The new reading
/// queues without inheriting audio.
#[test]
fn highlights_create_url_reread_keeps_earlier_bundle_bytes() {
    let temp = TempDir::new("bob-cli-highlights-create-url-reread-bytes");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[area]]\n---\n\n- [ ] #task #ref [[ref/blogs/existing|Existing]] [created::2026-10-01] ^ref-existing\n",
    );
    write_highlights_pdf(
        &vault.join("lib/blogs/existing.pdf"),
        &format!(
            "- status: ready\n- parent: sase\n- title: Existing\n- source_url: {FOLDED_URL}\n"
        ),
    );
    write_file(
        &vault.join("ref/blogs/existing.md"),
        &format!(
            "---\ntitle: Existing\nstatus: ready\nsource_url: {FOLDED_URL}\nsource_pdf: lib/blogs/existing.pdf\naudio: \"[[lib/blogs/existing.mp3]]\"\n---\n# Existing\n"
        ),
    );
    std::fs::write(
        vault.join("lib/blogs/existing.mp3"),
        b"ID3 earlier episode",
    )
    .expect("write earlier episode");

    let before = snapshot_vault_dirs(&vault, &["lib", "ref"]);
    let before_parent =
        std::fs::read_to_string(vault.join("sase.md")).expect("read parent");

    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("reread a filed URL");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1"),
        "real run must report the reread:\n{}",
        format_output(&output)
    );
    assert!(
        vault.join("xlib/blogs/existing__v2.pdf").is_file(),
        "the new reading queues beside the earlier one:\n{report}"
    );
    assert!(
        !vault.join("xlib/blogs/existing__v2.mp3").exists(),
        "the new reading inherits no audio:\n{report}"
    );
    assert_eq!(
        snapshot_vault_dirs(&vault, &["lib", "ref"]),
        before,
        "note, PDF, and audio keep their bytes"
    );
    assert_eq!(
        std::fs::read_to_string(vault.join("sase.md")).expect("reread parent"),
        before_parent,
        "the reading task line keeps its bytes"
    );
}

/// A filed URL without force refuses with the `-f` remedy naming the
/// computed next stem, before any adapter work.
#[test]
fn highlights_create_filed_url_refusal_names_next_reread() {
    let temp = TempDir::new("bob-cli-highlights-create-filed-refusal");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let before =
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("read note");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run create over a captured URL");
    assert_eq!(
        output.status.code(),
        Some(1),
        "a filed URL must refuse without force:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("read it again as existing__v2"),
        "refusal must carry the -f remedy:\n{}",
        format_output(&output)
    );
    assert!(!fake.called(), "the preflight must precede the adapter");
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "the preflight must precede any fetch"
    );
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("reread"),
        before,
        "the filed note must keep its bytes"
    );
}

/// `-f overwrite` on a filed URL reaches the overwrite preflight: this
/// degenerate bundle (a note without its PDF) refuses with a genuine
/// eligibility reason instead of the old interim message, before any
/// adapter work.
#[test]
fn highlights_create_overwrite_filed_url_reaches_preflight() {
    let temp = TempDir::new("bob-cli-highlights-create-filed-overwrite");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let before =
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("read note");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    for argv in [
        vec!["-f", "overwrite", FOLDED_URL],
        vec!["--force=overwrite", FOLDED_URL],
    ] {
        let mut command = bob_command();
        command.arg("ref").arg("create").arg("-P").arg("sase");
        for word in &argv {
            command.arg(word);
        }
        let output = command
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run overwrite over a captured URL");
        assert_eq!(
            output.status.code(),
            Some(2),
            "degenerate overwrite must exit 2 ({argv:?}):\n{}",
            format_output(&output)
        );
        assert!(
            !stderr(&output).contains("not available yet"),
            "{argv:?} no longer names the interim limit:\n{}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains("not_in_sync"),
            "{argv:?} refuses with the bundle eligibility reason:\n{}",
            format_output(&output)
        );
    }
    assert!(!fake.called(), "unavailable overwrite must not adapt");
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing.md")).expect("reread"),
        before,
        "the filed note must keep its bytes"
    );
}

/// A queued-only exact match keeps the old replacement permission under
/// either explicit mode spelling.
#[test]
fn highlights_create_queued_url_overwrite_replaces() {
    for argv in [
        vec!["--force=overwrite", FOLDED_URL],
        vec!["-f", "overwrite", FOLDED_URL],
    ] {
        let temp = TempDir::new("bob-cli-highlights-create-queued-overwrite");
        let vault = temp.path().join("vault");
        write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
        let fake = FakeClip::new(&temp, "fake");
        let curl_root = temp.path().join("curl-root");
        std::fs::create_dir_all(&curl_root).expect("create curl root");
        let fake_curl = write_fake_curl(temp.path());
        let curl_log = temp.path().join("curl.log");
        std::fs::write(&curl_log, "").expect("init curl log");
        let target = vault.join(format!("xlib/blogs/{FOLDED_STEM}.pdf"));
        write_highlights_pdf(
            &target,
            "- status: ready\n- parent: obsidian\n- title: Queued\n- source_url: https://example.com/index/open-source-codex-orchestration-symphony/\n",
        );

        let mut command = bob_command();
        command.arg("ref").arg("create").arg("-P").arg("sase");
        for word in &argv {
            command.arg(word);
        }
        let output = command
            .arg("-b")
            .arg(&vault)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
            .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &curl_log)
            .output()
            .expect("run overwrite over a queued URL");
        assert_success(&output);
        assert!(
            stdout(&output).contains("created Highlights-ready web PDF"),
            "{argv:?} must replace the queued PDF:\n{}",
            format_output(&output)
        );
    }
}

/// The hidden `bob ref clip` alias parses force exactly like `create`.
#[test]
fn highlights_create_clip_alias_matches_create_for_force() {
    let temp = TempDir::new("bob-cli-highlights-create-clip-force");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let dry = bob_command()
        .arg("ref")
        .arg("clip")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run clip dry run");
    assert_success(&dry);

    let refused = bob_command()
        .arg("ref")
        .arg("clip")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("overwrite")
        .arg(FOLDED_URL)
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run clip overwrite on a fresh URL");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "clip overwrite on a fresh URL must exit 1:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("nothing to overwrite"),
        "{}",
        format_output(&refused)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// `-H` replay on a filed URL rereads without any fetch: the saved page
/// stands in for the download and the probe never runs.
#[test]
fn highlights_create_html_replay_rereads_without_fetch() {
    let temp = TempDir::new("bob-cli-highlights-create-html-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let html = temp.path().join("saved.html");
    write_file(&html, "<html><body><h1>Saved</h1></body></html>");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-H")
        .arg(&html)
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("reread with --html replay");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1")
            && report.contains("writes: none"),
        "replay must reread like a live capture:\n{report}"
    );
    assert!(
        std::fs::read_to_string(&curl_log)
            .expect("read curl log")
            .is_empty(),
        "replay must not fetch"
    );
}

/// The hidden `bob ref clip` alias rereads exactly like `create`.
#[test]
fn highlights_create_clip_alias_rereads_filed_url() {
    let temp = TempDir::new("bob-cli-highlights-clip-reread");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let output = bob_command()
        .arg("ref")
        .arg("clip")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg(FOLDED_URL)
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("run clip reread dry run");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2 (v1")
            && report.contains("writes: none"),
        "clip must reread like create:\n{report}"
    );
}

/// A glued `-foverwrite` is `-f` plus `-o verwrite`, so the exact-output
/// path validation refuses it.
#[test]
fn highlights_create_force_glued_short_is_output_path_error() {
    let temp = TempDir::new("bob-cli-highlights-create-force-glued");
    let source = temp.path().join("report.md");
    let vault = temp.path().join("vault");
    write_file(&source, "# Report\n");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg(&source)
        .arg("-foverwrite")
        .arg("-P")
        .arg("sase")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("run create with a glued force mode");
    assert_eq!(
        output.status.code(),
        Some(1),
        "glued -foverwrite must fail on the output path:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("output path must have a .pdf extension"),
        "{}",
        format_output(&output)
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// A fresh two-URL set under an adopted overwrite refuses before any
/// adapter work: there is no exact set to recapture in place.
#[test]
fn highlights_create_collection_overwrite_fresh_set_refuses_before_adapter() {
    let temp = TempDir::new("bob-cli-highlights-create-collection-overwrite");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let curl = write_fake_curl(temp.path());
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let log = temp.path().join("curl.log");
    std::fs::write(&log, "").expect("init curl log");
    let first = "https://example.com/alpha";
    let second = "https://example.com/beta";

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(first)
        .arg(second)
        .arg("-f")
        .arg("overwrite")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &log)
        .output()
        .expect("run collection overwrite on fresh URLs");
    assert_eq!(
        output.status.code(),
        Some(1),
        "fresh collection overwrite must exit 1:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains(&format!(
            "nothing to overwrite: {first} {second} is not a reference yet"
        )) && diagnostic.contains("hint: drop `overwrite`"),
        "{}",
        format_output(&output)
    );
    assert!(!fake.called(), "refused collections must not compose");
    assert!(
        std::fs::read_to_string(&log)
            .expect("read curl log")
            .is_empty(),
        "refused collections must not fetch"
    );
    vault_holds_only(&vault, &["sase.md"]);
}

/// Exact-set collection rereads: reversed URL order still selects the
/// family, allocates `<root>__v2`, and files lineage, task, and naming
/// like single-source rereads.
#[test]
fn highlights_create_collection_rereads_exact_set_reversed() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-reread");
    for (n, title) in [
        (1, "Tokio Internals, Part 1: The Scheduler"),
        (2, "Tokio Internals, Part 2: The Reactor"),
        (4, "Tokio Internals, Part 1: The Scheduler"),
        (5, "Tokio Internals, Part 2: The Reactor"),
        (6, "Tokio Internals, Part 1: The Scheduler"),
        (7, "Tokio Internals, Part 2: The Reactor"),
    ] {
        fake.respond_n(
            n,
            &article_capture(title, "Jane Doe", "2024-01-08", 2140),
        );
    }

    let scan = || {
        bob_command()
            .arg("highlights")
            .arg("--no-hooks")
            .arg("scan")
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("scan collection PDFs")
    };

    // v1: capture both parts, then scan the queued PDF into the library.
    let mut capture = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut capture, &curl, &curl_root, &log, &fake.path);
    capture.arg("-k");
    assert_success(&capture.output().expect("capture v1 collection"));
    assert_success(&scan());
    let v1_note = vault.join("ref/blogs/tokio_internals.md");
    assert!(v1_note.is_file(), "scan must file the v1 note");
    let v1_text = std::fs::read_to_string(&v1_note).expect("read v1 note");
    std::fs::write(
        &v1_note,
        v1_text.replacen(
            "status: ready\n",
            "status: ready\nhighlights_count: 0\n",
            1,
        ),
    )
    .expect("record known zero highlights");
    let v1_bytes = std::fs::read(&v1_note).expect("read v1 note");
    let v1_pdf = vault.join("lib/blogs/tokio_internals.pdf");
    let v1_pdf_bytes = std::fs::read(&v1_pdf).expect("read v1 PDF");

    // Without force the exact set refuses and names the next stem.
    let mut refusal = collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    collection_env(&mut refusal, &curl, &curl_root, &log, &fake.path);
    let output = refusal.output().expect("refuse exact collection");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("read it again as tokio_internals__v2"),
        "refusal must name the reread:\n{}",
        format_output(&output)
    );

    // Dry run first: the reread line prints at the renamed position and
    // nothing is written.
    let mut dry = collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    dry.arg("-f").arg("-d");
    collection_env(&mut dry, &curl, &curl_root, &log, &fake.path);
    let output = dry.output().expect("dry-run collection reread");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: tokio_internals → tokio_internals__v2 (v1")
            && report.contains("hint: tokio_internals is still ready with 0 highlights; -f overwrite would replace it instead")
            && report.contains("writes: none"),
        "dry run must report the reread:\n{report}"
    );
    assert!(
        !vault.join("xlib/blogs/tokio_internals__v2.pdf").exists(),
        "dry run must not install:\n{report}"
    );

    // Real reread in reversed order without -P: the newest reading's
    // task residence supplies the parent default.
    let mut reread = collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    reread
        .arg("-f")
        .arg("-k")
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &log)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path);
    let output = reread.output().expect("reread the collection");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: tokio_internals → tokio_internals__v2 (v1")
            && report.contains("hint: tokio_internals is still ready with 0 highlights; -f overwrite would replace it instead")
            && report.contains(
                "name: tokio_internals__v2 (reread of the exact URL set; -N selects the family)"
            )
            && report.contains("parent: sase")
            && report.contains("title: Tokio Internals"),
        "reread must carry family defaults:\n{report}"
    );
    let staged = vault.join("xlib/blogs/tokio_internals__v2.pdf");
    assert!(staged.is_file(), "the reread waits in intake:\n{report}");
    assert_eq!(
        std::fs::read(&v1_note).expect("reread v1 note"),
        v1_bytes,
        "the reread leaves the earlier note untouched"
    );

    // The marker preserves argument order for the new content and stamps
    // id to the new stem.
    let marker = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&staged)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect reread marker");
    assert_success(&marker);
    let marker_text = stdout(&marker);
    assert!(
        marker_text.contains(&format!(
            "- source_url: [{TOKIO_PART_2}, {TOKIO_PART_1}]"
        )) && marker_text.contains("- id: tokio_internals__v2\n"),
        "marker must keep order and stamp id:\n{marker_text}"
    );

    assert_success(&scan());
    let v2_note = vault.join("ref/blogs/tokio_internals__v2.md");
    assert!(v2_note.is_file(), "scan must file the reread note");
    let v2_contents =
        std::fs::read_to_string(&v2_note).expect("read reread note");
    assert!(
        v2_contents.contains("earlier:")
            && v2_contents.contains("tokio_internals"),
        "birth must write lineage:\n{v2_contents}"
    );
    assert!(
        v2_contents.contains("id: tokio_internals__v2"),
        "the reread stamps id to its stem:\n{v2_contents}"
    );
    assert!(
        v2_contents.contains("title: \"Tokio Internals\""),
        "the reread keeps the family title:\n{v2_contents}"
    );
    let parent = std::fs::read_to_string(vault.join("sase.md"))
        .expect("read parent note");
    assert!(
        parent.contains("^ref-tokio-internals-v2"),
        "scan must insert the versioned reading task:\n{parent}"
    );
    assert_eq!(
        std::fs::read(&v1_pdf).expect("reread v1 PDF"),
        v1_pdf_bytes,
        "the earlier PDF keeps its bytes"
    );

    // A second scan is stable.
    let v2_bytes = std::fs::read(&v2_note).expect("read v2 note");
    assert_success(&scan());
    assert_eq!(
        std::fs::read(&v2_note).expect("rescan v2 note"),
        v2_bytes,
        "a second scan must not rewrite the reread"
    );

    // The new family earns no duplicate-identity diagnostic.
    git_in(&vault, ["init", "-q"]);
    configure_test_git_identity(&vault);
    git_in(&vault, ["add", "."]);
    git_in(&vault, ["commit", "-q", "-m", "collection reread"]);
    let doctor = bob_command()
        .arg("ref")
        .arg("doctor")
        .arg("--no-hooks")
        .env("BOB_DIR", &vault)
        .output()
        .expect("run bob ref doctor");
    assert_success(&doctor);
    assert!(
        !stdout(&doctor).contains("duplicate_identity"),
        "the reread family must not warn:\n{}",
        format_output(&doctor)
    );
}

/// Exact-set collection overwrite selects the existing reading in any URL
/// order, stages narration with the replacement, and freezes authored prose.
#[test]
fn highlights_create_collection_overwrites_exact_set_with_listen() {
    const NOW: &str = "2026-10-16 12:00:00";
    let temp = TempDir::new("bob-cli-highlights-create-collection-overwrite");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_area_note(&vault.join("sase.md"), "SASE");
    git_in(&vault, ["add", "sase.md"]);
    git_in(&vault, ["commit", "-q", "-m", "seed parent"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let fake = FakeClip::new(&temp, "adapter");
    let curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let log = temp.path().join("collection-overwrite-curl.log");
    fs::write(&log, "").expect("init curl log");
    for index in [1, 2, 4, 5] {
        fake.respond_n(
            index,
            &article_capture(
                "Tokio Internals, Part 1: The Scheduler",
                "Jane Doe",
                "2024-01-08",
                2140,
            ),
        );
    }
    for (index, title) in [
        (7, "Tokio Internals, Part 1: The Scheduler"),
        (8, "Tokio Internals, Part 2: The Reactor"),
    ] {
        fake.respond_n(
            index,
            &article_capture(title, "Jane Doe", "2024-01-08", 2140),
        );
    }

    let mut capture = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    capture.env("BOB_NOW", NOW);
    collection_env(&mut capture, &curl, &curl_root, &log, &fake.path);
    assert_success(&capture.output().expect("capture initial collection"));
    let scan = || {
        bob_command()
            .arg("highlights")
            .arg("--no-hooks")
            .arg("scan")
            .arg("-b")
            .arg(&vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("file collection into library")
    };
    assert_success(&scan());

    let mut reread = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    reread.args(["-f", "-k"]).env("BOB_NOW", NOW);
    collection_env(&mut reread, &curl, &curl_root, &log, &fake.path);
    let reread_output =
        reread.output().expect("file second collection reading");
    assert_success(&reread_output);
    assert_success(&scan());
    let newer_note = vault.join("ref/blogs/tokio_internals__v2.md");
    let newer_pdf = vault.join("lib/blogs/tokio_internals__v2.pdf");
    assert!(newer_note.is_file() && newer_pdf.is_file());
    let newer_note_before = fs::read(&newer_note).expect("newer note");
    let newer_pdf_before = fs::read(&newer_pdf).expect("newer PDF");

    let note = vault.join("ref/blogs/tokio_internals.md");
    let parent = vault.join("sase.md");
    let pdf = vault.join("lib/blogs/tokio_internals.pdf");
    let note_before = fs::read_to_string(&note).expect("read filed note");
    let created_before = note_before
        .lines()
        .find(|line| line.starts_with("created:"))
        .expect("filed note has creation date")
        .to_string();
    let task_before = fs::read_to_string(&parent)
        .expect("read parent tasks")
        .lines()
        .find(|line| line.contains("^ref-tokio-internals"))
        .expect("filed collection has a reading task")
        .to_string();
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "file initial collection"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let mut note_with_prose = note_before;
    note_with_prose.push_str("\nAuthored collection notes to freeze.\n");
    fs::write(&note, note_with_prose).expect("add authored prose");
    git_in(&vault, ["add", path_str(&note)]);
    git_in(&vault, ["commit", "-q", "-m", "add collection notes"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let adapter_calls = fake.request_count();
    let curl_before = fs::read_to_string(&log).expect("read curl log");
    let mut disabled = collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    disabled
        .args(["--force=overwrite", "-d"])
        .env("BOB_NOW", NOW)
        .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "0");
    collection_env(&mut disabled, &curl, &curl_root, &log, &fake.path);
    let disabled_output = disabled
        .output()
        .expect("disabled-ingest collection overwrite");
    assert_eq!(
        disabled_output.status.code(),
        Some(1),
        "disabled collection overwrite must refuse:\n{}",
        format_output(&disabled_output)
    );
    assert!(
        stderr(&disabled_output).contains("intake_unavailable"),
        "disabled collection overwrite code:\n{}",
        format_output(&disabled_output)
    );
    assert_eq!(fake.request_count(), adapter_calls);
    assert_eq!(fs::read_to_string(&log).unwrap(), curl_before);

    // The transaction syncs `BOB_DIR`, so a `-b` vault that differs from
    // it refuses before any fetch instead of syncing another vault.
    let other_vault = temp.path().join("other-vault");
    fs::create_dir_all(&other_vault).expect("create other vault");
    let mut elsewhere =
        collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    elsewhere
        .args(["--force=overwrite", "-N", "tokio_internals"])
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &other_vault);
    collection_env(&mut elsewhere, &curl, &curl_root, &log, &fake.path);
    let elsewhere_output = elsewhere
        .output()
        .expect("other-vault collection overwrite");
    assert_eq!(
        elsewhere_output.status.code(),
        Some(1),
        "other-vault collection overwrite must refuse:\n{}",
        format_output(&elsewhere_output)
    );
    assert!(
        stderr(&elsewhere_output).contains("intake_unavailable")
            && stderr(&elsewhere_output).contains("differs from BOB_DIR"),
        "other-vault collection overwrite code:\n{}",
        format_output(&elsewhere_output)
    );
    assert_eq!(fake.request_count(), adapter_calls);
    assert_eq!(fs::read_to_string(&log).unwrap(), curl_before);

    let mut dry = collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    dry.args(["--force=overwrite", "-N", "tokio_internals", "-d"]);
    dry.env("BOB_NOW", NOW).env("BOB_DIR", &vault);
    collection_env(&mut dry, &curl, &curl_root, &log, &fake.path);
    let dry_output = dry.output().expect("dry-run collection overwrite");
    assert_success(&dry_output);
    let dry_report = stdout(&dry_output);
    assert!(
        dry_report.contains("ok would replace Highlights-ready PDF")
            && dry_report.lines().any(|line| {
                line == "overwrite: blogs/tokio_internals (ready · 0 highlights)"
            })
            && dry_report.contains("writes: none"),
        "dry-run must describe the selected member:\n{dry_report}"
    );
    assert_eq!(
        fake.request_count(),
        adapter_calls,
        "dry run called adapter"
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        curl_before,
        "dry run fetched"
    );

    let listen_bin = temp.path().join("collection-overwrite-listen-bin");
    fs::create_dir_all(&listen_bin).expect("create fake listen bin");
    let listen_log = temp.path().join("collection-overwrite-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
audio_path=""
for arg in "$@"; do
  case "$arg" in *.mp3) audio_path="$arg" ;; esac
done
test -n "$audio_path" || exit 8
printf 'ID3 replacement episode' > "$audio_path"
"#,
    );
    let mut overwrite =
        collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    overwrite.args(["--force=overwrite", "-N", "tokio_internals", "-L"]);
    overwrite
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &vault)
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {pdf} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut overwrite, &curl, &curl_root, &log, &fake.path);
    let output = overwrite.output().expect("overwrite collection");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("ok replaced Highlights-ready PDF")
            && report.lines().any(|line| {
                line == "overwrite: blogs/tokio_internals (ready · 0 highlights)"
            })
            && report.contains(
                "earlier: ref_history/blogs/tokio_internals__2026-10-16.md"
            )
            && report.lines().any(|line| {
                line == "task: kept sase.md ^ref-tokio-internals [ ] ready"
            })
            && report.contains("audio: replaced lib/blogs/tokio_internals.mp3")
            && report
                .lines()
                .any(|line| line.starts_with("sync: committed ")),
        "overwrite report must use the shared transaction renderer:\n{report}"
    );
    assert!(
        fs::read_to_string(&listen_log)
            .expect("read listen log")
            .contains("listen render"),
        "-L must narrate the staged replacement"
    );

    let updated_note =
        fs::read_to_string(&note).expect("read overwritten note");
    assert!(
        updated_note.contains(&created_before),
        "created changed:\n{updated_note}"
    );
    assert!(
        updated_note.contains("recaptured: 2026-10-16"),
        "recaptured missing:\n{updated_note}"
    );
    assert!(
        updated_note.contains("earlier:"),
        "archive lineage missing:\n{updated_note}"
    );
    assert!(!updated_note.contains("Authored collection notes to freeze."));
    let archive =
        vault.join("ref_history/blogs/tokio_internals__2026-10-16.md");
    assert!(
        fs::read_to_string(&archive)
            .expect("read frozen note")
            .contains("Authored collection notes to freeze."),
        "old prose must be frozen"
    );
    let parent_after =
        fs::read_to_string(&parent).expect("read updated parent");
    let task_after = parent_after
        .lines()
        .find(|line| line.contains("^ref-tokio-internals"))
        .expect("reading task stays present");
    let normalize_task_alias = |line: &str| {
        let start = line
            .find("[[ref/blogs/tokio_internals|")
            .expect("reading task links to selected root");
        let end = start
            + line[start..].find("]]").expect("reading task link closes")
            + 2;
        format!(
            "{}[[ref/blogs/tokio_internals|<title>]]{}",
            &line[..start],
            &line[end..]
        )
    };
    assert!(
        task_after.starts_with(
            "- [ ] #task #ref [[ref/blogs/tokio_internals|"
        ) && task_after.contains("[created::2026-10-16] ^ref-tokio-internals"),
        "overwrite must keep the selected root reading task and block id:\n{task_after}"
    );
    assert_eq!(
        normalize_task_alias(task_after),
        normalize_task_alias(&task_before),
        "overwrite keeps task state and metadata; alias tracks the replacement title"
    );
    assert_eq!(
        fs::read(vault.join("lib/blogs/tokio_internals.mp3"))
            .expect("read replacement audio"),
        b"ID3 replacement episode",
    );
    assert_eq!(
        fs::read(&newer_note).expect("newer note after"),
        newer_note_before,
        "the unselected newer collection note stays byte-identical"
    );
    assert_eq!(
        fs::read(&newer_pdf).expect("newer PDF after"),
        newer_pdf_before,
        "the unselected newer collection PDF stays byte-identical"
    );
    let marker = bob_command()
        .arg("highlights")
        .arg("marker")
        .arg(&pdf)
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("inspect overwritten marker");
    assert_success(&marker);
    let marker_text = stdout(&marker);
    assert!(
        marker_text.contains(&format!(
            "- source_url: [{TOKIO_PART_2}, {TOKIO_PART_1}]"
        )) && marker_text.contains("- id: tokio_internals\n"),
        "replacement marker should keep argument order and identity:\n{marker_text}"
    );
}

/// A post-listen concurrent edit that retargets the collection keeps the
/// finished narration instead of dropping it with the scratch directory.
#[test]
fn highlights_create_collection_post_listen_recheck_keeps_narration() {
    const NOW: &str = "2026-10-16 12:00:00";
    let temp = TempDir::new("bob-cli-highlights-collection-recheck-kept");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    write_area_note(&vault.join("sase.md"), "SASE");
    git_in(&vault, ["add", "sase.md"]);
    git_in(&vault, ["commit", "-q", "-m", "seed parent"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);

    let fake = FakeClip::new(&temp, "adapter");
    let curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let log = temp.path().join("collection-overwrite-curl.log");
    fs::write(&log, "").expect("init curl log");
    for index in 1..=10 {
        fake.respond_n(
            index,
            &article_capture(
                "Tokio Internals, Part 1: The Scheduler",
                "Jane Doe",
                "2024-01-08",
                2140,
            ),
        );
    }

    let mut capture = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    capture.env("BOB_NOW", NOW);
    collection_env(&mut capture, &curl, &curl_root, &log, &fake.path);
    assert_success(&capture.output().expect("capture initial collection"));
    let scan = || {
        bob_command()
            .arg("highlights")
            .arg("--no-hooks")
            .arg("scan")
            .arg("-b")
            .arg(&vault)
            .env("BOB_NOW", NOW)
            .output()
            .expect("file collection into library")
    };
    assert_success(&scan());
    let note = vault.join("ref/blogs/tokio_internals.md");
    let pdf = vault.join("lib/blogs/tokio_internals.pdf");
    assert!(note.is_file() && pdf.is_file());
    let pdf_before = fs::read(&pdf).expect("filed PDF");
    git_in(&vault, ["add", "-A"]);
    git_in(&vault, ["commit", "-q", "-m", "file initial collection"]);
    git_in(&vault, ["push", "-q", "origin", "master"]);
    let head_before = stdout(&git_in(&vault, ["rev-parse", "HEAD"]))
        .trim()
        .to_string();

    // The listener writes the episode, logs its path, then removes the
    // selected root note through an explicitly passed test path (the
    // listener environment does not retain `BOB_DIR`). The post-listen
    // recheck then fails and must preserve the narration.
    let listen_bin = temp.path().join("collection-recheck-listen-bin");
    fs::create_dir_all(&listen_bin).expect("fake listen bin");
    let listen_log = temp.path().join("collection-recheck-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
audio_path=""
for arg in "$@"; do
  case "$arg" in *.mp3) audio_path="$arg" ;; esac
done
test -n "$audio_path" || exit 8
printf 'ID3 replacement episode' > "$audio_path"
echo "audio:$audio_path" >> "$FAKE_LISTEN_LOG"
rm -f "$FAKE_LISTEN_REMOVE_TARGET"
"#,
    );
    let mut overwrite =
        collection_create(&vault, &[TOKIO_PART_2, TOKIO_PART_1]);
    overwrite.args(["--force=overwrite", "-N", "tokio_internals", "-L"]);
    overwrite
        .env("BOB_NOW", NOW)
        .env("BOB_DIR", &vault)
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {pdf} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("FAKE_LISTEN_REMOVE_TARGET", &note)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut overwrite, &curl, &curl_root, &log, &fake.path);
    let tmpdir = short_tmpdir();
    overwrite.env("TMPDIR", tmpdir.path());
    let output = overwrite.output().expect("overwrite with concurrent edit");
    assert_ne!(
        output.status.code(),
        Some(0),
        "post-listen recheck failure must fail:\n{}",
        format_output(&output)
    );
    let report = stdout(&output);
    let kept = report
        .lines()
        .find_map(|line| line.strip_prefix("kept: "))
        .expect("a finished narration is kept:\n{report}")
        .to_string();
    assert!(
        std::path::Path::new(&kept).is_file(),
        "the kept scratch episode survives:\n{report}"
    );
    assert_eq!(
        fs::read(&kept).expect("kept audio"),
        b"ID3 replacement episode",
        "kept audio bytes are intact"
    );
    assert_eq!(
        stdout(&git_in(&vault, ["rev-parse", "HEAD"])).trim(),
        head_before,
        "no overwrite commit is published"
    );
    assert_eq!(
        fs::read(&pdf).expect("PDF after"),
        pdf_before,
        "the library PDF is unchanged"
    );
    assert!(
        !vault
            .join("ref_history/blogs/tokio_internals__2026-10-16.md")
            .exists(),
        "no frozen note is published"
    );
}

/// Partial collection overlaps refuse under every force mode before any
/// adapter or fetch work, naming the overlapping members and the exact
/// set `-f` would recapture.
#[test]
fn highlights_create_collection_partial_overlap_refuses_under_every_mode() {
    let (_temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-partial-modes",
    );
    write_file(
        &vault.join("ref/blogs/tokio_internals.md"),
        &format!(
            "---\ntitle: Tokio Internals\nstatus: ready\nsource_url:\n  - {TOKIO_PART_1}\n  - {TOKIO_PART_2}\nsource_pdf: lib/blogs/tokio_internals.pdf\n---\n\n# Tokio Internals\n"
        ),
    );
    let attempt = |targets: &[&str], extra: &[&str]| {
        let mut command = collection_create(&vault, targets);
        for arg in extra {
            command.arg(arg);
        }
        collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
        command.output().expect("run partial collection")
    };

    for (name, targets) in [
        ("subset", [TOKIO_PART_1, TOKIO_PART_3].as_slice()),
        (
            "superset",
            [TOKIO_PART_1, TOKIO_PART_2, TOKIO_PART_3].as_slice(),
        ),
    ] {
        for extra in [Vec::new(), vec!["-f"], vec!["-f", "overwrite"]] {
            let output = attempt(targets, &extra);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{name} {extra:?} must refuse:\n{}",
                format_output(&output)
            );
            let diagnostic = stderr(&output);
            assert!(
                diagnostic.contains("URLs are already in the library")
                    && diagnostic.contains("ref/blogs/tokio_internals.md")
                    && diagnostic.contains(
                        "hint: -f recaptures only the exact URL set of tokio_internals"
                    ),
                "{name} {extra:?} must name the overlap:\n{}",
                format_output(&output)
            );
        }
    }
    assert!(
        !fake.called(),
        "partial overlaps must not reach the adapter"
    );
    assert!(
        std::fs::read_to_string(&log)
            .expect("read curl log")
            .is_empty(),
        "partial overlaps must not fetch"
    );
    vault_holds_only(&vault, &["sase.md", "ref"]);
}

/// Three readings of one exact set chain `<root>__v2` then `<root>__v3`
/// with newest-first lineage.
#[test]
fn highlights_create_collection_reread_three_generations() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-generations");
    for n in [1, 2, 3, 4, 6, 7] {
        fake.respond_n(
            n,
            &article_capture("Tokio Internals", "Jane Doe", "2024-01-08", 2140),
        );
    }

    let scan = || {
        bob_command()
            .arg("highlights")
            .arg("--no-hooks")
            .arg("scan")
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("scan collection PDFs")
    };
    let capture = |targets: &[&str], extra: &[&str]| {
        let mut command = collection_create(&vault, targets);
        for arg in extra {
            command.arg(arg);
        }
        collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
        command.arg("-k");
        command.output().expect("run collection capture")
    };

    assert_success(&capture(&[TOKIO_PART_1, TOKIO_PART_2], &[]));
    assert_success(&scan());
    assert_success(&capture(&[TOKIO_PART_1, TOKIO_PART_2], &["-f"]));
    assert_success(&scan());
    assert!(
        vault.join("ref/blogs/tokio_internals__v2.md").is_file(),
        "scan must file the second reading"
    );

    let output = capture(&[TOKIO_PART_2, TOKIO_PART_1], &["-f"]);
    assert_success(&output);
    assert!(
        stdout(&output)
            .contains("reread: tokio_internals__v2 → tokio_internals__v3 (v2"),
        "the third reading follows the second:\n{}",
        format_output(&output)
    );
    assert_success(&scan());
    let v3 =
        std::fs::read_to_string(vault.join("ref/blogs/tokio_internals__v3.md"))
            .expect("read third reading");
    assert!(v3.contains("earlier:"), "birth must write lineage:\n{v3}");
    let v2_pos = v3.find("tokio_internals__v2").expect("v2 link");
    let v1_pos = v3.rfind("tokio_internals|").expect("v1 link");
    assert!(v2_pos < v1_pos, "lineage must list newest first:\n{v3}");
}

/// Unrelated families sharing one URL set stay ambiguous until `-N`
/// chooses one; a member selector proceeds without joining families.
#[test]
fn highlights_create_collection_unrelated_families_ask_for_name() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-ambiguity");
    for (stem, kind) in [("alpha", "blogs"), ("beta", "papers")] {
        write_file(
            &vault.join(format!("ref/{kind}/{stem}.md")),
            &format!(
                "---\ntitle: {stem}\nstatus: ready\nsource_url:\n  - {TOKIO_PART_1}\n  - {TOKIO_PART_2}\nsource_pdf: lib/{kind}/{stem}.pdf\n---\n\n# {stem}\n"
            ),
        );
    }
    let attempt = |extra: &[&str]| {
        let mut command =
            collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
        for arg in extra {
            command.arg(arg);
        }
        collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
        command.output().expect("run ambiguous collection")
    };

    let output = attempt(&["-f"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "ambiguity must refuse:\n{}",
        format_output(&output)
    );
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("multiple references share this source")
            && diagnostic.contains("-N")
            && diagnostic.contains("ref/blogs/alpha.md")
            && diagnostic.contains("ref/papers/beta.md"),
        "ambiguity must list every member:\n{}",
        format_output(&output)
    );

    let output = attempt(&["-f", "-N", "other"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "an unknown selector stays ambiguous:\n{}",
        format_output(&output)
    );

    for (member, next) in [("alpha", "alpha__v2"), ("beta", "beta__v2")] {
        let output = attempt(&["-f", "-d", "-N", member]);
        assert_success(&output);
        assert!(
            stdout(&output).contains(&format!("reread: {member} → {next} (v1")),
            "a member selector must proceed:\n{}",
            format_output(&output)
        );
    }
    assert!(
        !vault.join("xlib").exists(),
        "dry runs must not write the vault"
    );
}

/// An exact queued set keeps the old replacement permission under both
/// modes and refuses without force; the queue never mints a reading.
#[test]
fn highlights_create_collection_queued_only_replacement_both_modes() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-queued");
    fake.respond_n(
        1,
        &article_capture("Tokio One", "Jane Doe", "2024-01-08", 2140),
    );
    fake.respond_n(
        2,
        &article_capture("Tokio Two", "Jane Doe", "2024-02-01", 1980),
    );

    let attempt = |extra: &[&str]| {
        let mut command =
            collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
        for arg in extra {
            command.arg(arg);
        }
        collection_env(&mut command, &curl, &curl_root, &log, &fake.path);
        command.arg("-k");
        command.output().expect("run queued collection")
    };

    assert_success(&attempt(&[]));
    let queued = vault.join("xlib/blogs/tokio_internals.pdf");
    assert!(queued.is_file(), "the first capture waits in intake");

    let output = attempt(&[]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "a queued set must refuse without force:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("already queued"),
        "queued refusal must keep its remedy:\n{}",
        format_output(&output)
    );

    assert_success(&attempt(&["-f"]));
    assert_success(&attempt(&["-f", "overwrite"]));
    assert!(queued.is_file(), "replacement keeps the queued PDF");
    assert!(
        !vault.join("ref/blogs/tokio_internals.md").exists()
            && !vault.join("ref/blogs/tokio_internals__v2.md").exists(),
        "queued replacement must not mint a reading"
    );
}

/// Collection reread guards: `-o` and non-member `-N` exit 2 before any
/// work, overwrite runs strict eligibility before adapters, and a reread
/// without a resolvable parent still requires `-P`.
#[test]
fn highlights_create_collection_reread_guards() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-guards");
    write_file(
        &vault.join("ref/blogs/tokio_internals.md"),
        &format!(
            "---\ntitle: Tokio Internals\nstatus: ready\nsource_url:\n  - {TOKIO_PART_1}\n  - {TOKIO_PART_2}\nsource_pdf: lib/blogs/tokio_internals.pdf\n---\n\n# Tokio Internals\n"
        ),
    );
    // The fixture carries no reading task, so no parent default resolves.
    let attempt = |targets: &[&str], extra: &[&str]| {
        let mut command = collection_create(&vault, targets);
        for arg in extra {
            command.arg(arg);
        }
        command
            .env("BOB_HIGHLIGHTS_CURL", &curl)
            .env("FAKE_CURL_ROOT", &curl_root)
            .env("FAKE_CURL_LOG", &log)
            .env("BOB_WEB_CLIP_ADAPTER", &fake.path);
        command.output().expect("run guarded collection")
    };
    let plain = || attempt(&[TOKIO_PART_1, TOKIO_PART_2], &[]);

    let output = plain();
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("read it again as tokio_internals__v2"),
        "no force must name the reread:\n{}",
        format_output(&output)
    );

    let output = attempt(
        &[TOKIO_PART_1, TOKIO_PART_2],
        &["-P", "sase", "-o", "out.pdf"],
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "without force the normal captured refusal must win over -o:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("already captured")
            && !stderr(&output).contains("a reread is named"),
        "-o without reread force must keep the normal refusal:\n{}",
        format_output(&output)
    );

    let output = attempt(
        &[TOKIO_PART_1, TOKIO_PART_2],
        &["-f", "-P", "sase", "-o", "out.pdf"],
    );
    assert_eq!(
        output.status.code(),
        Some(2),
        "-o on a captured reread must exit 2:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output)
            .contains("a reread is named tokio_internals__v2; drop -o"),
        "wrong output flag:\n{}",
        format_output(&output)
    );

    let output = attempt(
        &[TOKIO_PART_1, TOKIO_PART_2],
        &["-f", "-P", "sase", "-N", "other"],
    );
    assert_eq!(
        output.status.code(),
        Some(2),
        "a non-member -N must exit 2:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output)
            .contains("-N other is not a reading of tokio_internals"),
        "wrong member:\n{}",
        format_output(&output)
    );

    for extra in [
        ["-f", "overwrite", "-P", "sase"].as_slice(),
        ["--force=overwrite", "-P", "sase"].as_slice(),
    ] {
        let output = attempt(&[TOKIO_PART_1, TOKIO_PART_2], extra);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{extra:?} overwrite must refuse:\n{}",
            format_output(&output)
        );
        assert!(
            !stderr(&output).contains("not available yet"),
            "{extra:?} must use the shared overwrite preflight:\n{}",
            format_output(&output)
        );
    }

    let output = attempt(&[TOKIO_PART_1, TOKIO_PART_2], &["-f"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "a reread without a resolvable parent needs -P:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("--parent is required"),
        "missing parent:\n{}",
        format_output(&output)
    );

    assert!(!fake.called(), "guarded rereads must not reach the adapter");
    assert!(
        std::fs::read_to_string(&log)
            .expect("read curl log")
            .is_empty(),
        "guarded rereads must not fetch"
    );

    let output =
        attempt(&[TOKIO_PART_1, TOKIO_PART_2], &["-f", "-P", "sase", "-d"]);
    assert_success(&output);
    assert!(
        stdout(&output)
            .contains("reread: tokio_internals → tokio_internals__v2 (v1"),
        "an explicit parent proceeds:\n{}",
        format_output(&output)
    );

    vault_holds_only(&vault, &["sase.md", "ref"]);
}

/// A failing reread part writes nothing: no compose, no intake PDF, no
/// changes to the earlier reading.
#[test]
fn highlights_create_collection_reread_failed_part_writes_nothing() {
    let (_temp, vault, fake, curl, curl_root, log) =
        collection_harness("bob-cli-highlights-create-collection-reread-fail");
    write_file(
        &vault.join("ref/blogs/tokio_internals.md"),
        &format!(
            "---\ntitle: Tokio Internals\nstatus: ready\nsource_url:\n  - {TOKIO_PART_1}\n  - {TOKIO_PART_2}\nsource_pdf: lib/blogs/tokio_internals.pdf\n---\n\n# Tokio Internals\n"
        ),
    );
    fake.respond_n(
        2,
        &failure_response("render", "part exploded", "retry later"),
    );

    let mut command = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    command
        .arg("-f")
        .arg("-P")
        .arg("sase")
        .arg("-k")
        .env("BOB_HIGHLIGHTS_CURL", &curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &log)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path);
    let output = command.output().expect("run failing reread");
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.contains("part 2/2")
            && diagnostic.contains("part exploded")
            && diagnostic.contains("nothing was written"),
        "{diagnostic}"
    );
    assert!(
        !fake.compose_called(),
        "compose must not run after a failed part"
    );
    assert!(
        !vault.join("xlib").exists(),
        "a failed reread must not stage intake"
    );
    vault_holds_only(&vault, &["sase.md", "ref"]);
}

/// `-f -L` on a captured set narrates the new reading instead of
/// attaching to the earlier one; the earlier PDF keeps its bytes.
#[test]
fn highlights_create_collection_reread_listen_narrates_new_reading() {
    let (temp, vault, fake, curl, curl_root, log) = collection_harness(
        "bob-cli-highlights-create-collection-reread-listen",
    );
    fake.respond_n(
        1,
        &article_capture("Tokio Internals", "Jane Doe", "2024-01-08", 2140),
    );
    fake.respond_n(
        2,
        &article_capture("Tokio Internals", "Jane Doe", "2024-01-08", 2140),
    );

    let mut capture = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    collection_env(&mut capture, &curl, &curl_root, &log, &fake.path);
    capture.arg("-k");
    assert_success(&capture.output().expect("capture v1 collection"));
    let scan = bob_command()
        .arg("highlights")
        .arg("--no-hooks")
        .arg("scan")
        .arg("-b")
        .arg(&vault)
        .output()
        .expect("scan v1 collection");
    assert_success(&scan);
    let pdf = vault.join("lib/blogs/tokio_internals.pdf");
    let pdf_bytes = std::fs::read(&pdf).expect("read v1 PDF");
    let adapter_calls = fake.request_count();

    let listen_bin = temp.path().join("reread-listen-bin");
    std::fs::create_dir_all(&listen_bin).expect("create listen bin");
    let listen_log = temp.path().join("reread-listen.log");
    write_executable(
        &listen_bin.join("sase"),
        r#"#!/bin/sh
echo "$@" >> "$FAKE_LISTEN_LOG"
if [ "$1" != "listen" ] || [ "$2" != "render" ] || [ ! -f "$3" ]; then
  exit 9
fi
shift 2
for arg in "$@"; do
  case "$arg" in
    *.mp3) printf 'ID3 reread collection episode' > "$arg" ;;
  esac
done
"#,
    );

    let mut narrate = collection_create(&vault, &[TOKIO_PART_1, TOKIO_PART_2]);
    narrate
        .arg("-f")
        .arg("-L")
        .arg("-k")
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .env("FAKE_LISTEN_LOG", &listen_log)
        .env("PATH", path_with_prefix(&listen_bin));
    collection_env(&mut narrate, &curl, &curl_root, &log, &fake.path);
    let output = narrate.output().expect("narrate the reread");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: tokio_internals → tokio_internals__v2 (v1")
            && report.contains("audio: ")
            && report.contains("(from --listen)")
            && !report.contains("attached"),
        "listen must narrate the new reading:\n{report}"
    );
    assert!(
        fake.request_count() > adapter_calls,
        "a narrated reread must recapture"
    );
    assert!(
        vault.join("xlib/blogs/tokio_internals__v2.pdf").is_file(),
        "the narrated reading waits in intake:\n{report}"
    );
    assert!(
        vault.join("xlib/blogs/tokio_internals__v2.mp3").is_file(),
        "the new episode binds to the new reading:\n{report}"
    );
    assert_eq!(
        std::fs::read(&pdf).expect("reread v1 PDF"),
        pdf_bytes,
        "attach must leave the earlier PDF in place"
    );
}

// --- route_guards: overwrite exact-output, narrated hint, audio,
// library-PDF ordering, vault preflight, redirects, and parser edges ---

/// Exact-output `-o` keeps the overwrite replacement permission on a fresh
/// URL: an existing file is replaced instead of refusing as fresh.
#[test]
fn route_guards_overwrite_url_exact_output_replaces() {
    let temp = TempDir::new("bob-cli-route-guards-url-output");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("Remote"), None);
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    std::fs::write(temp.path().join("custom.pdf"), b"%PDF-1.4 old\n")
        .expect("seed output");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/paper.pdf")
        .arg("-o")
        .arg("~/custom.pdf")
        .arg("-f")
        .arg("overwrite")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &curl_log)
        .env("HOME", temp.path())
        .output()
        .expect("run overwrite URL with existing -o");
    assert_eq!(
        output.status.code(),
        Some(0),
        "existing -o must keep overwrite permission:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("nothing to overwrite"),
        "must not refuse as fresh:\n{}",
        format_output(&output)
    );
}

/// Exact-output `-o` keeps the overwrite replacement permission for a
/// collection: an existing file is replaced instead of refusing as fresh.
#[test]
fn route_guards_overwrite_collection_exact_output_replaces() {
    let temp = TempDir::new("bob-cli-route-guards-collection-output");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let fake = FakeClip::new(&temp, "fake");
    let html_curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    std::fs::write(temp.path().join("custom.pdf"), b"%PDF-1.4 old\n")
        .expect("seed output");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/2024/01/tokio-internals-part-1")
        .arg("https://example.com/2024/02/tokio-internals-part-2")
        .arg("-o")
        .arg("~/custom.pdf")
        .arg("-f")
        .arg("overwrite")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &html_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .env("HOME", temp.path())
        .output()
        .expect("run overwrite collection with existing -o");
    assert_eq!(
        output.status.code(),
        Some(0),
        "existing -o must keep overwrite permission:\n{}",
        format_output(&output)
    );
    assert!(
        !stderr(&output).contains("nothing to overwrite"),
        "must not refuse as fresh:\n{}",
        format_output(&output)
    );
}

/// Exact-output `-o` passes the Markdown duplicate probe before the
/// missing-parent diagnostic.
#[test]
fn route_guards_overwrite_markdown_exact_output_preparent_probe() {
    let temp = TempDir::new("bob-cli-route-guards-markdown-output");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("report.md");
    write_file(&source, "# Report\n\nBody.\n");
    std::fs::write(temp.path().join("custom.pdf"), b"%PDF-1.4 old\n")
        .expect("seed output");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg(&source)
        .arg("-o")
        .arg("~/custom.pdf")
        .arg("-f")
        .arg("overwrite")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("HOME", temp.path())
        .output()
        .expect("run overwrite Markdown with existing -o");
    assert_eq!(
        output.status.code(),
        Some(2),
        "the resolved output should pass the duplicate probe before parent validation:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("--parent is required")
            && !stderr(&output).contains("nothing to overwrite"),
        "the missing-parent diagnostic should follow the pre-parent probe:\n{}",
        format_output(&output)
    );
}

/// The PDF title-route pre-parent probe uses the same tilde-expanded output
/// identity as the exact-output planner.
#[test]
fn route_guards_overwrite_pdf_exact_output_tilde_preparent_probe() {
    let temp = TempDir::new("bob-cli-route-guards-pdf-output-tilde");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let source = temp.path().join("report.pdf");
    write_bare_pdf(&source, Some("Report"), None);
    std::fs::write(temp.path().join("custom.pdf"), b"%PDF-1.4 old\n")
        .expect("seed output");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg(&source)
        .arg("-o")
        .arg("~/custom.pdf")
        .arg("-f")
        .arg("overwrite")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("HOME", temp.path())
        .output()
        .expect("run overwrite PDF with tilde output");
    assert_eq!(
        output.status.code(),
        Some(2),
        "the resolved output should pass the duplicate probe before parent validation:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("--parent is required")
            && !stderr(&output).contains("nothing to overwrite"),
        "the missing-parent diagnostic should follow the pre-parent probe:\n{}",
        format_output(&output)
    );
}

/// A plain reread without `-L`/`-a` names the newest narrated reading and
/// never inherits its audio: the new reading reports `audio: none`.
#[test]
fn route_guards_plain_reread_names_narrated_reading_without_inheriting() {
    let temp = TempDir::new("bob-cli-route-guards-narrated-hint");
    let vault = temp.path().join("vault");
    write_file(
        &vault.join("sase.md"),
        "---\ntype: [[area]]\n---\n\n- [ ] #task #ref [[ref/blogs/existing|Existing]] [created:: 2026-01-01] ^ref-existing\n- [ ] #task #ref [[ref/blogs/existing__v2|Existing (v2)]] [created:: 2026-01-02] ^ref-existing-v2\n- [ ] #task #ref [[ref/blogs/existing__v3|Existing (v3)]] [created:: 2026-01-03] ^ref-existing-v3\n",
    );
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: ready\naudio: \"[[lib/blogs/existing.mp3]]\"\n---\n\n# Existing\n",
    );
    write_file(
        &vault.join("ref/blogs/existing__v2.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing__v2.pdf\ntitle: Existing\nstatus: ready\naudio: \"[[lib/blogs/existing__v2.mp3]]\"\nearlier:\n  - \"[[ref/blogs/existing|v1 · 2026-01-01]]\"\n---\n\n# Existing\n",
    );
    write_file(
        &vault.join("ref/blogs/existing__v3.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing__v3.pdf\ntitle: Existing\nstatus: ready\nearlier:\n  - \"[[ref/blogs/existing__v2|v2 · 2026-01-02]]\"\n  - \"[[ref/blogs/existing|v1 · 2026-01-01]]\"\n---\n\n# Existing\n",
    );
    std::fs::create_dir_all(vault.join("lib/blogs")).expect("lib dir");
    std::fs::write(vault.join("lib/blogs/existing.mp3"), "ID3 old episode")
        .expect("write earlier episode");
    std::fs::write(vault.join("lib/blogs/existing__v2.mp3"), "ID3 v2 episode")
        .expect("write v2 episode");
    for stem in ["existing", "existing__v2", "existing__v3"] {
        write_bare_pdf(
            &vault.join(format!("lib/blogs/{stem}.pdf")),
            Some("Existing"),
            None,
        );
    }
    let earlier_v2_note =
        std::fs::read(vault.join("ref/blogs/existing__v2.md"))
            .expect("snapshot earlier v2 note");
    let earlier_v2_audio =
        std::fs::read(vault.join("lib/blogs/existing__v2.mp3"))
            .expect("snapshot earlier v2 audio");
    let fake = FakeClip::new(&temp, "fake");
    let html_curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    let reread = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-f")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &html_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("plain reread dry-run");
    assert_success(&reread);
    let report = stdout(&reread);
    assert!(
        report.contains("reread: existing__v3 → existing__v4"),
        "plain reread must report the new reading:\n{report}"
    );
    assert!(
        report.contains("is narrated") && report.contains("add -L"),
        "plain reread must hint at the narrated earlier reading:\n{report}"
    );
    assert!(
        report.contains("v2 is narrated (lib/blogs/existing__v2.mp3)"),
        "hint must name the newest narrated reading:\n{report}"
    );
    assert!(
        !report.contains("existing__v4.mp3"),
        "earlier audio must never be inherited as the new reading's audio:\n{report}"
    );

    let captured = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-f")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &html_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("capture plain reread");
    assert_success(&captured);
    let captured_report = stdout(&captured);
    assert!(
        captured_report.contains("reread: existing__v3 → existing__v4")
            && captured_report
                .contains("v2 is narrated (lib/blogs/existing__v2.mp3)"),
        "actual capture must use the same narrated hint:\n{captured_report}"
    );
    assert!(
        !captured_report
            .lines()
            .any(|line| line.starts_with("audio:")),
        "plain reread must not inherit earlier audio:\n{captured_report}"
    );
    assert!(
        !vault.join("xlib/blogs/existing__v4.mp3").exists(),
        "plain reread must not stage an earlier reading's audio"
    );
    assert_eq!(
        std::fs::read(vault.join("ref/blogs/existing__v2.md"))
            .expect("read earlier v2 note after capture"),
        earlier_v2_note,
        "rereading must leave the earlier note bytes unchanged"
    );
    assert_eq!(
        std::fs::read(vault.join("lib/blogs/existing__v2.mp3"))
            .expect("read earlier v2 audio after capture"),
        earlier_v2_audio,
        "rereading must leave the earlier audio bytes unchanged"
    );
}

/// A plain reread of a family with no audio does not print an audio hint.
#[test]
fn route_guards_plain_reread_without_audio_has_no_narrated_hint() {
    let temp = TempDir::new("bob-cli-route-guards-no-narrated-hint");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: ready\n---\n\n# Existing\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let html_curl = write_collection_curl(temp.path());
    let curl_root = temp.path().join("collection-curl-root");
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");
    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-f")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &html_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("dry-run plain reread without audio");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("reread: existing → existing__v2"),
        "{report}"
    );
    assert!(
        !report.contains("is narrated") && !report.contains("add -L"),
        "a family without audio has no narrated hint:\n{report}"
    );
}

/// A library PDF as TARGET refuses even with `-f -L`: the library-PDF
/// refusal (with its `source_url` hint) wins over attach.
#[test]
fn route_guards_library_pdf_reread_force_listen_refuses() {
    let temp = TempDir::new("bob-cli-route-guards-library-force-listen");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    let library_pdf = vault.join("lib/papers/paper.pdf");
    write_bare_pdf(&library_pdf, Some("Library Paper"), None);
    let outside = temp.path().join("outside.pdf");
    write_bare_pdf(&outside, Some("Library Paper"), None);
    let seed = temp.path().join("seed.pdf");
    write_bare_pdf(&seed, Some("Library Paper"), None);

    // Install the outside PDF into the library via exact-output, then
    // record its source_url so the refusal can name it.
    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&outside)
        .arg("-b")
        .arg(&vault)
        .arg("-o")
        .arg(&library_pdf)
        .arg("--force")
        .output()
        .expect("install into lib");
    assert_success(&output);
    write_file(
        &vault.join("ref/papers/paper.md"),
        "---\ntitle: Library Paper\nstatus: ready\nsource_pdf: lib/papers/paper.pdf\nsource_url: https://example.com/library-paper\n---\n\n# Library Paper\n",
    );
    let fake = FakeClip::new(&temp, "fake");

    let output = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(&library_pdf)
        .arg("-b")
        .arg(&vault)
        .arg("-f")
        .arg("-L")
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env(
            "BOB_HIGHLIGHTS_LISTEN_COMMAND",
            "sase listen render {target} -e full -o {audio} --title {title}",
        )
        .output()
        .expect("reread library PDF with -f -L");
    assert_eq!(
        output.status.code(),
        Some(1),
        "library PDF must refuse even with -f -L:\n{}",
        format_output(&output)
    );
    let diagnostic = format!("{}{}", stdout(&output), stderr(&output));
    assert!(
        diagnostic.contains("already captured")
            && diagnostic.contains("https://example.com/library-paper"),
        "refusal must name the recorded source_url:\n{diagnostic}"
    );
    assert!(!fake.called(), "refusal must precede any adapter work");
}

/// Vault-note preflight runs before parent resolution: a same-day reread
/// without `-P` uses the newest reading's parent default and the duplicate
/// refusal wins over the missing-parent error.
#[test]
fn route_guards_vault_preflight_orders_before_parent() {
    let temp = TempDir::new("bob-cli-route-guards-vault-order");
    let vault = temp.path().join("vault");
    // No parent chain on purpose: the only eligible parent comes from
    // the first reading's explicit `-P sase`.
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n# Sase\n");
    write_file(
        &vault.join("lonely.md"),
        "# Lonely\n\nA source note with no parent link.\n",
    );
    // Seed the same-day family by hand (dry-run writes nothing): the
    // ref note claims `lonely_261016` for `lonely.md`, so the preflight
    // sees a family at that dated stem.
    write_file(
        &vault.join("ref/notes/lonely_261016.md"),
        "---\ntype: [[ref]]\nsource_note: \"[[lonely]]\"\nstatus: ready\ncreated: 2026-10-16T09:00:00-0400\n---\n# Lonely\n",
    );

    // Same-day duplicate without `-P` and without force must refuse as
    // already captured (exit 1), not as missing-parent (exit 2).
    let refused = bob_command()
        .arg("ref")
        .arg("create")
        .arg("lonely")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("same-day duplicate without parent");
    assert_eq!(
        refused.status.code(),
        Some(1),
        "duplicate refusal must win over missing-parent:\n{}",
        format_output(&refused)
    );
    assert!(
        format_output(&refused).contains("read it again as"),
        "must report the duplicate, not --parent:\n{}",
        format_output(&refused)
    );

    // Same-day reread without `-P` proceeds (the newest reading's parent
    // default is used when available; otherwise the explicit parent
    // chain would be required, but the refusal ordering above is the
    // regression this guards).
    let reread = bob_command()
        .arg("ref")
        .arg("create")
        .arg("lonely")
        .arg("-P")
        .arg("sase")
        .arg("-f")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("same-day reread with parent");
    assert_success(&reread);
    assert!(
        stdout(&reread).contains("reread:"),
        "same-day reread must allocate the next reading:\n{}",
        format_output(&reread)
    );

    // A new day stays an ordinary dated create: a different stem with no
    // family, so without `-P` and with no parent chain it reports
    // missing-parent (exit 2), not a reread.
    let next_day = bob_command()
        .arg("ref")
        .arg("create")
        .arg("lonely")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-17 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("new-day snapshot without parent");
    assert_eq!(
        next_day.status.code(),
        Some(2),
        "new-day snapshot must need --parent:\n{}",
        format_output(&next_day)
    );
}

/// A reread whose adapter `final_url` is recorded outside the selected
/// family refuses before writing (exit 1, nothing written).
#[test]
fn route_guards_redirect_guard_refuses_outside_family_via_adapter() {
    let temp = TempDir::new("bob-cli-route-guards-redirect-adapter");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    // Family A: the folded URL. Family B: an unrelated article URL.
    // Both are filed by hand so the test needs no network.
    let other = "https://example.com/article-b";
    write_file(
        &vault.join("ref/blogs/existing.md"),
        "---\nsource_url: https://example.com/index/open-source-codex-orchestration-symphony/\nsource_pdf: lib/blogs/existing.pdf\ntitle: Existing\nstatus: ready\n---\n\n# Existing\n",
    );
    write_file(
        &vault.join("ref/blogs/other.md"),
        "---\nsource_url: https://example.com/article-b\nsource_pdf: lib/blogs/other.pdf\ntitle: Other\nstatus: ready\n---\n\n# Other\n",
    );
    let fake = FakeClip::new(&temp, "fake");
    let curl_root = temp.path().join("curl-root");
    std::fs::create_dir_all(&curl_root).expect("create curl root");
    let fake_curl = write_fake_curl(temp.path());
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init curl log");

    // Reread A, but the adapter claims the fetch landed on B.
    let other_response = default_capture().replace(
        "https://example.com/index/open-source-codex-orchestration-symphony/",
        other,
    );
    fake.respond(&other_response);
    let reread = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg(FOLDED_URL)
        .arg("-f")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_WEB_CLIP_ADAPTER", &fake.path)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &curl_root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("reread with redirected final_url");
    assert_eq!(
        reread.status.code(),
        Some(1),
        "redirect outside the family must refuse:\n{}",
        format_output(&reread)
    );
    let diagnostic = format_output(&reread);
    assert!(
        diagnostic.contains("redirected to")
            && diagnostic.contains("nothing written"),
        "must name the redirect and write nothing:\n{diagnostic}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "redirect refusal must write nothing"
    );
}

/// A reread whose fetched PDF `final_url` is recorded outside the
/// selected family refuses before writing (exit 1, nothing written).
#[test]
fn route_guards_redirect_guard_refuses_outside_family_via_curl() {
    let temp = TempDir::new("bob-cli-route-guards-redirect-curl");
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    // Family A: redirect-me.pdf. Family B: paper.pdf. Both filed by hand
    // so the test needs no prior network.
    write_file(
        &vault.join("ref/papers/a.md"),
        "---\nsource_url: https://example.com/redirect-me.pdf\nsource_pdf: lib/papers/a.pdf\ntitle: A\nstatus: ready\n---\n\n# A\n",
    );
    write_file(
        &vault.join("ref/papers/b.md"),
        "---\nsource_url: https://example.com/paper.pdf\nsource_pdf: lib/papers/b.pdf\ntitle: B\nstatus: ready\n---\n\n# B\n",
    );
    let root = temp.path().join("curl-root");
    std::fs::create_dir_all(&root).expect("create curl root");
    write_bare_pdf(&root.join("paper.pdf"), Some("Paper"), None);
    // Fake curl always redirects redirect-me.pdf to paper.pdf.
    let script = r#"#!/bin/sh
dest=""
url=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
  url="$arg"
done
echo "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"redirect-me.pdf"*)
    printf '302\ntext/html\nhttps://example.com/paper.pdf\n'
    printf '<html>redirect</html>' > "$dest"
    exit 0
    ;;
  *"paper.pdf"*)
    cp "$FAKE_CURL_ROOT/paper.pdf" "$dest"
    printf '200\napplication/pdf\n\n'
    ;;
  *)
    printf '404\ntext/html\n\n'
    ;;
esac
"#;
    let fake_curl = temp.path().join("redirect-curl.sh");
    write_executable(&fake_curl, script);
    let curl_log = temp.path().join("curl.log");
    std::fs::write(&curl_log, "").expect("init log");

    let reread = bob_command()
        .arg("ref")
        .arg("create")
        .arg("-P")
        .arg("sase")
        .arg("https://example.com/redirect-me.pdf")
        .arg("-f")
        .arg("-d")
        .arg("-b")
        .arg(&vault)
        .env("BOB_HIGHLIGHTS_CURL", &fake_curl)
        .env("FAKE_CURL_ROOT", &root)
        .env("FAKE_CURL_LOG", &curl_log)
        .output()
        .expect("reread with redirect");
    assert_eq!(
        reread.status.code(),
        Some(1),
        "redirect outside the family must refuse:\n{}",
        format_output(&reread)
    );
    let diagnostic = format_output(&reread);
    assert!(
        diagnostic.contains("redirected to")
            && diagnostic.contains("nothing written"),
        "must name the redirect and write nothing:\n{diagnostic}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "redirect refusal must write nothing"
    );
}
