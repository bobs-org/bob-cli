//! `bob snapshots keep` over scratch vaults: the freeze, the unchanged
//! rule, archive-first printing, retries from kept text, and every refusal
//! writing nothing. The print runs through fake renderers.

use std::{
    cell::Cell,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::{keep, keep_with, Report, Request, FIRST_KEEP};
use crate::native::{
    env::TestEnvGuard,
    highlights_ref::{
        create::NotePrintOptions,
        note_snapshot::{
            album_projection::tests::record,
            source_set::capture_source_set_with, SourceLoader,
        },
    },
    kept_versions::Layout,
    prose::SyncState,
    snapshots::{
        reading_copy::tests::{hermetic, queued_pdfs, renderers},
        tests::{Vault, INNER},
    },
};

const HOST: &str = "---\nparent: \"[[Area]]\"\ncreated: 2026-12-01T09:00\n---\n# Host\n\nIntro line.\n\n![[part]]\n\n- [ ] Open task\n";
const PART: &str = "# Part\n\nOriginal embed text.\n";
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n# Area\n";
const PROSE: &str =
    "---\ntype: \"[[prose]]\"\nparent: \"[[Area]]\"\n---\n\n# Draft\n\n## 1. First\n\nOpening words.\n";

fn note_vault() -> Vault {
    let vault = Vault::new();
    vault.write("Area.md", AREA);
    vault.write("notes/host.md", HOST);
    vault.write("notes/part.md", PART);
    vault
}

fn request<'a>(vault: &'a Vault, note: &'a str) -> Request<'a> {
    Request {
        bob_dir: &vault.root,
        note,
        label: None,
        markdown_only: false,
        again: false,
        options: NotePrintOptions::default(),
        parent: None,
        snapshot: None,
        expect: None,
        write: true,
        json: false,
    }
}

/// The version folders a subject's notes store holds, by name.
fn versions(vault: &Vault, layout: Layout, subject: &str) -> Vec<String> {
    let store = layout.subject_store(&vault.root, subject).unwrap();
    let mut found = fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn error_code(report: &Report) -> &str {
    report
        .error
        .as_ref()
        .map(|error| error.code.as_str())
        .unwrap_or_default()
}

fn reading_state(report: &Report) -> &str {
    report.reading.as_ref().map(|r| r.state).unwrap_or_default()
}

/// A one-page PDF with a named destination for each album record, as the
/// album coverage check reads them.
fn album_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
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
    let mut dests = lopdf::Dictionary::new();
    for index in 1..=9 {
        dests.set(
            format!("rec-r{index}"),
            vec![Object::Reference(page_id), Object::Name(b"Fit".to_vec())],
        );
    }
    let dests_id = doc.add_object(dests);
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "Dests" => dests_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

/// Renderers for one test: the projected Markdown lands in `capture`, and
/// `xelatex` fails when `fail` is set. The PDF names every album record.
fn print_env(vault: &Vault, fail: bool) -> (TestEnvGuard, PathBuf) {
    let tools = vault.root.join(".tools");
    let capture = tools.join("projected.md");
    let (pandoc, mut xelatex) = renderers(&tools, &capture);
    album_pdf(&tools.join("fake.pdf"));
    if fail {
        use std::os::unix::fs::PermissionsExt;
        xelatex = tools.join("failing-xelatex.sh");
        fs::write(&xelatex, "#!/bin/sh\necho 'forced failure' >&2\nexit 1\n")
            .unwrap();
        fs::set_permissions(&xelatex, fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    let env = hermetic(
        vault,
        &[
            ("BOB_PANDOC_COMMAND", pandoc.as_os_str()),
            ("BOB_XELATEX_COMMAND", xelatex.as_os_str()),
        ],
    );
    (env, capture)
}

#[test]
fn a_preview_writes_nothing_and_discloses_the_first_keep() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (report, code) = keep(&Request {
        write: false,
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0, "{report:?}");
    assert!(!report.written);
    let version = report.version.as_ref().unwrap();
    assert_eq!((version.id.as_deref(), version.ordinal), (None, 1));
    assert_eq!(reading_state(&report), "would_file");
    assert_eq!(report.disclosure, Some(FIRST_KEEP));
    assert_eq!(report.subject.as_deref(), Some("notes/host.md"));
    assert_eq!(report.target.as_deref(), Some("notes/host"));
    assert!(versions(&vault, Layout::Notes, "notes/host.md").is_empty());
    assert!(!vault.root.join(".bob/snapshots").exists());
}

#[test]
fn unchanged_text_keeps_nothing_and_names_the_version() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (first, code) = keep(&Request {
        markdown_only: true,
        label: Some("first cut"),
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0, "{first:?}");
    assert!(first.written);
    let kept = first.version.as_ref().unwrap();
    assert!(kept.created && !kept.unchanged);
    assert_eq!(kept.label.as_deref(), Some("first cut"));
    assert_eq!(reading_state(&first), "skipped");
    assert_ne!(first.sync, SyncState::Committed);
    let id = kept.id.clone().unwrap();
    assert_eq!(
        versions(&vault, Layout::Notes, "notes/host.md"),
        [id.as_str()]
    );

    // A second request, like a double Enter, keeps nothing new and says
    // why a label can't apply.
    let (again, code) = keep(&Request {
        markdown_only: true,
        label: Some("second"),
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0);
    assert!(!again.written);
    let named = again.version.as_ref().unwrap();
    assert!(named.unchanged && !named.created);
    assert_eq!(named.id.as_deref(), Some(id.as_str()));
    assert_eq!(again.disclosure, None);
    assert!(
        again
            .warnings
            .iter()
            .any(|w| w.starts_with("label not applied")),
        "{again:?}"
    );
    assert_eq!(versions(&vault, Layout::Notes, "notes/host.md"), [id]);
}

#[test]
fn an_embed_edit_is_a_new_version_even_in_the_same_minute() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let (first, _) = keep(&Request {
        markdown_only: true,
        ..request(&vault, "notes/host")
    });
    vault.write("notes/part.md", "# Part\n\nEdited embed text.\n");
    let (second, code) = keep(&Request {
        markdown_only: true,
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0, "{second:?}");
    let (first, second) =
        (first.version.unwrap(), second.version.as_ref().unwrap());
    assert!(second.created && !second.unchanged);
    // The note's own bytes, and so the digest, did not change.
    assert_eq!(first.sha256, second.sha256);
    assert_ne!(first.id, second.id);
    assert_eq!(second.ordinal, 2);
    assert_eq!(
        second.previous.as_ref().map(|previous| previous.ordinal),
        Some(1)
    );
    assert_eq!(versions(&vault, Layout::Notes, "notes/host.md").len(), 2);
}

#[test]
fn keep_prints_the_reading_copy_from_the_kept_text_once() {
    let vault = note_vault();
    let (_env, capture) = print_env(&vault, false);
    let (report, code) = keep(&request(&vault, "notes/host"));
    assert_eq!(code, 0, "{report:?}");
    assert_eq!(reading_state(&report), "queued", "{report:?}");
    assert_eq!(queued_pdfs(&vault).len(), 1);
    let projected = fs::read_to_string(&capture).unwrap();
    assert!(projected.contains("Original embed text"), "{projected}");

    // The same request again: one version, at most one reading copy.
    let (again, code) = keep(&request(&vault, "notes/host"));
    assert_eq!(code, 0, "{again:?}");
    assert!(again.version.as_ref().unwrap().unchanged);
    assert_eq!(reading_state(&again), "queued");
    assert_eq!(queued_pdfs(&vault).len(), 1);
    assert_eq!(versions(&vault, Layout::Notes, "notes/host.md").len(), 1);

    // -a prints another copy of the same version.
    let (another, code) = keep(&Request {
        again: true,
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0, "{another:?}");
    assert_eq!(queued_pdfs(&vault).len(), 2);
}

fn record_with(body: &str) -> String {
    record("What Row", "what", Some("draft"), "", body)
}

/// Release gate: a print that fails is retried from the text kept with
/// it, never from a record edited since.
#[test]
fn a_failed_album_print_retries_from_the_kept_record() {
    let vault = Vault::album();
    vault.write("eat/r2.md", &record_with("Original record marker.\n"));
    let (failing, capture) = print_env(&vault, true);
    let (report, code) = keep(&request(&vault, "eat"));
    assert_eq!(code, 1, "{report:?}");
    assert!(report.written);
    let kept = report.version.as_ref().unwrap();
    assert_eq!(kept.ordinal, 1);
    assert_eq!(reading_state(&report), "failed", "{report:?}");
    assert!(queued_pdfs(&vault).is_empty());
    drop(failing);

    vault.write("eat/r2.md", &record_with("Edited record marker.\n"));
    let (_env, capture_again) = print_env(&vault, false);
    assert_eq!(capture, capture_again);
    let (retry, code) = keep(&Request {
        snapshot: Some("v1"),
        ..request(&vault, "eat")
    });
    assert_eq!(code, 0, "{retry:?}");
    assert!(!retry.written);
    assert_eq!(retry.version.as_ref().unwrap().id, kept.id);
    assert_eq!(reading_state(&retry), "queued", "{retry:?}");
    let projected = fs::read_to_string(&capture).unwrap();
    assert!(projected.contains("Original record marker"), "{projected}");
    assert!(!projected.contains("Edited record marker"), "{projected}");
    assert_eq!(versions(&vault, Layout::Notes, "eat.md").len(), 1);
}

#[test]
fn an_unrelated_record_edit_keeps_a_version_but_reprints_nothing() {
    let vault = Vault::album();
    let (_env, _capture) = print_env(&vault, false);
    let inner = format!("{INNER}.md");
    let (first, code) = keep(&request(&vault, &inner));
    assert_eq!(code, 0, "{first:?}");
    assert_eq!(first.subject.as_deref(), Some("eat.md"));
    assert_eq!(first.target.as_deref(), Some(INNER));
    assert_eq!(reading_state(&first), "queued", "{first:?}");
    assert_eq!(queued_pdfs(&vault).len(), 1);

    // r5 is outside the inner track's scope.
    vault.write(
        "eat/r5.md",
        &record("Box Card", "extra_child", Some("seed"), "", "New text.\n"),
    );
    let (second, code) = keep(&request(&vault, &inner));
    assert_eq!(code, 0, "{second:?}");
    let version = second.version.as_ref().unwrap();
    assert!(version.created, "{second:?}");
    assert_eq!(version.ordinal, 2);
    let members = version.members.unwrap();
    assert_eq!((members.edited, members.added), (1, 0));
    let reading = second.reading.as_ref().unwrap();
    assert_eq!(reading.state, "queued", "{second:?}");
    assert_eq!(reading.printed_from, first.version.unwrap().id);
    assert_eq!(queued_pdfs(&vault).len(), 1);
}

/// Serves `moving` with new bytes on every read.
struct MovingLoader {
    moving: PathBuf,
    reads: Rc<Cell<usize>>,
}

impl SourceLoader for MovingLoader {
    fn load(&self, path: &Path) -> io::Result<Vec<u8>> {
        if path != self.moving {
            return fs::read(path);
        }
        self.reads.set(self.reads.get() + 1);
        Ok(format!("# Part\n\nVersion {}.\n", self.reads.get()).into_bytes())
    }
}

#[test]
fn text_that_keeps_moving_is_never_kept() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let reads = Rc::new(Cell::new(0));
    let moving = vault.root.join("notes/part.md");
    let mut capture = |bob_dir: &Path, note: &Path| {
        capture_source_set_with(bob_dir, note, || MovingLoader {
            moving: moving.clone(),
            reads: reads.clone(),
        })
    };
    let (report, code) =
        keep_with(&request(&vault, "notes/host"), &mut capture);
    assert_eq!(code, 2, "{report:?}");
    assert_eq!(error_code(&report), "text-moving");
    assert!(reads.get() > 2);
    assert!(report.version.is_none() && report.reading.is_none());
    assert!(!vault.root.join(".bob/snapshots").exists());
}

#[test]
fn an_archive_that_cannot_be_written_fails_closed() {
    let vault = note_vault();
    let (_env, _capture) = print_env(&vault, false);
    vault.write(".bob/snapshots", "not a folder\n");
    let (report, code) = keep(&request(&vault, "notes/host"));
    assert_eq!(code, 2, "{report:?}");
    assert_eq!(error_code(&report), "not-kept");
    assert!(!report.written);
    assert!(report.reading.is_none());
    assert!(queued_pdfs(&vault).is_empty());
}

#[test]
fn refusals_write_nothing() {
    let vault = note_vault();
    vault.write("ref/notes/printed.md", "---\ntype: [[ref]]\n---\n# Ref\n");
    let _env = hermetic(&vault, &[]);
    let cases: [(Request<'_>, &str); 6] = [
        (request(&vault, "ref/notes/printed"), "not-eligible"),
        (request(&vault, "notes/missing"), "note-not-found"),
        (request(&vault, "_conflicts/notes/host"), "conflict-copy"),
        (
            Request {
                label: Some("two\nlines"),
                ..request(&vault, "notes/host")
            },
            "label-multiline",
        ),
        (
            Request {
                expect: Some(&"0".repeat(64)),
                ..request(&vault, "notes/host")
            },
            "stale-text",
        ),
        (
            Request {
                snapshot: Some("v9"),
                ..request(&vault, "notes/host")
            },
            "snapshot-not-found",
        ),
    ];
    for (request, wanted) in cases {
        let (report, code) = keep(&request);
        assert_eq!((code, error_code(&report)), (2, wanted), "{report:?}");
        assert!(!report.written);
    }
    let (refused, _) = keep(&request(&vault, "ref/notes/printed"));
    assert_eq!(
        refused.error.as_ref().and_then(|error| error.kind),
        Some("reference")
    );
    assert!(!vault.root.join(".bob").exists());
}

#[test]
fn the_expected_digest_guards_the_kept_bytes() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    let digest = crate::native::kept_versions::sha256_hex(HOST.as_bytes());
    let (report, code) = keep(&Request {
        expect: Some(&digest),
        markdown_only: true,
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 0, "{report:?}");
    assert_eq!(report.version.unwrap().sha256, digest);
}

#[test]
fn a_reading_copy_whose_text_was_never_kept_cannot_be_retried() {
    let vault = note_vault();
    let _env = hermetic(&vault, &[]);
    vault.reading(
        "host_261201",
        "notes/host",
        Some(&"a".repeat(64)),
        "2026-12-01T10:00:00+0000",
        &[],
    );
    let (report, code) = keep(&Request {
        snapshot: Some("v1"),
        ..request(&vault, "notes/host")
    });
    assert_eq!(code, 2, "{report:?}");
    assert_eq!(error_code(&report), "not-kept");
    assert!(report
        .error
        .unwrap()
        .message
        .contains("bob snapshots recover"));
}

#[test]
fn a_prose_note_keeps_into_the_prose_store() {
    let vault = Vault::new();
    vault.write("Area.md", AREA);
    vault.write("posts/draft.md", PROSE);
    let _env = hermetic(&vault, &[]);
    let (report, code) = keep(&Request {
        markdown_only: true,
        ..request(&vault, "posts/draft")
    });
    assert_eq!(code, 0, "{report:?}");
    let version = report.version.as_ref().unwrap();
    assert_eq!(version.store, Layout::Prose);
    assert!(version.created);
    let id = version.id.clone().unwrap();
    assert_eq!(
        versions(&vault, Layout::Prose, "posts/draft.md"),
        [id.as_str()]
    );
    assert!(!vault.root.join(".bob/snapshots").exists());
    let kept = vault
        .root
        .join(".bob/prose-snapshots/draft")
        .join(&id)
        .join("original.md");
    assert_eq!(fs::read_to_string(kept).unwrap(), PROSE);

    // `bob prose snapshot`'s own history sees the same version.
    let prose = crate::native::prose::snapshots::scan_note(
        &vault.root,
        Path::new("posts/draft.md"),
        PROSE,
    )
    .unwrap();
    assert!(prose.rows().iter().any(|row| row.id == id));

    let (again, _) = keep(&Request {
        markdown_only: true,
        ..request(&vault, "posts/draft")
    });
    assert!(again.version.unwrap().unchanged);
}
