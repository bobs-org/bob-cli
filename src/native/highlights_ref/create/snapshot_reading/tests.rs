//! The post-render check of a reading copy printed from kept files: a print
//! that reads anything the version never kept, or a version whose digest
//! is not its subject's, files nothing.

use std::{ffi::OsStr, fs, path::Path};

use super::{create_snapshot_reading_copy, KeptPrint, KeptText};
use crate::native::{
    env::TestEnvGuard,
    highlights_ref::{
        create::NotePrintOptions,
        note_snapshot::{sha256_hex, ContentRole, SourceFile},
    },
};

const HOST: &str = "---\nparent: \"[[Area]]\"\n---\n# Host\n\n![[part]]\n";
const PART: &str = "# Part\n\nEmbedded text.\n";

fn vault() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("Area.md", "---\ntype: \"[[area]]\"\n---\n# Area\n"),
        ("host.md", HOST),
        ("part.md", PART),
    ] {
        fs::write(temp.path().join(path), text).unwrap();
    }
    temp
}

fn preview(
    root: &Path,
    files: &[SourceFile],
    digest: &str,
) -> super::SnapshotReadingResult {
    let home = root.join(".home");
    fs::create_dir_all(&home).unwrap();
    let _env = TestEnvGuard::set(&[
        ("HOME", Some(home.as_os_str())),
        ("XDG_CONFIG_HOME", Some(home.as_os_str())),
        ("XDG_STATE_HOME", Some(home.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-12-15 10:00:00"))),
        ("BOB_HIGHLIGHTS_INGEST_ON_CREATE", Some(OsStr::new("0"))),
    ]);
    create_snapshot_reading_copy(
        root,
        &KeptPrint {
            text: KeptText::Files {
                files,
                album: false,
                digest,
            },
            target: Path::new("host.md"),
            options: NotePrintOptions::default(),
        },
        None,
        &[],
        true,
    )
}

#[test]
fn the_kept_text_prints_when_the_print_read_exactly_it() {
    let temp = vault();
    let files = [
        SourceFile::new("host.md", ContentRole::Subject, HOST.as_bytes()),
        SourceFile::new("part.md", ContentRole::Embed, PART.as_bytes()),
    ];
    let result = preview(temp.path(), &files, &sha256_hex(HOST.as_bytes()));
    assert_eq!(result.state, "would_file", "{result:?}");
    assert_eq!(result.error, None);
}

#[test]
fn a_print_that_reads_text_the_version_never_kept_files_nothing() {
    let temp = vault();
    let files = [SourceFile::new(
        "host.md",
        ContentRole::Subject,
        HOST.as_bytes(),
    )];
    let result = preview(temp.path(), &files, &sha256_hex(HOST.as_bytes()));
    assert_eq!(result.state, "failed", "{result:?}");
    let error = result.error.unwrap();
    assert_eq!(error.code, "outside-kept-set");
    assert!(error.message.contains("part.md"), "{}", error.message);
}

#[test]
fn a_version_digest_that_is_not_the_printed_text_files_nothing() {
    let temp = vault();
    let files = [
        SourceFile::new("host.md", ContentRole::Subject, HOST.as_bytes()),
        SourceFile::new("part.md", ContentRole::Embed, PART.as_bytes()),
    ];
    let result = preview(temp.path(), &files, &"0".repeat(64));
    assert_eq!(result.state, "failed", "{result:?}");
    assert_eq!(result.error.unwrap().code, "source-mismatch");
}

#[test]
fn a_target_neither_kept_nor_in_the_vault_is_refused() {
    let temp = vault();
    let files = [SourceFile::new(
        "host.md",
        ContentRole::Subject,
        HOST.as_bytes(),
    )];
    let result = create_snapshot_reading_copy(
        temp.path(),
        &KeptPrint {
            text: KeptText::Files {
                files: &files,
                album: false,
                digest: &sha256_hex(HOST.as_bytes()),
            },
            target: Path::new("gone.md"),
            options: NotePrintOptions::default(),
        },
        None,
        &[],
        true,
    );
    assert_eq!(result.state, "failed");
    assert_eq!(result.error.unwrap().code, "note_unavailable");
    let outside = create_snapshot_reading_copy(
        temp.path(),
        &KeptPrint {
            text: KeptText::Files {
                files: &files,
                album: false,
                digest: &sha256_hex(HOST.as_bytes()),
            },
            target: Path::new("../host.md"),
            options: NotePrintOptions::default(),
        },
        None,
        &[],
        true,
    );
    assert_eq!(outside.error.unwrap().code, "invalid_note_path");
}
