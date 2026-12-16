//! Reading copies of kept versions over scratch vaults: the duplicate key
//! (version, target, options), the render lock, and printing from kept
//! bytes through intake.

use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

use super::{print, ReadingOutcome, ReadingRequest};
use crate::native::{
    env::TestEnvGuard,
    highlights_ref::create::NotePrintOptions,
    kept_versions::{self, Layout, SnapshotMode},
    snapshots::{
        history::{SubjectHistory, VersionRow},
        tests::{Vault, INNER, WHAT},
    },
};

const NOW: &str = "2026-12-15 10:00:00";
const HOST: &str = "---\nparent: \"[[Area]]\"\n---\n# Host\n\nIntro line.\n\n![[part]]\n\n- a passing thought #hide\n- [ ] Open task\n";
const PART: &str = "# Part\n\nOriginal embed text.\n";
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n# Area\n";

const CLOSED: NotePrintOptions = NotePrintOptions {
    closed: true,
    show_hidden: false,
};

/// Thread-local environment for one test: a scratch home, config, state,
/// and cache, a fixed clock, and nothing filed at birth.
pub(in crate::native::snapshots) fn hermetic(
    vault: &Vault,
    extra: &[(&str, &OsStr)],
) -> TestEnvGuard {
    let home = vault.root.join(".home");
    let paths = ["home", "config", "state", "cache"].map(|name| {
        let path = home.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    });
    let mut vars: Vec<(&str, Option<&OsStr>)> = vec![
        ("HOME", Some(paths[0].as_os_str())),
        ("XDG_CONFIG_HOME", Some(paths[1].as_os_str())),
        ("XDG_STATE_HOME", Some(paths[2].as_os_str())),
        ("XDG_CACHE_HOME", Some(paths[3].as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW))),
        ("TZ", Some(OsStr::new("UTC"))),
        ("BOB_HIGHLIGHTS_INGEST_ON_CREATE", Some(OsStr::new("0"))),
        (
            "BOB_PANDOC_COMMAND",
            Some(OsStr::new("/missing/bob-test-pandoc")),
        ),
    ];
    for (key, value) in extra {
        vars.retain(|(existing, _)| existing != key);
        vars.push((key, Some(value)));
    }
    TestEnvGuard::set(&vars)
}

fn note_vault() -> Vault {
    let vault = Vault::new();
    vault.write("Area.md", AREA);
    vault.write("notes/host.md", HOST);
    vault.write("notes/part.md", PART);
    vault
}

fn row<'h>(history: &'h SubjectHistory, id: &str) -> &'h VersionRow {
    history
        .versions
        .iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no version {id}"))
}

fn request<'a>(
    vault: &'a Vault,
    history: &'a SubjectHistory,
    version: &'a VersionRow,
    target: &'a str,
) -> ReadingRequest<'a> {
    ReadingRequest {
        bob_dir: &vault.root,
        history,
        version,
        target,
        options: NotePrintOptions::default(),
        parent: None,
        again: false,
        write: false,
    }
}

fn assert_state(outcome: &ReadingOutcome, state: &str) {
    assert_eq!(outcome.state, state, "{outcome:?}");
}

#[test]
fn a_target_printed_with_the_same_options_is_not_printed_again() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.reading(
        "host_261214",
        "notes/host",
        Some(&digest),
        "2026-12-14T09:05:00+0000",
        &[],
    );
    let history = vault.history("notes/host.md");
    let version = row(&history, &v1);
    assert_eq!(version.readings.len(), 1);

    let outcome = print(&request(&vault, &history, version, "notes/host.md"));
    assert_state(&outcome, "exists");
    assert_eq!(
        outcome.reference.as_deref(),
        Some("ref/notes/host_261214.md")
    );
    assert_eq!(outcome.target, "notes/host");
    assert_eq!(outcome.printed_from, None);

    // Other options are another print, and `-a` prints another anyway.
    let closed = print(&ReadingRequest {
        options: CLOSED,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&closed, "would_file");
    assert_eq!(closed.options, ["closed"]);
    assert_eq!(
        closed.task,
        Some(serde_json::json!({"note": "Area.md", "block_id": null}))
    );
    let again = print(&ReadingRequest {
        again: true,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&again, "would_file");
}

#[test]
fn another_page_of_the_same_album_version_is_not_a_duplicate() {
    let vault = Vault::album();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "eat.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.reading(
        "inner_261214",
        INNER,
        Some(&digest),
        "2026-12-14T09:05:00+0000",
        &[],
    );
    let history = vault.history("eat.md");
    let version = row(&history, &v1);

    let inner_page = format!("{INNER}.md");
    let inner = print(&request(&vault, &history, version, &inner_page));
    assert_state(&inner, "exists");
    assert_eq!(
        inner.reference.as_deref(),
        Some("ref/notes/inner_261214.md")
    );

    // The album and a record print from the same version: each is a page
    // of its own, printed only from the kept files.
    for page in ["eat.md", "eat/r4.md", &format!("{WHAT}.md")] {
        let outcome = print(&request(&vault, &history, version, page));
        assert_state(&outcome, "would_file");
        assert_eq!(outcome.error, None, "{page}");
        assert_eq!(outcome.target, page.trim_end_matches(".md"));
    }
}

#[test]
fn a_record_added_after_the_keep_never_reaches_the_print() {
    let vault = Vault::album();
    let _env = hermetic(&vault, &[]);
    let (v1, _) = vault.keep(
        "eat.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.write(
        "eat/r7.md",
        &crate::native::highlights_ref::note_snapshot::album_projection::tests::record(
            "Late Card", "what", Some("seed"), "", "",
        ),
    );
    fs::write(
        vault.root.join("eat/r1.md"),
        "---\ntype: [[record]]\n---\nmangled\n",
    )
    .unwrap();
    let history = vault.history("eat.md");
    // The post-render check passes only when the print read exactly the
    // kept album: the added record and the mangled one were never read.
    for page in ["eat.md", &format!("{WHAT}.md")] {
        let outcome =
            print(&request(&vault, &history, row(&history, &v1), page));
        assert_state(&outcome, "would_file");
        assert_eq!(outcome.error, None, "{page}");
    }
}

#[test]
fn an_unchanged_target_names_the_copy_an_earlier_version_made() {
    let vault = Vault::album();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "eat.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.reading(
        "inner_261214",
        INNER,
        Some(&digest),
        "2026-12-14T09:05:00+0000",
        &[],
    );
    // Edit a record outside the inner track.
    vault.write(
        "eat/r1.md",
        &crate::native::highlights_ref::note_snapshot::album_projection::tests::record(
            "What Full", "what", Some("seed"), "An edited claim.", "",
        ),
    );
    let (v2, _) = vault.keep(
        "eat.md",
        "2026-12-14T10:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let history = vault.history("eat.md");
    let latest = row(&history, &v2);
    let inner_page = format!("{INNER}.md");

    let inner = print(&request(&vault, &history, latest, &inner_page));
    assert_state(&inner, "exists");
    assert_eq!(
        inner.reference.as_deref(),
        Some("ref/notes/inner_261214.md")
    );
    assert_eq!(inner.printed_from.as_deref(), Some(v1.as_str()));

    // The edited track prints, and `-a` reprints the unchanged one.
    let what = print(&request(&vault, &history, latest, &format!("{WHAT}.md")));
    assert_state(&what, "would_file");
    let again = print(&ReadingRequest {
        again: true,
        ..request(&vault, &history, latest, &inner_page)
    });
    assert_state(&again, "would_file");

    // Once the inner track changes, the old copy no longer answers.
    vault.write(
        "eat/r4.md",
        &crate::native::highlights_ref::note_snapshot::album_projection::tests::record(
            "Inner Card", "inner", Some("seed"), "Now with a claim.", "",
        ),
    );
    let (v3, _) = vault.keep(
        "eat.md",
        "2026-12-14T11:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let history = vault.history("eat.md");
    let changed =
        print(&request(&vault, &history, row(&history, &v3), &inner_page));
    assert_state(&changed, "would_file");
}

#[test]
fn a_version_about_to_be_kept_also_finds_the_earlier_copy() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.reading(
        "host_261214",
        "notes/host",
        Some(&digest),
        "2026-12-14T09:05:00+0000",
        &[],
    );
    let history = vault.history("notes/host.md");
    // The same files under a new id, as a preview of an unchanged keep
    // would plan them.
    let planned = VersionRow {
        id: "2026-12-15_1000--planned".to_string(),
        readings: Vec::new(),
        ..row(&history, &v1).clone()
    };
    let outcome = print(&request(&vault, &history, &planned, "notes/host.md"));
    assert_state(&outcome, "exists");
    assert_eq!(outcome.printed_from.as_deref(), Some(v1.as_str()));
}

#[test]
fn a_copy_waiting_in_the_queue_counts_for_its_target_and_options_only() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let pdf = b"%PDF-queued";
    vault.write("xlib/notes/host_261214.pdf", "%PDF-queued");
    vault.write(
        ".bob/ref-sources/notes/host_261214--0123456789ab/code.json",
        &serde_json::json!({
            "version": 1,
            "captured_at": "2026-12-14T09:05:00Z",
            "source": {
                "source_note": "notes/host",
                "source_note_sha256": digest,
                "source_note_options": ["closed"],
            },
            "pdf": {"sha256": kept_versions::sha256_hex(pdf)},
        })
        .to_string(),
    );
    let history = vault.history("notes/host.md");
    let version = row(&history, &v1);

    let closed = print(&ReadingRequest {
        options: CLOSED,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&closed, "queued");
    assert_eq!(
        closed.reference.as_deref(),
        Some("xlib/notes/host_261214.pdf")
    );
    let default = print(&request(&vault, &history, version, "notes/host.md"));
    assert_state(&default, "would_file");
}

#[test]
fn a_sectioned_copy_does_not_answer_a_default_request() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.reading(
        "host_261214",
        "notes/host",
        Some(&digest),
        "2026-12-14T09:05:00+0000",
        &["section:Intro"],
    );
    let history = vault.history("notes/host.md");
    let version = row(&history, &v1);
    assert_eq!(version.readings.len(), 1);
    assert_eq!(
        version.readings[0].options,
        vec!["section:Intro".to_string()]
    );
    let default = print(&request(&vault, &history, version, "notes/host.md"));
    assert_state(&default, "would_file");
}

#[test]
fn a_version_another_host_kept_for_reading_is_printed_there() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, _) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::Reading,
    );
    let history = vault.history("notes/host.md");
    let outcome = print(&request(
        &vault,
        &history,
        row(&history, &v1),
        "notes/host.md",
    ));
    assert_state(&outcome, "elsewhere");
    let again = print(&ReadingRequest {
        again: true,
        ..request(&vault, &history, row(&history, &v1), "notes/host.md")
    });
    assert_state(&again, "would_file");
}

#[test]
fn a_second_render_of_the_same_copy_reports_busy() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, _) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let history = vault.history("notes/host.md");
    let version = row(&history, &v1);
    let key = format!("{v1}\0notes/host\0closed");
    let _held = kept_versions::lock_reading(
        &vault.root,
        Layout::Notes,
        "notes/host.md",
        &key,
    )
    .unwrap();
    let busy = print(&ReadingRequest {
        options: CLOSED,
        write: true,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&busy, "busy");
    assert!(busy.failed());
    assert_eq!(busy.error.unwrap().code, "reading-busy");
}

#[test]
fn the_newest_copy_of_the_target_decides_where_the_task_goes() {
    let vault = note_vault();
    vault.write("other.md", "---\ntype: \"[[area]]\"\n---\n# Other\n");
    let _env = hermetic(&vault, &[]);
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    vault.write(
        "ref/notes/host_261214.md",
        "---\ntype: [[ref]]\nref_type: notes\nsource_note: \"[[notes/host]]\"\nsource_markdown: .bob/ref-sources/notes/host_261214--0123abcd/source.md\nsource_pdf: lib/notes/host_261214.pdf\nparent: \"[[other]]\"\nstatus: read\ncreated: 2026-12-14T09:05:00+0000\n---\n# Host\n",
    );
    vault.write(
        ".bob/ref-sources/notes/host_261214--0123abcd/code.json",
        &serde_json::json!({
            "version": 1,
            "captured_at": "2026-12-14T09:05:00+0000",
            "source": {"source_note": "notes/host", "source_note_sha256": digest},
            "pdf": {"sha256": "0".repeat(64)},
        })
        .to_string(),
    );
    let history = vault.history("notes/host.md");
    assert_eq!(row(&history, &v1).readings.len(), 1, "{history:?}");
    let outcome = print(&ReadingRequest {
        options: CLOSED,
        ..request(&vault, &history, row(&history, &v1), "notes/host.md")
    });
    assert_state(&outcome, "would_file");
    assert_eq!(
        outcome.task,
        Some(serde_json::json!({"note": "other.md", "block_id": null})),
        "{outcome:?}"
    );
}

#[test]
fn hidden_notes_that_will_print_are_counted() {
    let vault = note_vault();
    vault.write(
        "notes/ship.md",
        "---\ntype: [[project]]\nstatus: wip\nparent: \"[[Area]]\"\n---\n# Ship\n\n- first idea #hide\n- second idea #hide\n- [ ] Open task\n",
    );
    let _env = hermetic(&vault, &[]);
    let (note, _) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let (project, _) = vault.keep(
        "notes/ship.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let history = vault.history("notes/host.md");
    let outcome = print(&request(
        &vault,
        &history,
        row(&history, &note),
        "notes/host.md",
    ));
    assert!(
        outcome.warnings.iter().any(|warning| warning
            == "1 #hide note will print: Bob doesn't hide notes on note prints yet"),
        "{outcome:?}"
    );
    let shown = print(&ReadingRequest {
        options: NotePrintOptions {
            closed: false,
            show_hidden: true,
        },
        ..request(&vault, &history, row(&history, &note), "notes/host.md")
    });
    assert!(
        !shown
            .warnings
            .iter()
            .any(|warning| warning.contains("#hide")),
        "{shown:?}"
    );
    let history = vault.history("notes/ship.md");
    let outcome = print(&request(
        &vault,
        &history,
        row(&history, &project),
        "notes/ship.md",
    ));
    assert!(
        outcome.warnings.iter().any(|warning| warning
            == "2 #hide notes will print: Bob doesn't hide notes on project prints yet"),
        "{outcome:?}"
    );
}

#[test]
fn a_damaged_version_is_never_printed() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (v1, _) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    let history = vault.history("notes/host.md");
    let mut damaged = row(&history, &v1).clone();
    damaged.text = kept_versions::TextState::Damaged;
    let outcome = print(&request(&vault, &history, &damaged, "notes/host.md"));
    assert_state(&outcome, "failed");
    assert_eq!(outcome.error.unwrap().code, "not-kept");
}

/// Fake renderers that need no environment: pandoc copies the projected
/// Markdown to `capture` and writes a tiny LaTeX file, and xelatex copies a
/// one-page PDF into place.
pub(in crate::native::snapshots) fn renderers(
    directory: &Path,
    capture: &Path,
) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(directory).unwrap();
    let pdf = directory.join("fake.pdf");
    bare_pdf(&pdf);
    let pandoc = directory.join("fake-pandoc.sh");
    fs::write(
        &pandoc,
        format!(
            "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\ncp projected.md \"{}\"\nprintf '\\\\documentclass{{article}}\\\\begin{{document}}Hi\\\\end{{document}}\\n' > \"$out\"\n",
            capture.display()
        ),
    )
    .unwrap();
    let xelatex = directory.join("fake-xelatex.sh");
    fs::write(
        &xelatex,
        format!(
            "#!/bin/sh\ncp \"{}\" note.pdf\nprintf 'fake log\\n' > note.log\n",
            pdf.display()
        ),
    )
    .unwrap();
    for script in [&pandoc, &xelatex] {
        fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    (pandoc, xelatex)
}

fn bare_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Object, Stream};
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
    doc.save(path).unwrap();
}

/// The PDFs waiting in the vault's intake queue, vault-relative.
pub(in crate::native::snapshots) fn queued_pdfs(vault: &Vault) -> Vec<String> {
    let mut found = fs::read_dir(vault.root.join("xlib/notes"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| {
            format!("xlib/notes/{}", entry.file_name().to_string_lossy())
        })
        .filter(|path| path.ends_with(".pdf"))
        .collect::<Vec<_>>();
    found.sort();
    found
}

/// Every source catalog under the vault's reference source store.
pub(in crate::native::snapshots) fn catalogs(
    vault: &Vault,
) -> Vec<serde_json::Value> {
    let mut found = Vec::new();
    let mut stack = vec![vault.root.join(".bob/ref-sources")];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name() == Some(OsStr::new("code.json")) {
                found.push(
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap(),
                );
            }
        }
    }
    found
}

#[test]
fn a_reading_copy_prints_the_kept_text_and_records_its_options() {
    let vault = note_vault();
    let tools = vault.root.join(".tools");
    let capture = tools.join("projected.md");
    let (pandoc, xelatex) = renderers(&tools, &capture);
    let _env = hermetic(
        &vault,
        &[
            ("BOB_PANDOC_COMMAND", pandoc.as_os_str()),
            ("BOB_XELATEX_COMMAND", xelatex.as_os_str()),
        ],
    );
    let (v1, digest) = vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00+0000",
        SnapshotMode::MarkdownOnly,
    );
    // The live embed changes after the keep; the print must not see it.
    vault.write("notes/part.md", "# Part\n\nEdited embed text.\n");
    let history = vault.history("notes/host.md");
    let version = row(&history, &v1);

    let printed = print(&ReadingRequest {
        options: CLOSED,
        write: true,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&printed, "queued");
    assert_eq!(printed.error, None);
    let queued = queued_pdfs(&vault);
    assert_eq!(queued.len(), 1, "{queued:?}");
    let queued = queued[0].clone();
    let projected = fs::read_to_string(&capture).unwrap();
    assert!(projected.contains("Original embed text"), "{projected}");
    assert!(!projected.contains("Edited embed text"), "{projected}");

    let recorded = catalogs(&vault);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["source"]["source_note"], "notes/host");
    assert_eq!(recorded[0]["source"]["source_note_sha256"], digest);
    assert_eq!(
        recorded[0]["source"]["source_note_options"],
        serde_json::json!(["closed"])
    );

    // The same request finds the queued copy and renders nothing: the
    // renderers are gone.
    let _missing = TestEnvGuard::set(&[(
        "BOB_PANDOC_COMMAND",
        Some(OsStr::new("/missing/bob-test-pandoc")),
    )]);
    let repeat = print(&ReadingRequest {
        options: CLOSED,
        write: true,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&repeat, "queued");
    assert_eq!(repeat.reference.as_deref(), Some(queued.as_str()));
    drop(_missing);

    // The default options are another copy of the same version, read again
    // under the next free name; its catalog records no options.
    let default = print(&ReadingRequest {
        write: true,
        ..request(&vault, &history, version, "notes/host.md")
    });
    assert_state(&default, "queued");
    assert_eq!(queued_pdfs(&vault).len(), 2);
    let recorded = catalogs(&vault);
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    assert!(recorded.iter().any(|catalog| {
        catalog["source"].get("source_note_options").is_none()
            && catalog["source"]["source_note_sha256"] == digest
    }));
}
