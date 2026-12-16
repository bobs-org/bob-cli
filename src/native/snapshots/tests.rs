//! Eligibility, derived history, and live drift over scratch vaults.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use super::{
    drift,
    eligibility::{self, Eligible, Refusal, RefusedKind},
    history::{self, MemberChanges, SubjectHistory},
    measure, readings,
};
use crate::native::{
    highlights_ref::note_snapshot::{
        album_projection::tests::{nested_track_files, record},
        capture_source_set,
        source_set::DigestScheme as CapturedScheme,
        ContentRole,
    },
    kept_versions::{
        findings, publish_notes, DigestScheme, FileRole, Layout, NoteVersion,
        NoteVersionSpec, SnapshotMode, SourceFile, SubjectKind, TextState,
    },
    prose::snapshots::PendingReading,
};

pub(super) const INNER: &str = "eat/tracks/section/what/macros/inner";
pub(super) const WHAT: &str = "eat/tracks/section/what";

/// A scratch vault: its own directory, never the live one.
pub(super) struct Vault {
    _temp: tempfile::TempDir,
    pub(super) root: PathBuf,
}

impl Vault {
    pub(super) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        Self { _temp: temp, root }
    }

    pub(super) fn album() -> Self {
        let vault = Self::new();
        for (path, text) in nested_track_files() {
            vault.write(&path, &text);
        }
        vault
    }

    pub(super) fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub(super) fn eligible(&self, note: &str) -> Eligible {
        eligibility::resolve(&self.root, note).unwrap()
    }

    fn refusal(&self, note: &str) -> Refusal {
        eligibility::resolve(&self.root, note).unwrap_err()
    }

    /// Keep NOTE's live source set the way `bob snapshots keep` will, and
    /// return the version id and digest.
    pub(super) fn keep(
        &self,
        note: &str,
        captured: &str,
        mode: SnapshotMode,
    ) -> (String, String) {
        let eligible = self.eligible(note);
        let set = capture_source_set(&self.root, Path::new(&eligible.subject))
            .unwrap();
        let files = set
            .files
            .iter()
            .map(|file| SourceFile {
                path: file.path.clone(),
                role: match file.role {
                    ContentRole::Subject => FileRole::Subject,
                    ContentRole::Member => FileRole::Member,
                    ContentRole::Story => FileRole::Story,
                    ContentRole::Embed => FileRole::Embed,
                },
                bytes: file.bytes.to_vec(),
            })
            .collect::<Vec<_>>();
        let subject = files
            .iter()
            .find(|file| file.role == FileRole::Subject)
            .unwrap()
            .bytes
            .clone();
        let members = files
            .iter()
            .filter(|file| file.role == FileRole::Member)
            .count();
        let version = NoteVersion::new(
            NoteVersionSpec {
                subject: eligible.subject.clone(),
                subject_kind: eligible.kind,
                subject_created: readings::note_created(
                    &String::from_utf8_lossy(&subject),
                ),
                captured: captured.to_string(),
                label: None,
                mode,
                host: "elsewhere".to_string(),
                digest_scheme: match set.scheme {
                    CapturedScheme::Sha256 => DigestScheme::Sha256,
                    CapturedScheme::AlbumEdition => {
                        DigestScheme::AlbumEditionV1
                    }
                },
                measure: measure::measure(eligible.kind, &subject, members),
                attachments: Vec::new(),
                recovered: None,
            },
            files,
        )
        .unwrap();
        assert_eq!(version.manifest().digest, set.digest);
        publish_notes(&self.root, &version).unwrap();
        (version.manifest().id.clone(), set.digest)
    }

    /// A reading copy of TARGET, printed from the version with DIGEST.
    /// Without a digest it is a print from before the catalog.
    pub(super) fn reading(
        &self,
        name: &str,
        target: &str,
        digest: Option<&str>,
        captured: &str,
        options: &[&str],
    ) {
        let pointer =
            format!(".bob/ref-sources/notes/{name}--0123abcd/source.md");
        self.write(
            &format!("ref/notes/{name}.md"),
            &format!(
                "---\ntype: [[ref]]\nref_type: notes\nsource_note: \"[[{target}]]\"\nsource_markdown: {pointer}\nstatus: read\ncreated: {captured}\n---\n# {name}\n"
            ),
        );
        if let Some(digest) = digest {
            self.write(
                &pointer.replace("source.md", "code.json"),
                &serde_json::json!({
                    "version": 1,
                    "captured_at": captured,
                    "source": {
                        "source_note": target,
                        "source_note_sha256": digest,
                        "source_note_options": options,
                    },
                    "pdf": {"sha256": "0".repeat(64)},
                })
                .to_string(),
            );
        }
    }

    pub(super) fn history(&self, note: &str) -> SubjectHistory {
        let eligible = self.eligible(note);
        let mut history = history::for_subject(&self.root, &eligible).unwrap();
        let mut targets = history
            .reading_targets()
            .map(str::to_string)
            .collect::<BTreeSet<_>>();
        targets.insert(eligible.target_route().to_string());
        history.live = drift::live(&self.root, &history, &targets);
        history
    }
}

fn ids(history: &SubjectHistory) -> Vec<&str> {
    history.versions.iter().map(|row| row.id.as_str()).collect()
}

#[test]
fn refused_kinds_teach_what_to_snapshot_instead() {
    let vault = Vault::new();
    vault.write("root.md", "# Root\n");
    vault.write("bank.md", "# Bank\n");
    vault.write("2026/20261215.md", "# Tuesday\n");
    vault.write("2026/2026-W50.md", "# Week\n");
    vault.write("ref/notes/printed.md", "# Printed\n");
    vault.write("elsewhere.md", "---\ntype: [[ref]]\n---\n# Ref\n");
    vault.write("mail/thread.md", "---\ntype: \"[[mail]]\"\n---\n# Mail\n");
    vault.write(
        "mail/synced.md",
        "---\ngmail_thread_id: abc123\n---\n# Mail\n",
    );
    for (note, kind) in [
        ("root.md", RefusedKind::Root),
        ("bank.md", RefusedKind::Bank),
        ("2026/20261215.md", RefusedKind::Daily),
        ("2026/2026-W50.md", RefusedKind::Period),
        ("ref/notes/printed.md", RefusedKind::Reference),
        ("elsewhere.md", RefusedKind::Reference),
        ("mail/thread.md", RefusedKind::Mail),
        ("mail/synced.md", RefusedKind::Mail),
    ] {
        let refusal = vault.refusal(note);
        assert_eq!(refusal.code(), "not-eligible", "{note}");
        assert_eq!(refusal.refused_kind(), Some(kind), "{note}");
        assert_eq!(
            refusal.message(),
            format!("{note} is {}. {}", kind.label(), kind.teaching()),
        );
    }
    assert_eq!(
        RefusedKind::Reference.teaching(),
        "Reference notes are already reading copies; snapshot the note it was printed from."
    );
    assert_eq!(vault.refusal("missing.md").code(), "note-not-found");
}

#[test]
fn eligible_notes_resolve_to_their_subject() {
    let vault = Vault::album();
    vault.write("post.md", "---\ntype: [[prose]]\n---\n# Post\n");
    vault.write(
        "projects/ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n",
    );
    vault.write(
        "projects/done.md",
        "---\ntype: [[project]]\nstatus: done\n---\n# Done\n",
    );
    vault.write("book.md", "---\ntype: [[notebook]]\n---\n# Book\n");
    vault.write("plain.md", "# Plain\n");
    for (note, subject, target, kind) in [
        ("post.md", "post.md", "post.md", SubjectKind::Prose),
        (
            "projects/ship.md",
            "projects/ship.md",
            "projects/ship.md",
            SubjectKind::Project,
        ),
        (
            "projects/done.md",
            "projects/done.md",
            "projects/done.md",
            SubjectKind::Project,
        ),
        ("Area.md", "Area.md", "Area.md", SubjectKind::Area),
        ("book.md", "book.md", "book.md", SubjectKind::Notebook),
        ("plain.md", "plain.md", "plain.md", SubjectKind::Note),
        ("eat", "eat.md", "eat.md", SubjectKind::Album),
        ("eat/r4.md", "eat.md", "eat/r4.md", SubjectKind::Album),
        (
            INNER,
            "eat.md",
            "eat/tracks/section/what/macros/inner.md",
            SubjectKind::Album,
        ),
    ] {
        let eligible = vault.eligible(note);
        assert_eq!(
            (
                eligible.subject.as_str(),
                eligible.target.as_str(),
                eligible.kind
            ),
            (subject, target, kind),
            "{note}"
        );
    }
}

#[test]
fn an_album_history_joins_readings_and_tracks_drift_per_target() {
    let vault = Vault::album();
    let (v1, d1) =
        vault.keep("eat", "2026-12-01T09:00:00-0500", SnapshotMode::Reading);
    vault.reading(
        "inner",
        INNER,
        Some(&d1),
        "2026-12-01T09:05:00-0500",
        &["toc"],
    );
    // A print from before versions were kept: its text was never kept.
    vault.reading("old", "eat", None, "2026-11-01T09:00:00-0500", &[]);
    // An unrelated record changes; the inner track does not.
    vault.write(
        "eat/r5.md",
        &record("Box Card", "extra_child", Some("seed"), "", "More.\n"),
    );
    let (v2, _) =
        vault.keep("eat", "2026-12-02T09:00:00-0500", SnapshotMode::Reading);
    // Live: a record inside the `what` track changes and one is added.
    vault.write(
        "eat/r1.md",
        &record("What Full", "what", Some("seed"), "", "Edited.\n"),
    );
    vault.write(
        "eat/r7.md",
        &record("New Card", "art", Some("seed"), "", ""),
    );

    let history = vault.history(INNER);
    assert_eq!(history.subject, "eat.md");
    assert_eq!(history.kind, SubjectKind::Album);
    assert_eq!(
        ids(&history),
        ["ref:ref/notes/old.md", v1.as_str(), v2.as_str()]
    );
    let [old, first, second] = history.versions.as_slice() else {
        panic!("three rows");
    };
    assert_eq!(
        (old.text, old.ordinal, old.store),
        (TextState::NotKept, 1, None)
    );
    assert_eq!(old.readings.len(), 1);
    assert_eq!(old.readings[0].target, "eat");
    assert_eq!((first.ordinal, second.ordinal), (2, 3));
    assert_eq!(first.readings.len(), 1);
    assert_eq!(first.readings[0].target, INNER);
    assert_eq!(first.readings[0].options, ["toc"]);
    assert_eq!(first.readings[0].status.as_deref(), Some("read"));
    let measure = first.measure.unwrap();
    assert_eq!((measure.value, measure.delta), (6, None));
    assert_eq!(
        second.members,
        Some(MemberChanges {
            edited: 1,
            ..MemberChanges::default()
        })
    );
    assert_eq!(second.measure.unwrap().delta, Some(0));
    // Kept on another host for reading, and no copy has arrived yet.
    assert_eq!(second.pending, Some(PendingReading::Elsewhere));

    let live = history.live.as_ref().unwrap();
    assert!(live.changed);
    assert_eq!(live.measure_delta, Some(1));
    assert_eq!(
        live.members,
        Some(MemberChanges {
            added: 1,
            edited: 1,
            ..MemberChanges::default()
        })
    );
    // The inner track's records are untouched since the first version.
    assert!(!live.targets[INNER].changed);
    assert_eq!(
        live.targets[INNER].unchanged_since.as_deref(),
        Some(v1.as_str())
    );

    // Each target compares only its own records: `what` holds the edit.
    let mut targets = BTreeSet::new();
    targets.insert(INNER.to_string());
    targets.insert(WHAT.to_string());
    let live = drift::live(&vault.root, &history, &targets).unwrap();
    assert!(!live.targets[INNER].changed);
    assert_eq!(
        live.targets[INNER].unchanged_since.as_deref(),
        Some(v1.as_str())
    );
    assert!(live.targets[WHAT].changed);
    assert_eq!(live.targets[WHAT].unchanged_since, None);
}

#[test]
fn per_target_members_count_only_their_own_scope() {
    let vault = Vault::album();
    let (v1, _) =
        vault.keep("eat", "2026-12-01T09:00:00-0500", SnapshotMode::Reading);
    // Sibling edit outside the inner track's scope.
    vault.write(
        "eat/r5.md",
        &record("Box Card", "extra_child", Some("seed"), "", "More.\n"),
    );
    let (_v2, _) =
        vault.keep("eat", "2026-12-02T09:00:00-0500", SnapshotMode::Reading);
    // Live: one record inside WHAT changes.
    vault.write(
        "eat/r1.md",
        &record("What Full", "what", Some("seed"), "", "Edited.\n"),
    );
    let history = vault.history(INNER);
    let live = history.live.as_ref().unwrap();
    // Sibling edit left the inner track untouched: zero members, unchanged.
    let inner = &live.targets[INNER];
    assert!(!inner.changed);
    assert_eq!(inner.unchanged_since.as_deref(), Some(v1.as_str()));
    assert_eq!(inner.members, Some(MemberChanges::default()));
    // In-scope edit reports edited:1 for WHAT.
    let mut targets = BTreeSet::new();
    targets.insert(INNER.to_string());
    targets.insert(WHAT.to_string());
    let live = drift::live(&vault.root, &history, &targets).unwrap();
    assert!(!live.targets[INNER].changed);
    assert_eq!(live.targets[INNER].members, Some(MemberChanges::default()));
    assert!(live.targets[WHAT].changed);
    assert_eq!(
        live.targets[WHAT].members,
        Some(MemberChanges {
            edited: 1,
            ..MemberChanges::default()
        })
    );
    // Measures: track targets count records, album counts all members.
    let inner_measure = live.targets[INNER].measure.unwrap();
    assert_eq!(
        inner_measure.unit,
        crate::native::kept_versions::MeasureUnit::Records
    );
    let what_measure = live.targets[WHAT].measure.unwrap();
    assert_eq!(
        what_measure.unit,
        crate::native::kept_versions::MeasureUnit::Records
    );
    assert!(what_measure.value >= inner_measure.value);
}

#[test]
fn a_renamed_note_keeps_its_history_and_a_copy_takes_none() {
    let vault = Vault::new();
    let text =
        "---\ncreated: 2026-10-01T09:00\n---\n# Ideas\n\nOne two three.\n";
    vault.write("ideas.md", text);
    let (v1, _) = vault.keep(
        "ideas.md",
        "2026-12-01T09:00:00-0500",
        SnapshotMode::MarkdownOnly,
    );
    vault.write("copy.md", text);
    assert_eq!(ids(&vault.history("ideas.md")), [v1.as_str()]);
    assert!(vault.history("copy.md").versions.is_empty());

    // Moved: the one note with its created stamp takes the history.
    fs::remove_file(vault.root.join("copy.md")).unwrap();
    fs::create_dir_all(vault.root.join("notes")).unwrap();
    fs::rename(
        vault.root.join("ideas.md"),
        vault.root.join("notes/ideas.md"),
    )
    .unwrap();
    let history = vault.history("notes/ideas.md");
    assert_eq!(ids(&history), [v1.as_str()]);
    assert_eq!(history.kind, SubjectKind::Note);
    assert_eq!(
        history.versions[0].measure.unwrap().value,
        crate::native::prose::note_words(text) as u64
    );
    let live = history.live.unwrap();
    assert!(!live.changed, "a rename alone is not a change");
    assert_eq!(live.measure_delta, Some(0));

    // Two notes share the stamp: the version is ambiguous, never guessed.
    vault.write("other.md", text);
    let versions =
        crate::native::kept_versions::read_store(&vault.root, Layout::Notes)
            .unwrap();
    let unresolved = history::unresolved_notes(&vault.root, &versions);
    assert_eq!(
        unresolved.ambiguous,
        [(
            v1.clone(),
            vec!["notes/ideas.md".to_string(), "other.md".to_string()]
        )]
    );
    assert!(vault.history("other.md").versions.is_empty());
    let all = history::all(&vault.root).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].subject, "ideas.md");
}

#[test]
fn a_project_measures_open_tasks() {
    let vault = Vault::new();
    vault.write(
        "projects/ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task one\n- [x] #task two\n- [ ] #task three\n",
    );
    let (v1, _) = vault.keep(
        "projects/ship.md",
        "2026-12-01T09:00:00-0500",
        SnapshotMode::MarkdownOnly,
    );
    vault.write(
        "projects/ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task one\n- [x] #task two\n- [x] #task three\n",
    );
    let history = vault.history("projects/ship.md");
    assert_eq!(ids(&history), [v1.as_str()]);
    let measure = history.versions[0].measure.unwrap();
    assert_eq!(measure.value, 2);
    assert_eq!(history.live.unwrap().measure_delta, Some(-1));
}

#[test]
fn check_reports_damage_staging_and_missing_rules_without_repairing() {
    let vault = Vault::new();
    vault.write("ideas.md", "# Ideas\n");
    let (v1, _) = vault.keep(
        "ideas.md",
        "2026-12-01T09:00:00-0500",
        SnapshotMode::MarkdownOnly,
    );
    let store = Layout::Notes
        .subject_store(&vault.root, "ideas.md")
        .unwrap();
    fs::write(store.join(&v1).join("files/ideas.md"), "# Edited\n").unwrap();
    fs::create_dir_all(store.join("2026-12-02_0900--0123456789ab.123.tmp"))
        .unwrap();
    let found = findings(&vault.root);
    let codes = found
        .iter()
        .filter(|finding| finding.store == Layout::Notes)
        .map(|finding| finding.code)
        .collect::<Vec<_>>();
    assert!(codes.contains(&"damaged"), "{found:?}");
    assert!(codes.contains(&"staging"), "{found:?}");
    assert!(codes.contains(&"missing-git-rule"), "{found:?}");
    assert!(!found.iter().any(|finding| finding.store == Layout::Prose));
    // Nothing is repaired.
    assert_eq!(
        fs::read_to_string(store.join(&v1).join("files/ideas.md")).unwrap(),
        "# Edited\n"
    );
    let history = vault.history("ideas.md");
    assert_eq!(history.versions[0].text, TextState::Damaged);
    assert!(history.latest_kept().is_none());
    assert!(history.live.unwrap().changed);
}
