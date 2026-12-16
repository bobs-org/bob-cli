//! Keep-first for `bob ref create` over scratch vaults: a print keeps
//! exactly what it read, names a version that already holds it, keeps an
//! album's bundle for a track or record print, and leaves refused kinds and
//! prose alone.

use std::{fs, path::PathBuf};

use chrono::NaiveDate;

use super::{holds_print, keep_printed, PrintedKeep, PrintedState};
use crate::native::{
    highlights_ref::note_snapshot::{
        album_family_digest, classify_member_note, plan_projection,
        printed_source_set, ContentRole, SnapshotPlan, SnapshotSettings,
        SourceStore,
    },
    kept_versions::{
        sha256_hex, FileRole, KeptFile, Layout, SnapshotMode,
        SourceFile as KeptSource,
    },
    snapshots::{
        history,
        tests::{Vault, INNER},
    },
};

const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 12, 15) {
    Some(date) => date,
    None => panic!("print date"),
};
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n# Area\n";
const HOST: &str = "---\nparent: \"[[Area]]\"\n---\n# Host\n\nIntro line.\n\n![[part]]\n\n- [ ] Open task\n";
const PART: &str = "# Part\n\nOriginal embed text.\n";

fn note_vault() -> Vault {
    let vault = Vault::new();
    vault.write("Area.md", AREA);
    vault.write("notes/host.md", HOST);
    vault.write("notes/part.md", PART);
    vault
}

/// Project NOTE as a default `bob ref create` does, then keep what that
/// projection read.
fn print_and_keep(
    vault: &Vault,
    note: &str,
    dry_run: bool,
) -> (Option<Result<PrintedKeep, String>>, SnapshotPlan) {
    let mut store = SourceStore::open(&vault.root).unwrap();
    let classified =
        classify_member_note(&mut store, &vault.root.join(note), note).unwrap();
    let plan = plan_projection(
        &mut store,
        classified,
        &SnapshotSettings::read(&vault.root),
        DATE,
        None,
        false,
        false,
        &[],
        false,
    )
    .unwrap();
    let kept = keep_printed(&vault.root, &mut store, &plan, dry_run);
    (kept, plan)
}

fn kept(vault: &Vault, note: &str, dry_run: bool) -> PrintedKeep {
    print_and_keep(vault, note, dry_run).0.unwrap().unwrap()
}

/// The version folders the notes store holds for SUBJECT.
fn version_dirs(vault: &Vault, subject: &str) -> Vec<PathBuf> {
    let store = Layout::Notes.subject_store(&vault.root, subject).unwrap();
    let mut found = fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn roles(files: &[KeptFile]) -> Vec<(&str, FileRole)> {
    files
        .iter()
        .map(|file| (file.path.as_str(), file.role))
        .collect()
}

#[test]
fn a_note_print_keeps_exactly_what_it_read_and_names_it_after() {
    let vault = note_vault();
    let (outcome, plan) = print_and_keep(&vault, "notes/host.md", false);
    let first = outcome.unwrap().unwrap();
    assert_eq!(first.state, PrintedState::Kept);
    assert_eq!(first.ordinal, 1);
    let dirs = version_dirs(&vault, "notes/host.md");
    assert_eq!(dirs.len(), 1);
    let id = dirs[0].file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        first.directory,
        format!(".bob/snapshots/notes/host.snap/{id}")
    );
    assert_eq!(
        fs::read(dirs[0].join("files/notes/host.md")).unwrap(),
        HOST.as_bytes()
    );
    assert_eq!(
        fs::read(dirs[0].join("files/notes/part.md")).unwrap(),
        PART.as_bytes()
    );

    let history =
        history::for_subject(&vault.root, &vault.eligible("notes/host.md"))
            .unwrap();
    let latest = history.latest_kept().unwrap();
    assert_eq!(latest.digest.as_deref(), Some(plan.source_digest.as_str()));
    assert_eq!(latest.mode, Some(SnapshotMode::Reading));
    assert_eq!(
        roles(&latest.files),
        [
            ("notes/host.md", FileRole::Subject),
            ("notes/part.md", FileRole::Embed)
        ]
    );

    let again = kept(&vault, "notes/host.md", false);
    assert_eq!(again.state, PrintedState::AlreadyKept);
    assert_eq!((again.ordinal, &again.directory), (1, &first.directory));
    assert_eq!(version_dirs(&vault, "notes/host.md").len(), 1);
}

#[test]
fn an_embed_edit_is_a_new_version_and_a_dry_run_writes_nothing() {
    let vault = note_vault();
    assert_eq!(
        kept(&vault, "notes/host.md", false).state,
        PrintedState::Kept
    );
    vault.write("notes/part.md", "# Part\n\nEdited embed text.\n");

    let preview = kept(&vault, "notes/host.md", true);
    assert_eq!(preview.state, PrintedState::Planned);
    assert_eq!(preview.ordinal, 2);
    assert_eq!(version_dirs(&vault, "notes/host.md").len(), 1);

    let second = kept(&vault, "notes/host.md", false);
    assert_eq!(second.state, PrintedState::Kept);
    assert_eq!(second.ordinal, 2);
    let dirs = version_dirs(&vault, "notes/host.md");
    assert_eq!(dirs.len(), 2);
    assert!(dirs.iter().any(|dir| {
        fs::read_to_string(dir.join("files/notes/part.md"))
            .unwrap()
            .contains("Edited embed text")
    }));
}

#[test]
fn a_version_bob_snapshots_keep_made_already_holds_the_print() {
    let vault = note_vault();
    vault.keep(
        "notes/host.md",
        "2026-12-14T09:00:00-0500",
        SnapshotMode::MarkdownOnly,
    );
    let named = kept(&vault, "notes/host.md", false);
    assert_eq!(named.state, PrintedState::AlreadyKept);
    assert_eq!(named.ordinal, 1);
    assert_eq!(version_dirs(&vault, "notes/host.md").len(), 1);
}

#[test]
fn a_track_or_record_print_keeps_its_album_bundle() {
    let vault = Vault::album();
    let track = format!("{INNER}.md");
    let (outcome, plan) = print_and_keep(&vault, &track, false);
    let first = outcome.unwrap().unwrap();
    assert_eq!(first.state, PrintedState::Kept);
    assert!(first.directory.starts_with(".bob/snapshots/eat.snap/"));

    let history =
        history::for_subject(&vault.root, &vault.eligible("eat.md")).unwrap();
    let latest = history.latest_kept().unwrap();
    assert_eq!(latest.digest.as_deref(), Some(plan.source_digest.as_str()));
    let mut expected = vec![("eat.md".to_string(), FileRole::Subject)];
    expected.extend(
        (1..=6).map(|record| (format!("eat/r{record}.md"), FileRole::Member)),
    );
    let mut found = roles(&latest.files)
        .into_iter()
        .map(|(path, role)| (path.to_string(), role))
        .collect::<Vec<_>>();
    found.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(found, expected);
    assert!(latest
        .files
        .iter()
        .all(|file| !file.path.contains("/tracks/")));

    // A record print reads its own page as the note it prints, and still
    // keeps it as a record of the same album version.
    for target in ["eat/r4.md", "eat.md"] {
        let named = kept(&vault, target, false);
        assert_eq!(named.state, PrintedState::AlreadyKept, "{target}");
        assert_eq!(named.ordinal, 1, "{target}");
    }

    let sibling = fs::read_to_string(vault.root.join("eat/r2.md")).unwrap();
    vault.write(
        "eat/r2.md",
        &format!("{sibling}\nAn edited sibling line.\n"),
    );
    let second = kept(&vault, &track, false);
    assert_eq!(second.state, PrintedState::Kept);
    assert_eq!(second.ordinal, 2);
    assert_eq!(version_dirs(&vault, "eat.md").len(), 2);
}

#[test]
fn prose_and_refused_kinds_keep_nothing_here() {
    let vault = note_vault();
    vault.write(
        "post.md",
        "---\ntype: \"[[prose]]\"\nparent: \"[[Area]]\"\n---\n\n# Draft\n\nWords.\n",
    );
    vault.write("2026/20261215.md", "# Tuesday\n\nA day.\n");
    for note in ["post.md", "2026/20261215.md"] {
        assert_eq!(print_and_keep(&vault, note, false).0, None, "{note}");
    }
    assert!(!vault.root.join(".bob/snapshots").exists());
}

fn kept_file(path: &str, role: FileRole, text: &str) -> KeptFile {
    KeptFile {
        path: path.to_string(),
        stored: PathBuf::from("files").join(path),
        role,
        sha256: Some(sha256_hex(text.as_bytes())),
        bytes: Some(text.as_bytes().to_vec()),
    }
}

fn printed_file(path: &str, role: FileRole, text: &str) -> KeptSource {
    KeptSource {
        path: path.to_string(),
        role,
        bytes: text.as_bytes().to_vec(),
    }
}

#[test]
fn a_version_holds_a_print_that_read_a_subset_of_its_exact_text() {
    use FileRole::{Embed, Member, Subject};
    let note = [
        kept_file("host.md", Subject, "host"),
        kept_file("part.md", Embed, "part"),
        kept_file("closed.md", Embed, "closed"),
    ];
    let narrower = [
        printed_file("host.md", Subject, "host"),
        printed_file("part.md", Embed, "part"),
    ];
    assert!(holds_print(&note, &narrower));
    // A renamed note with the same bytes is the same subject.
    let renamed = [printed_file("moved.md", Subject, "host")];
    assert!(holds_print(&note, &renamed));
    let edited = [
        printed_file("host.md", Subject, "host"),
        printed_file("part.md", Embed, "edited"),
    ];
    assert!(!holds_print(&note, &edited));
    let unkept = [
        printed_file("host.md", Subject, "host"),
        printed_file("new.md", Embed, "new"),
    ];
    assert!(!holds_print(&note, &unkept));

    // Every record must be read: one the print no longer finds was deleted.
    let album = [
        kept_file("eat.md", Subject, "album"),
        kept_file("eat/r1.md", Member, "one"),
        kept_file("eat/r2.md", Member, "two"),
        kept_file("aside.md", Embed, "aside"),
    ];
    let whole = [
        printed_file("eat.md", Subject, "album"),
        printed_file("eat/r1.md", Member, "one"),
        printed_file("eat/r2.md", Member, "two"),
    ];
    assert!(holds_print(&album, &whole));
    assert!(!holds_print(&album, &whole[..2]));
}

#[test]
fn the_printed_set_carries_the_album_digest_of_the_whole_bundle() {
    let vault = Vault::album();
    let mut store = SourceStore::open(&vault.root).unwrap();
    let classified = classify_member_note(
        &mut store,
        &vault.root.join("eat/r4.md"),
        "eat/r4.md",
    )
    .unwrap();
    let plan = plan_projection(
        &mut store,
        classified,
        &SnapshotSettings::read(&vault.root),
        DATE,
        None,
        false,
        false,
        &[],
        false,
    )
    .unwrap();
    let set = printed_source_set(&mut store, &plan).unwrap();
    assert_eq!(set.note.identity.vault_relative_path, "eat.md");
    assert_eq!(set.target.identity.vault_relative_path, "eat/r4.md");
    assert_eq!(album_family_digest(&set.files), Some(plan.source_digest));
    let subjects = set
        .files
        .iter()
        .filter(|file| file.role == ContentRole::Subject)
        .map(|file| file.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(subjects, ["eat.md"]);
}

#[test]
fn a_prose_album_track_print_keeps_its_bound_story_note() {
    use crate::native::highlights_ref::note_snapshot::album_projection::tests::{
        story_files, story_track_pages,
    };
    let vault = Vault::new();
    for (path, text) in story_files(true).into_iter().chain(story_track_pages())
    {
        vault.write(&path, &text);
    }
    let track = "z/tracks/section/parts/memory.md";
    let (outcome, _) = print_and_keep(&vault, track, false);
    assert_eq!(outcome.unwrap().unwrap().state, PrintedState::Kept);
    let history =
        history::for_subject(&vault.root, &vault.eligible("z.md")).unwrap();
    let latest = history.latest_kept().unwrap();
    assert!(
        latest.files.iter().any(|file| file.role == FileRole::Story),
        "{:?}",
        roles(&latest.files)
    );
    for target in ["z.md", "z/hot.md"] {
        assert_eq!(
            kept(&vault, target, false).state,
            PrintedState::AlreadyKept,
            "{target}"
        );
    }
}
