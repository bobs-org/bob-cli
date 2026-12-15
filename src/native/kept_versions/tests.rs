use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use sha2::{Digest, Sha256};

use super::{
    health::inspect,
    layout::Layout,
    lock::lock_subject_waiting,
    manifest::{ManifestAttachment, NoteManifest},
    publish::{publish_notes_with, publish_prose_with, PublishStep},
    *,
};

const CAPTURED: &str = "2026-12-13T20:12:00-0500";

fn prose_manifest(note: &str, text: &[u8]) -> ProseManifest {
    ProseManifest::new(
        Path::new(note),
        None,
        CAPTURED.to_string(),
        None,
        2,
        "test".to_string(),
        SnapshotMode::MarkdownOnly,
        text,
    )
}

fn spec(
    subject: &str,
    kind: SubjectKind,
    scheme: DigestScheme,
) -> NoteVersionSpec {
    NoteVersionSpec {
        subject: subject.to_string(),
        subject_kind: kind,
        subject_created: Some("2026-10-01T09:00-0400".to_string()),
        captured: CAPTURED.to_string(),
        label: Some("before the cut".to_string()),
        mode: SnapshotMode::Reading,
        host: "athena".to_string(),
        digest_scheme: scheme,
        measure: Measure {
            unit: MeasureUnit::OpenTasks,
            value: 12,
        },
        attachments: vec![ManifestAttachment {
            path: "attachments/map.png".to_string(),
            sha256: sha256_hex(b"png"),
        }],
        recovered: None,
    }
}

fn file(path: &str, role: FileRole, bytes: &[u8]) -> SourceFile {
    SourceFile {
        path: path.to_string(),
        role,
        bytes: bytes.to_vec(),
    }
}

/// A project that embeds one note: two files under the plain digest.
fn project_version() -> NoteVersion {
    NoteVersion::new(
        spec(
            "projects/sase_blog.md",
            SubjectKind::Project,
            DigestScheme::Sha256,
        ),
        vec![
            file("notes/embedded.md", FileRole::Embed, b"embedded\r\n"),
            file("projects/sase_blog.md", FileRole::Subject, b"# Blog\n"),
        ],
    )
    .unwrap()
}

/// An album with two members and its bound story note.
fn album_version(close: &[u8]) -> NoteVersion {
    let mut spec = spec(
        "zettel.md",
        SubjectKind::Album,
        DigestScheme::AlbumEditionV1,
    );
    spec.measure = Measure {
        unit: MeasureUnit::Records,
        value: 2,
    };
    NoteVersion::new(
        spec,
        vec![
            file("zettel.md", FileRole::Subject, b"album"),
            file("zettel/close.md", FileRole::Member, close),
            file("zettel.b/open.md", FileRole::Member, b"open"),
            file("blog.md", FileRole::Story, b"story"),
        ],
    )
    .unwrap()
}

fn kept(bob_dir: &Path, layout: Layout) -> Vec<KeptVersion> {
    read_store(bob_dir, layout).unwrap()
}

fn doctor(bob_dir: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    append_doctor_rows(bob_dir, &mut warnings);
    warnings
}

#[test]
fn prose_publishes_verifies_reads_and_never_replaces_a_version() {
    let temp = tempfile::tempdir().unwrap();
    let text = b"# One\r\nExact bytes\r\n";
    let manifest = prose_manifest("post.md", text);
    let first = publish_prose(temp.path(), &manifest, text).unwrap();
    assert!(first.created);
    assert_eq!(
        first.directory,
        temp.path()
            .join(".bob/prose-snapshots/post")
            .join(&manifest.id)
    );
    assert_eq!(fs::read(first.directory.join("original.md")).unwrap(), text);
    let again = publish_prose(temp.path(), &manifest, text).unwrap();
    assert!(!again.created);
    assert_eq!(again.directory, first.directory);
    assert!(publish_prose(temp.path(), &manifest, b"changed").is_err());
}

#[test]
fn capture_timestamp_honors_bob_now() {
    let _guard = crate::native::env::TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(OsStr::new("2026-12-13 20:12:00")),
    )]);
    assert!(captured_now().starts_with("2026-12-13T20:12"));
}

#[test]
fn every_interrupted_publish_step_leaves_no_visible_version() {
    for stop_after in 0..5 {
        let stop = |calls: &AtomicUsize| {
            let index = calls.fetch_add(1, Ordering::SeqCst);
            if index == stop_after {
                Err("simulated process stop".to_string())
            } else {
                Ok(())
            }
        };

        let temp = tempfile::tempdir().unwrap();
        let text = b"# saved";
        let manifest = prose_manifest("post.md", text);
        let calls = AtomicUsize::new(0);
        let result =
            publish_prose_with(temp.path(), &manifest, text, |_| stop(&calls));
        assert!(result.is_err());
        let store = temp.path().join(".bob/prose-snapshots/post");
        assert!(!store.join(&manifest.id).exists());
        assert!(kept(temp.path(), Layout::Prose).is_empty());
        assert_eq!(inspect(temp.path(), Layout::Prose).staging.len(), 1);

        let version = album_version(b"close");
        let calls = AtomicUsize::new(0);
        let result =
            publish_notes_with(temp.path(), &version, |_| stop(&calls));
        assert!(result.is_err());
        assert!(kept(temp.path(), Layout::Notes).is_empty());
        let staging = inspect(temp.path(), Layout::Notes).staging;
        assert_eq!(staging.len(), 1, "{staging:?}");
        assert!(staging[0].starts_with(".bob/snapshots/zettel.snap/"));
        assert!(doctor(temp.path()).iter().any(|row| {
            row.starts_with("snapshots: 1 leftover staging folder(s): ")
        }));
    }
}

#[test]
fn text_that_reads_back_differently_is_never_published() {
    let temp = tempfile::tempdir().unwrap();
    let text = b"# saved";
    let manifest = prose_manifest("post.md", text);
    let store = temp.path().join(".bob/prose-snapshots/post");
    let staged =
        store.join(format!("{}.{}.tmp", manifest.id, std::process::id()));
    let mut verified = false;
    let error = publish_prose_with(temp.path(), &manifest, text, |step| {
        // The last step before the read-back.
        if step == PublishStep::Synced {
            fs::write(staged.join("original.md"), b"# saveD").unwrap();
        }
        verified |= step == PublishStep::Verified;
        Ok(())
    })
    .unwrap_err();
    assert!(error.contains("read-back did not match"), "{error}");
    assert!(!verified);
    assert!(!store.join(&manifest.id).exists());
    assert!(kept(temp.path(), Layout::Prose).is_empty());

    // One changed member of a source set is caught the same way.
    let version = album_version(b"close");
    let id = &version.manifest().id;
    let staged = temp
        .path()
        .join(".bob/snapshots/zettel.snap")
        .join(format!("{id}.{}.tmp", std::process::id()));
    let error = publish_notes_with(temp.path(), &version, |step| {
        if step == PublishStep::Synced {
            fs::write(staged.join("files/zettel/close.md"), b"closE").unwrap();
        }
        Ok(())
    })
    .unwrap_err();
    assert!(error.contains("read-back did not match"), "{error}");
    assert!(kept(temp.path(), Layout::Notes).is_empty());
}

#[test]
fn a_held_store_lock_reports_busy_and_a_leftover_file_does_not() {
    let temp = tempfile::tempdir().unwrap();
    for (layout, subject, lock_file) in [
        (
            Layout::Prose,
            "post.md",
            ".bob/prose-snapshots/post/.write.lock",
        ),
        (
            Layout::Notes,
            "projects/post.md",
            ".bob/snapshots/projects/post.snap/.write.lock",
        ),
    ] {
        let held = lock_subject(temp.path(), layout, subject).unwrap();
        let busy = lock_subject_waiting(
            temp.path(),
            layout,
            subject,
            Duration::from_millis(20),
        );
        assert!(matches!(busy, Err(LockError::Busy(_))));
        drop(held);
        // The lock file stays behind, as it would after a kill.
        assert!(temp.path().join(lock_file).exists());
        lock_subject(temp.path(), layout, subject).unwrap();
    }
    // A lock file is not a version.
    assert!(read_all(temp.path()).unwrap().is_empty());
}

#[test]
fn reading_locks_are_per_layout_and_machine_local() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state");
    let _guard = crate::native::env::TestEnvGuard::set(&[(
        "XDG_STATE_HOME",
        Some(state.as_os_str()),
    )]);
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    let prose = lock_reading(&vault, Layout::Prose, "post.md", "v").unwrap();
    let notes = lock_reading(&vault, Layout::Notes, "post.md", "v").unwrap();
    assert!(matches!(
        lock_reading(&vault, Layout::Notes, "post.md", "v"),
        Err(LockError::Busy(_))
    ));
    drop((prose, notes));
    assert!(state.join("bob-cli/prose-snapshot-readings").is_dir());
    assert!(state.join("bob-cli/snapshot-readings").is_dir());
    assert!(!vault.join(".bob").exists());
}

#[test]
fn a_notes_version_keeps_every_file_and_a_manifest_v2() {
    let temp = tempfile::tempdir().unwrap();
    let version = project_version();
    let manifest = version.manifest();
    assert_eq!(manifest.digest, sha256_hex(b"# Blog\n"));
    assert_eq!(
        manifest.id,
        format!("2026-12-13_2012--{}", &manifest.digest[..12])
    );
    // The subject comes first, then the rest by path.
    assert_eq!(
        manifest
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.role, file.bytes))
            .collect::<Vec<_>>(),
        [
            ("projects/sase_blog.md", FileRole::Subject, 7),
            ("notes/embedded.md", FileRole::Embed, 10),
        ]
    );

    let published = publish_notes(temp.path(), &version).unwrap();
    assert!(published.created);
    let folder = temp
        .path()
        .join(".bob/snapshots/projects/sase_blog.snap")
        .join(&manifest.id);
    assert_eq!(published.directory, folder);
    assert_eq!(
        fs::read(folder.join("files/notes/embedded.md")).unwrap(),
        b"embedded\r\n"
    );
    let json: serde_json::Value = serde_json::from_slice(
        &fs::read(folder.join("snapshot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(json["schema_version"], 2);
    assert_eq!(json["subject"], "projects/sase_blog.md");
    assert_eq!(json["subject_kind"], "project");
    assert_eq!(json["subject_created"], "2026-10-01T09:00-0400");
    assert_eq!(json["mode"], "reading");
    assert_eq!(json["host"], "athena");
    assert_eq!(json["label"], "before the cut");
    assert_eq!(json["digest_scheme"], "sha256");
    assert_eq!(json["measure"]["unit"], "open_tasks");
    assert_eq!(json["measure"]["value"], 12);
    assert_eq!(json["files"][1]["role"], "embed");
    assert_eq!(json["attachments"][0]["path"], "attachments/map.png");
    assert!(json.get("recovered").is_none());
    // Attachments are recorded, never copied.
    assert!(!folder.join("files/attachments").exists());

    let versions = kept(temp.path(), Layout::Notes);
    assert_eq!(versions.len(), 1);
    let read = &versions[0];
    assert_eq!(read.text, TextState::Kept);
    assert_eq!(read.layout, Layout::Notes);
    assert_eq!(read.subject, "projects/sase_blog.md");
    assert_eq!(read.subject_kind, Some(SubjectKind::Project));
    assert_eq!(read.digest.as_deref(), Some(manifest.digest.as_str()));
    assert_eq!(read.subject_bytes(), Some(&b"# Blog\n"[..]));
    assert_eq!(
        read.file("notes/embedded.md").unwrap().bytes.as_deref(),
        Some(&b"embedded\r\n"[..])
    );

    // Identical content is success; nothing is written twice.
    let again = publish_notes(temp.path(), &version).unwrap();
    assert!(!again.created);
    // The same id with a different embed is refused, never replaced.
    let changed = NoteVersion::new(
        spec(
            "projects/sase_blog.md",
            SubjectKind::Project,
            DigestScheme::Sha256,
        ),
        vec![
            file("notes/embedded.md", FileRole::Embed, b"edited"),
            file("projects/sase_blog.md", FileRole::Subject, b"# Blog\n"),
        ],
    )
    .unwrap();
    assert_eq!(changed.manifest().id, manifest.id);
    let error = publish_notes(temp.path(), &changed).unwrap_err();
    assert!(error.contains("already exists with different"), "{error}");
    assert_eq!(
        fs::read(folder.join("files/notes/embedded.md")).unwrap(),
        b"embedded\r\n"
    );
}

#[test]
fn an_album_version_uses_the_album_edition_composite() {
    let version = album_version(b"close");
    let manifest = version.manifest();
    // The composite the album printer has always written: the album by its
    // stem, then members in path order (`zettel/` before `zettel.b/`),
    // and never the story note.
    let mut hasher = Sha256::new();
    hasher.update(b"bob-album-edition-v1\n");
    for (route, bytes) in [
        ("zettel", &b"album"[..]),
        ("zettel/close", &b"close"[..]),
        ("zettel.b/open", &b"open"[..]),
    ] {
        hasher.update(route.as_bytes());
        hasher.update(b"\t");
        hasher.update(sha256_hex(bytes).as_bytes());
        hasher.update(b"\n");
    }
    assert_eq!(manifest.digest, hex::encode(hasher.finalize()));
    assert!(manifest.id.ends_with(&manifest.digest[..12]));
    // Editing the story keeps the digest; editing a member does not.
    let edited = album_version(b"close, edited");
    assert_ne!(edited.manifest().digest, manifest.digest);

    let temp = tempfile::tempdir().unwrap();
    publish_notes(temp.path(), &version).unwrap();
    let read = &kept(temp.path(), Layout::Notes)[0];
    assert_eq!(read.text, TextState::Kept);
    assert_eq!(read.digest_scheme, Some(DigestScheme::AlbumEditionV1));
    assert_eq!(read.files.len(), 4);
    assert_eq!(read.file("blog.md").unwrap().role, FileRole::Story);
}

#[test]
fn a_kept_file_missing_or_changed_marks_the_whole_version_damaged() {
    let damage = |break_it: &dyn Fn(&Path)| {
        let temp = tempfile::tempdir().unwrap();
        let version = album_version(b"close");
        let folder = publish_notes(temp.path(), &version).unwrap().directory;
        // A live copy of the right bytes never repairs a kept file.
        fs::create_dir_all(temp.path().join("zettel")).unwrap();
        fs::write(temp.path().join("zettel/close.md"), b"close").unwrap();
        break_it(&folder);
        let versions = kept(temp.path(), Layout::Notes);
        assert_eq!(versions.len(), 1);
        let read = versions[0].clone();
        assert_eq!(read.text, TextState::Damaged);
        assert!(read.digest.is_none());
        assert!(read.files.iter().all(|file| file.bytes.is_none()));
        assert!(read.subject_bytes().is_none());
        let rows = doctor(temp.path());
        let row = rows
            .iter()
            .find(|row| row.starts_with("snapshots: 1 damaged version(s): "))
            .unwrap_or_else(|| panic!("{rows:?}"));
        assert!(row.contains(".bob/snapshots/zettel.snap/"), "{row}");
        read.damage.unwrap()
    };
    assert_eq!(
        damage(
            &|folder| fs::remove_file(folder.join("files/zettel/close.md"))
                .unwrap()
        ),
        "files/zettel/close.md is missing"
    );
    assert_eq!(
        damage(
            &|folder| fs::write(folder.join("files/zettel.md"), b"albuM")
                .unwrap()
        ),
        "files/zettel.md does not match its digest"
    );
    assert_eq!(
        damage(&|folder| fs::remove_file(folder.join("snapshot.json")).unwrap()),
        "snapshot.json is missing"
    );
    let edit_manifest = |folder: &Path, edit: &dyn Fn(&mut NoteManifest)| {
        let path = folder.join("snapshot.json");
        let mut manifest: NoteManifest =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        edit(&mut manifest);
        fs::write(&path, serde_json::to_vec_pretty(&manifest).unwrap())
            .unwrap();
    };
    assert_eq!(
        damage(&|folder| edit_manifest(folder, &|manifest| {
            // Consistent per-file digests, but not the version's own.
            let file = manifest
                .files
                .iter_mut()
                .find(|file| file.path == "zettel/close.md")
                .unwrap();
            file.sha256 = sha256_hex(b"other");
            file.bytes = 5;
            fs::write(folder.join("files").join(&file.path), b"other").unwrap();
        })),
        "the files do not give the recorded digest"
    );
    assert!(damage(&|folder| edit_manifest(folder, &|manifest| {
        manifest.subject = "elsewhere.md".to_string();
        manifest.files[0].path = "elsewhere.md".to_string();
    }))
    .contains("is not this folder's"));
    assert!(damage(
        &|folder| fs::write(folder.join("snapshot.json"), b"{").unwrap()
    )
    .starts_with("snapshot.json is unreadable"));
}

#[test]
fn a_renamed_version_folder_is_damaged() {
    let temp = tempfile::tempdir().unwrap();
    let folder = publish_notes(temp.path(), &project_version())
        .unwrap()
        .directory;
    let moved = folder.with_file_name("2026-12-14_0900--aaaaaaaaaaaa");
    fs::rename(&folder, &moved).unwrap();
    let read = &kept(temp.path(), Layout::Notes)[0];
    assert_eq!(read.text, TextState::Damaged);
    assert!(read
        .damage
        .as_deref()
        .unwrap()
        .contains("but its folder is"));
}

#[test]
fn nested_routes_and_snap_named_folders_read_back_to_their_subjects() {
    let temp = tempfile::tempdir().unwrap();
    let note = |subject: &str, bytes: &[u8]| {
        NoteVersion::new(
            spec(subject, SubjectKind::Note, DigestScheme::Sha256),
            vec![file(subject, FileRole::Subject, bytes)],
        )
        .unwrap()
    };
    // A note `foo.md`, a folder `foo.snap/` holding `bar.md`, and a deeper
    // note under that folder all keep separate histories.
    for (subject, bytes) in [
        ("foo.md", &b"foo"[..]),
        ("foo.snap/bar.md", b"bar"),
        ("foo.snap/deep/baz.md", b"baz"),
        ("foo/qux.md", b"qux"),
        ("drafts.tmp/note.md", b"note"),
    ] {
        publish_notes(temp.path(), &note(subject, bytes)).unwrap();
    }
    let mut subjects = kept(temp.path(), Layout::Notes)
        .into_iter()
        .map(|version| {
            assert_eq!(version.text, TextState::Kept, "{version:?}");
            version.subject
        })
        .collect::<Vec<_>>();
    subjects.sort();
    assert_eq!(
        subjects,
        [
            "drafts.tmp/note.md",
            "foo.md",
            "foo.snap/bar.md",
            "foo.snap/deep/baz.md",
            "foo/qux.md"
        ]
    );
    // A vault folder named like staging is still a route, not a leftover.
    assert!(inspect(temp.path(), Layout::Notes).staging.is_empty());
}

#[test]
fn the_union_reader_returns_both_layouts_as_one_type_in_capture_order() {
    let temp = tempfile::tempdir().unwrap();
    let text = b"---\ntype: \"[[prose]]\"\n---\n\nWords.\n";
    let mut prose = prose_manifest("drafts/post.md", text);
    prose.captured = "2026-12-14T08:00:00-0500".to_string();
    prose.id = version_id(&prose.captured, &sha256_hex(text));
    publish_prose(temp.path(), &prose, text).unwrap();
    publish_notes(temp.path(), &project_version()).unwrap();

    let versions = read_all(temp.path()).unwrap();
    assert_eq!(
        versions
            .iter()
            .map(|version| (version.layout, version.subject.as_str()))
            .collect::<Vec<_>>(),
        [
            (Layout::Notes, "projects/sase_blog.md"),
            (Layout::Prose, "drafts/post.md"),
        ]
    );
    let legacy = &versions[1];
    assert_eq!(legacy.text, TextState::Kept);
    assert_eq!(legacy.subject_kind, Some(SubjectKind::Prose));
    assert_eq!(legacy.digest_scheme, Some(DigestScheme::Sha256));
    assert_eq!(legacy.digest.as_deref(), Some(sha256_hex(text).as_str()));
    assert_eq!(
        legacy.measure,
        Some(Measure {
            unit: MeasureUnit::Words,
            value: 2
        })
    );
    // A legacy version is a single-file version whose subject file is
    // `original.md`.
    assert_eq!(legacy.files.len(), 1);
    assert_eq!(legacy.files[0].path, "drafts/post.md");
    assert_eq!(legacy.files[0].stored, PathBuf::from("original.md"));
    assert_eq!(legacy.files[0].role, FileRole::Subject);
    assert_eq!(legacy.subject_bytes(), Some(&text[..]));
}

#[test]
fn legacy_prose_damage_inference_is_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let text = b"# saved";
    let manifest = prose_manifest("post.md", text);
    let folder = publish_prose(temp.path(), &manifest, text)
        .unwrap()
        .directory;
    let store = folder.parent().unwrap().to_path_buf();
    // A manifest-less copy whose text still matches its name stays kept,
    // following the folder's stem.
    let bare =
        store.join(format!("2026-12-14_1000--{}", &manifest.sha256[..12]));
    fs::create_dir(&bare).unwrap();
    fs::write(bare.join("original.md"), text).unwrap();
    // A copy under a name its text doesn't match is damaged.
    let misnamed = store.join("2026-12-14_0900--deadbeef0000");
    fs::create_dir(&misnamed).unwrap();
    fs::copy(folder.join("original.md"), misnamed.join("original.md")).unwrap();
    fs::copy(folder.join("snapshot.json"), misnamed.join("snapshot.json"))
        .unwrap();
    // A folder with no text is damaged.
    fs::create_dir(store.join("2026-12-14_1100--111111111111")).unwrap();

    let versions = kept(temp.path(), Layout::Prose);
    let by_id = |id: &str| {
        versions
            .iter()
            .find(|version| version.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    let first = by_id(&manifest.id);
    assert_eq!(first.text, TextState::Kept);
    assert!(!first.folder_fallback);
    let bare = by_id(bare.file_name().unwrap().to_str().unwrap());
    assert_eq!(bare.text, TextState::Kept);
    assert!(bare.folder_fallback);
    assert_eq!(bare.subject, "post");
    assert_eq!(bare.captured, "2026-12-14T10:00");
    let misnamed = by_id("2026-12-14_0900--deadbeef0000");
    assert_eq!(misnamed.text, TextState::Damaged);
    assert_eq!(misnamed.subject, "post.md");
    assert!(misnamed.measure.is_some());
    let empty = by_id("2026-12-14_1100--111111111111");
    assert_eq!(empty.text, TextState::Damaged);
    assert_eq!(empty.damage.as_deref(), Some("original.md is missing"));
}

#[test]
fn a_kind_from_a_newer_bob_still_reads_but_is_never_written() {
    let temp = tempfile::tempdir().unwrap();
    let folder = publish_notes(temp.path(), &project_version())
        .unwrap()
        .directory;
    let path = folder.join("snapshot.json");
    let raw = fs::read_to_string(&path).unwrap();
    fs::write(&path, raw.replace("\"project\"", "\"chapter\"")).unwrap();
    let read = &kept(temp.path(), Layout::Notes)[0];
    assert_eq!(read.text, TextState::Kept);
    assert_eq!(read.subject_kind, Some(SubjectKind::Unknown));

    let refused = NoteVersion::new(
        spec("a.md", SubjectKind::Unknown, DigestScheme::Sha256),
        vec![file("a.md", FileRole::Subject, b"a")],
    );
    assert!(refused.is_err());
}

#[test]
fn a_source_set_must_name_its_subject_once_with_plain_paths() {
    let new = |files: Vec<SourceFile>| {
        NoteVersion::new(
            spec("a.md", SubjectKind::Note, DigestScheme::Sha256),
            files,
        )
    };
    assert!(new(vec![]).is_err());
    assert!(new(vec![file("b.md", FileRole::Subject, b"b")]).is_err());
    assert!(new(vec![file("a.md", FileRole::Embed, b"a")]).is_err());
    assert!(new(vec![
        file("a.md", FileRole::Subject, b"a"),
        file("a.md", FileRole::Embed, b"a"),
    ])
    .is_err());
    assert!(new(vec![
        file("a.md", FileRole::Subject, b"a"),
        file("../b.md", FileRole::Embed, b"b"),
    ])
    .is_err());
    assert!(new(vec![file("a.md", FileRole::Subject, b"a")]).is_ok());
}

#[test]
fn doctor_asks_for_the_notes_rules_only_once_the_store_exists() {
    let temp = tempfile::tempdir().unwrap();
    let notes_rules = |rows: &[String]| {
        rows.iter()
            .filter(|row| row.starts_with("snapshots: missing vault"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let rows = doctor(temp.path());
    assert!(notes_rules(&rows).is_empty(), "{rows:?}");
    // The legacy prose rows always ask, exactly as before.
    assert!(rows.contains(
        &"prose snapshots: missing vault .gitignore line `!/.bob/prose-snapshots/**/*.json`"
            .to_string()
    ));

    publish_notes(temp.path(), &project_version()).unwrap();
    assert_eq!(
        notes_rules(&doctor(temp.path())),
        [
            "snapshots: missing vault .gitignore line `!/.bob/snapshots/**/*.json`",
            "snapshots: missing vault .gitattributes line `.bob/snapshots/**/*.md -text`",
        ]
    );
    fs::write(
        temp.path().join(".gitignore"),
        "*\n!/.bob/snapshots/**/*.json\n",
    )
    .unwrap();
    fs::write(
        temp.path().join(".gitattributes"),
        "* text=auto eol=lf\n.bob/snapshots/**/*.md -text\n",
    )
    .unwrap();
    assert!(notes_rules(&doctor(temp.path())).is_empty());
    assert!(missing_git_rules(temp.path(), Layout::Notes).is_empty());
    // A healthy store adds no other rows once its note is in the vault;
    // until then its version belongs to no live note.
    assert!(
        doctor(temp.path())
            .iter()
            .any(|row| row.starts_with("snapshots:")
                && row.contains("unattached"))
    );
    fs::create_dir_all(temp.path().join("projects")).unwrap();
    fs::write(temp.path().join("projects/sase_blog.md"), "# Blog\n").unwrap();
    assert!(doctor(temp.path())
        .iter()
        .all(|row| !row.starts_with("snapshots:")));
}
