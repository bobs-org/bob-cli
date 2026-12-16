//! Source-set capture and the post-render check for kept versions.
//!
//! A **source set** is the exact bytes a print reads: the subject plus the
//! notes it embeds one level deep (an album family adds its members). Capture
//! runs the projection once, without pandoc, over a recording
//! [`SourceStore`] and keeps every file the store served for content. Lookup
//! reads (link labels, fragment checks, parent crumbs) are not part of the
//! set; they stay live by design. Attachments are recorded by digest, never
//! copied.
//!
//! Every capture read goes through [`saved_note`](crate::native::saved_note),
//! so Obsidian's transient empty save is never kept. A set of more than one
//! file is read a second time; when any digest moved, capture starts over, up
//! to [`STABILITY_RETRIES`] times, then refuses with `text-moving`. A single
//! file keeps the prose rule: one read, guarded by the caller's `-e`.
//!
//! An album, a track page, and a record share one subject, the album
//! ([`resolve_subject`]). Their source set is the album bundle: the album
//! note, every record, the bound story note when story order applies, and
//! the notes those embed. It is captured from one whole-album projection, so
//! a track page is never kept, and the version digest is the existing
//! `bob-album-edition-v1` composite.
//!
//! Printing from a kept version uses [`SourceStore::from_kept`].
//! [`verify_rendered_from`] then proves the renderer read exactly the kept
//! files and nothing else, which turns "printed from the kept text" from a
//! promise into an invariant. [`verify_album_rendered_from`] is the album
//! family's check.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Component, Path, PathBuf},
};

use super::{
    album_bundle::{album_family_digest, resolve_subject},
    classify::{
        classify_member_note, sha256_hex, ClassifiedNote, ContentRole,
        SourceFile, SourceLoader, SourceStore,
    },
    obsidian::SnapshotSettings,
    plan::{plan_projection, SnapshotPlan},
};
use crate::native::{
    capture::request_context::RequestScope, env as bob_env, saved_note,
};

/// Fresh captures after the first two-read disagreement.
const STABILITY_RETRIES: usize = 3;

/// One image or other attachment a print shows, recorded by digest only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentDigest {
    /// `/`-joined vault-relative path.
    pub path: String,
    pub sha256: String,
}

/// How a version digest is computed from its source set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigestScheme {
    /// The plain SHA-256 of a single-note subject.
    Sha256,
    /// The album composite over the album note and every record.
    AlbumEdition,
}

#[allow(dead_code)] // The version store records this in its manifest.
impl DigestScheme {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::AlbumEdition => "bob-album-edition-v1",
        }
    }
}

/// Everything one print of a note reads, captured at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceSet {
    /// The subject, classified from the captured bytes: the album for an
    /// album, a track page, or a record.
    pub note: ClassifiedNote,
    /// The page the capture started from (the subject itself, a track page,
    /// or a record).
    pub target: ClassifiedNote,
    /// Content files sorted by path; the subject is always present.
    pub files: Vec<SourceFile>,
    /// Attachments the print shows, sorted by path.
    pub attachments: Vec<AttachmentDigest>,
    pub scheme: DigestScheme,
    /// The version digest, as `source_note_sha256` records it for every
    /// reading copy: the subject's SHA-256, or the album edition digest.
    pub digest: String,
}

#[allow(dead_code)] // The snapshot keep and reading-copy phases consume this.
impl SourceSet {
    /// The subject note's own file.
    pub(crate) fn subject(&self) -> &SourceFile {
        self.files
            .iter()
            .find(|file| file.path == self.note.identity.vault_relative_path)
            .expect("capture always keeps the subject")
    }

    /// The version digest.
    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }
}

/// Why a source set could not be captured. Nothing is kept on any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SourceSetError {
    /// No member vault note lives at the path.
    NoteNotFound { note: String },
    /// The vault or the projection failed.
    Unreadable { message: String },
    /// The two reads kept disagreeing; these files moved.
    TextMoving { paths: Vec<String> },
}

impl SourceSetError {
    pub(crate) const fn code(&self) -> &'static str {
        match self {
            Self::NoteNotFound { .. } => "note-not-found",
            Self::Unreadable { .. } => "unreadable",
            Self::TextMoving { .. } => "text-moving",
        }
    }
}

impl fmt::Display for SourceSetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoteNotFound { note } => {
                write!(formatter, "no vault note at {note}")
            }
            Self::Unreadable { message } => formatter.write_str(message),
            Self::TextMoving { paths } => write!(
                formatter,
                "the text kept changing while bob read it ({}); nothing was \
                 kept, so retry once the edits settle",
                paths.join(", ")
            ),
        }
    }
}

impl std::error::Error for SourceSetError {}

/// The post-render check failed: the reading copy must not be filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RenderedFromError {
    /// The renderer asked for content the version never kept.
    OutsideKeptSet { paths: Vec<String> },
    /// The renderer's content differs from the kept files.
    SourceMismatch {
        /// Kept files the renderer never read.
        unread: Vec<String>,
        /// Files read with bytes other than the kept ones.
        changed: Vec<String>,
        /// Content the renderer read that was never kept.
        unexpected: Vec<String>,
    },
    /// The digest recomputed from what printed is not the version digest.
    DigestMismatch { expected: String, printed: String },
}

impl RenderedFromError {
    pub(crate) const fn code(&self) -> &'static str {
        match self {
            Self::OutsideKeptSet { .. } => "outside-kept-set",
            Self::SourceMismatch { .. } | Self::DigestMismatch { .. } => {
                "source-mismatch"
            }
        }
    }
}

impl fmt::Display for RenderedFromError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideKeptSet { paths } => write!(
                formatter,
                "the print read text this version never kept: {}",
                paths.join(", ")
            ),
            Self::SourceMismatch {
                unread,
                changed,
                unexpected,
            } => {
                formatter.write_str(
                    "the print did not read exactly the kept text",
                )?;
                for (label, paths) in [
                    ("unread", unread),
                    ("changed", changed),
                    ("not kept", unexpected),
                ] {
                    if !paths.is_empty() {
                        write!(formatter, "; {label}: {}", paths.join(", "))?;
                    }
                }
                Ok(())
            }
            Self::DigestMismatch { expected, printed } => write!(
                formatter,
                "the print's digest {printed} is not the version digest {expected}"
            ),
        }
    }
}

impl std::error::Error for RenderedFromError {}

/// Production capture loader: every read waits out an editor's in-place
/// save, so an empty file is believed only once it stays empty.
pub(crate) struct SavedNoteLoader<W = fn()> {
    wait: W,
}

impl SavedNoteLoader {
    pub(crate) fn new() -> Self {
        Self {
            wait: saved_note::pause,
        }
    }
}

#[cfg(test)]
impl<W: Fn()> SavedNoteLoader<W> {
    fn with_wait(wait: W) -> Self {
        Self { wait }
    }
}

impl<W: Fn()> SourceLoader for SavedNoteLoader<W> {
    fn load(&self, path: &Path) -> io::Result<Vec<u8>> {
        saved_note::read_with(path, &self.wait)
    }
}

/// Capture the source set of the vault note at `note` (vault-relative):
/// the subject and every file its print reads for content, with the
/// attachments it shows by digest. A track page or a record captures its
/// album's whole bundle.
pub(crate) fn capture_source_set(
    bob_dir: &Path,
    note: &Path,
) -> Result<SourceSet, SourceSetError> {
    capture_source_set_with(bob_dir, note, SavedNoteLoader::new)
}

/// [`capture_source_set`] over loaders from `loader`: one per capture pass
/// and one per second read, so no read is ever served from a cache.
pub(crate) fn capture_source_set_with<L: SourceLoader>(
    bob_dir: &Path,
    note: &Path,
    mut loader: impl FnMut() -> L,
) -> Result<SourceSet, SourceSetError> {
    let mut moving = BTreeSet::new();
    for _ in 0..=STABILITY_RETRIES {
        // One vault basename index per pass: an album projects every
        // record, and each would otherwise walk the vault again. A retry
        // opens a fresh scope, so it never resolves against stale paths.
        let (set, vault_root) = {
            let _request_scope = RequestScope::enter();
            capture_once(bob_dir, note, loader())?
        };
        if set.files.len() < 2 {
            return Ok(set);
        }
        let reader = loader();
        let changed = set
            .files
            .iter()
            .filter(|file| {
                !reader
                    .load(&vault_root.join(&file.path))
                    .is_ok_and(|bytes| sha256_hex(&bytes) == file.sha256)
            })
            .map(|file| file.path.clone())
            .collect::<Vec<_>>();
        if changed.is_empty() {
            return Ok(set);
        }
        moving.extend(changed);
    }
    Err(SourceSetError::TextMoving {
        paths: moving.into_iter().collect(),
    })
}

/// One capture pass: classify, resolve the subject, project it with every
/// option that widens what prints (closed tasks, legacy Source sections, and
/// `#hide` notes), and keep the content reads. The album family projects the
/// whole album, so every record and every embed any target prints is kept.
fn capture_once<L: SourceLoader>(
    bob_dir: &Path,
    note: &Path,
    loader: L,
) -> Result<(SourceSet, PathBuf), SourceSetError> {
    let display = note.to_string_lossy().replace('\\', "/");
    let not_found = || SourceSetError::NoteNotFound {
        note: display.clone(),
    };
    if note.as_os_str().is_empty()
        || !note
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(not_found());
    }
    let mut store =
        SourceStore::with_loader(bob_dir, loader).map_err(|error| {
            SourceSetError::Unreadable {
                message: format!("open vault {}: {error}", bob_dir.display()),
            }
        })?;
    let canonical = store
        .vault_root()
        .join(note)
        .canonicalize()
        .map_err(|_| not_found())?;
    let classified = classify_member_note(&mut store, &canonical, &display)
        .map_err(|_| not_found())?;
    let subject = resolve_subject(&mut store, &classified);
    let album_family = subject.is_album_family();
    let note = subject.subject;
    let settings = SnapshotSettings::read(store.vault_root());
    let plan = plan_projection(
        &mut store,
        note.clone(),
        &settings,
        bob_env::current_datetime().date(),
        None,
        true,
        true,
        &[],
        false,
    )
    .map_err(|message| SourceSetError::Unreadable { message })?;
    let files = store.content_sources();
    if !files
        .iter()
        .any(|file| file.path == note.identity.vault_relative_path)
    {
        return Err(SourceSetError::Unreadable {
            message: format!(
                "{} printed without reading its own text",
                note.identity.vault_relative_path
            ),
        });
    }
    // The plan's digest is the one every reading copy records. An album's
    // must also be the digest of the kept files, or a reprint from them
    // could never join this version.
    let scheme = if album_family {
        if album_family_digest(&files).as_deref()
            != Some(plan.source_digest.as_str())
        {
            return Err(SourceSetError::Unreadable {
                message: format!(
                    "album {} printed from files its digest does not cover",
                    note.identity.route
                ),
            });
        }
        DigestScheme::AlbumEdition
    } else {
        DigestScheme::Sha256
    };
    let set = SourceSet {
        note,
        target: subject.target,
        files,
        attachments: attachment_digests(&plan),
        scheme,
        digest: plan.source_digest.clone(),
    };
    Ok((set, store.vault_root().to_path_buf()))
}

/// The source set a finished print already read: every file `store` served
/// for content while projecting `plan`, under the subject that owns the
/// note's history. Nothing is read again, so the set and the print agree by
/// construction; `bob ref create` keeps it before printing.
///
/// A track page or record prints under its album. Its edition reads the
/// album note and every record, so the set is the album bundle; a record
/// print also reads its own page as the note it prints, which the set keeps
/// as a record. Embeds are kept only where this print read them: a print
/// without `-C` or `-U`, or of one track, may leave some out.
pub(crate) fn printed_source_set<L: SourceLoader>(
    store: &mut SourceStore<L>,
    plan: &SnapshotPlan,
) -> Result<SourceSet, SourceSetError> {
    let read = store.content_sources();
    let subject = resolve_subject(store, &plan.note);
    let album_family = subject.is_album_family();
    let note = subject.subject;
    let subject_path = note.identity.vault_relative_path.clone();
    let files = read
        .into_iter()
        .map(|file| {
            if album_family
                && file.role == ContentRole::Subject
                && file.path != subject_path
            {
                SourceFile {
                    role: ContentRole::Member,
                    ..file
                }
            } else {
                file
            }
        })
        .collect::<Vec<_>>();
    if !files.iter().any(|file| file.path == subject_path) {
        return Err(SourceSetError::Unreadable {
            message: format!(
                "{subject_path} printed without reading its own text"
            ),
        });
    }
    let scheme = if album_family {
        if album_family_digest(&files).as_deref()
            != Some(plan.source_digest.as_str())
        {
            return Err(SourceSetError::Unreadable {
                message: format!(
                    "album {} printed from files its digest does not cover",
                    note.identity.route
                ),
            });
        }
        DigestScheme::AlbumEdition
    } else {
        DigestScheme::Sha256
    };
    Ok(SourceSet {
        note,
        target: subject.target,
        files,
        attachments: attachment_digests(plan),
        scheme,
        digest: plan.source_digest.clone(),
    })
}

/// Digests of the attachments a plan shows. Missing images print as a
/// label and have nothing to record.
fn attachment_digests(plan: &SnapshotPlan) -> Vec<AttachmentDigest> {
    plan.projection
        .view
        .assets
        .iter()
        .filter(|asset| asset.missing_label.is_none())
        .filter_map(|asset| {
            let bytes = fs::read(&asset.canonical_source_path).ok()?;
            Some((
                asset
                    .vault_relative_path
                    .to_string_lossy()
                    .replace('\\', "/"),
                sha256_hex(&bytes),
            ))
        })
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .map(|(path, sha256)| AttachmentDigest { path, sha256 })
        .collect()
}

/// The post-render check: `store` printed from exactly `kept`. Every kept
/// file was read with its kept bytes, and no other content was read, so any
/// version digest computed from `kept` is also the digest of what printed.
pub(crate) fn verify_rendered_from<L: SourceLoader>(
    kept: &[SourceFile],
    store: &SourceStore<L>,
) -> Result<(), RenderedFromError> {
    check_rendered_from(kept, store, |_| true)
}

/// The post-render check for a single-note version: nothing outside `kept`
/// was read for content, everything read has its kept bytes, the subject
/// was read, and its SHA-256 is `digest`. A kept embed may go unread: a
/// version keeps the embeds of every passage (capture widens with `-C` and
/// `-U`), and a print without those options never reads the others.
pub(crate) fn verify_note_rendered_from<L: SourceLoader>(
    kept: &[SourceFile],
    digest: &str,
    store: &SourceStore<L>,
) -> Result<(), RenderedFromError> {
    check_rendered_from(kept, store, |file| file.role == ContentRole::Subject)?;
    let printed = kept
        .iter()
        .find(|file| file.role == ContentRole::Subject)
        .map(|file| file.sha256.clone())
        .unwrap_or_default();
    if printed == digest {
        Ok(())
    } else {
        Err(RenderedFromError::DigestMismatch {
            expected: digest.to_string(),
            printed,
        })
    }
}

/// The post-render check for an album version. Nothing outside `kept` was
/// read for content, everything read has its kept bytes, the album, every
/// record, and the story note were all read, and the album edition digest
/// recomputed from them is `digest`. A kept embed may go unread: a track or
/// a record prints only its own records' bodies, and `-C`/`-U` decide which
/// embedding passages print.
pub(crate) fn verify_album_rendered_from<L: SourceLoader>(
    kept: &[SourceFile],
    digest: &str,
    store: &SourceStore<L>,
) -> Result<(), RenderedFromError> {
    check_rendered_from(kept, store, |file| file.role != ContentRole::Embed)?;
    let printed = album_family_digest(kept).unwrap_or_default();
    if printed == digest {
        Ok(())
    } else {
        Err(RenderedFromError::DigestMismatch {
            expected: digest.to_string(),
            printed,
        })
    }
}

/// The shared post-render check; `must_read` names the kept files whose
/// absence from the print is a mismatch.
fn check_rendered_from<L: SourceLoader>(
    kept: &[SourceFile],
    store: &SourceStore<L>,
    must_read: impl Fn(&SourceFile) -> bool,
) -> Result<(), RenderedFromError> {
    let outside = store
        .outside_kept_reads()
        .into_iter()
        .map(|path| {
            path.strip_prefix(store.vault_root())
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect::<Vec<_>>();
    if !outside.is_empty() {
        return Err(RenderedFromError::OutsideKeptSet { paths: outside });
    }
    let rendered = store
        .content_sources()
        .into_iter()
        .map(|file| (file.path, file.sha256))
        .collect::<BTreeMap<_, _>>();
    let kept = kept
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect::<BTreeMap<_, _>>();
    let mut unread = Vec::new();
    let mut changed = Vec::new();
    for (path, file) in &kept {
        match rendered.get(*path) {
            None if must_read(file) => unread.push((*path).to_string()),
            None => {}
            Some(read) if *read != file.sha256 => {
                changed.push((*path).to_string());
            }
            Some(_) => {}
        }
    }
    let unexpected = rendered
        .keys()
        .filter(|path| !kept.contains_key(path.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if unread.is_empty() && changed.is_empty() && unexpected.is_empty() {
        Ok(())
    } else {
        Err(RenderedFromError::SourceMismatch {
            unread,
            changed,
            unexpected,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use chrono::NaiveDate;

    use super::*;
    use crate::native::highlights_ref::note_snapshot::classify::{
        ContentRole, FilesystemSourceLoader, SourceRead, SourceReadError,
    };

    const HOST: &str = "---\nparent: \"[[Area]]\"\n---\n# Host\n\nIntro line.\n\n![[part]]\n\nSee [[other#Heading]] and [[other#^blk]].\n\n![[pic.png]]\n";
    const PART: &str = "# Part\n\nOriginal embed text.\n";
    const OTHER: &str = "# Other\n\n## Heading\n\nA labelled line ^blk\n";
    const AREA: &str = "---\ntype: \"[[area]]\"\n---\n# Area\n";
    const PROJECT: &str = "---\ntype: \"[[project]]\"\nstatus: wip\nparent: \"[[Area]]\"\n---\n# Project\n\n- [ ] Open task\n\n![[part]]\n";

    struct Vault {
        _directory: tempfile::TempDir,
        root: PathBuf,
    }

    impl Vault {
        fn new(files: &[(&str, &[u8])]) -> Self {
            let directory = tempfile::tempdir().expect("temp vault");
            let root = directory.path().join("vault");
            for (relative, contents) in files {
                let path = root.join(relative);
                fs::create_dir_all(path.parent().expect("parent"))
                    .expect("create parent");
                fs::write(&path, contents).expect("write file");
            }
            let root = root.canonicalize().expect("canonical vault");
            Self {
                _directory: directory,
                root,
            }
        }

        fn standard() -> Self {
            Self::new(&[
                ("Area.md", AREA.as_bytes()),
                ("notes/host.md", HOST.as_bytes()),
                ("notes/part.md", PART.as_bytes()),
                ("notes/other.md", OTHER.as_bytes()),
                ("notes/pic.png", b"not really a png"),
            ])
        }

        fn path(&self, relative: &str) -> PathBuf {
            self.root.join(relative)
        }

        fn capture(&self, note: &str) -> SourceSet {
            capture_source_set(&self.root, Path::new(note)).expect("capture")
        }

        /// Project `note` from the live vault, as a plain `ref create` does.
        fn render_live(&self, note: &str) -> String {
            let mut store = SourceStore::open(&self.root).expect("store");
            let classified =
                classify_member_note(&mut store, &self.path(note), note)
                    .expect("classify live note");
            render(&mut store, classified)
        }
    }

    fn render<L: SourceLoader>(
        store: &mut SourceStore<L>,
        note: ClassifiedNote,
    ) -> String {
        let settings = SnapshotSettings::read(store.vault_root());
        plan_projection(
            store,
            note,
            &settings,
            NaiveDate::from_ymd_opt(2026, 12, 15).expect("date"),
            None,
            false,
            false,
            &[],
            false,
        )
        .expect("project note")
        .projected_markdown
    }

    /// Print `set` from a kept-universe store and run the post-render check.
    fn render_kept(
        vault: &Vault,
        kept: &[SourceFile],
        subject: &str,
    ) -> (String, Result<(), RenderedFromError>) {
        let mut store =
            SourceStore::from_kept(&vault.root, kept).expect("kept store");
        let note = store.kept_note(subject).expect("kept subject");
        let markdown = render(&mut store, note);
        (markdown, verify_rendered_from(kept, &store))
    }

    fn paths_and_roles(set: &SourceSet) -> Vec<(&str, ContentRole)> {
        set.files
            .iter()
            .map(|file| (file.path.as_str(), file.role))
            .collect()
    }

    #[test]
    fn capture_keeps_the_subject_and_its_embeds_but_never_lookups() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        assert_eq!(
            paths_and_roles(&set),
            vec![
                ("notes/host.md", ContentRole::Subject),
                ("notes/part.md", ContentRole::Embed),
            ],
            "link labels and fragment checks on notes/other.md are lookups"
        );
        assert_eq!(set.digest(), sha256_hex(HOST.as_bytes()));
        assert_eq!(set.subject().bytes.as_ref(), HOST.as_bytes());
        assert_eq!(
            set.attachments,
            vec![AttachmentDigest {
                path: "notes/pic.png".to_string(),
                sha256: sha256_hex(b"not really a png"),
            }]
        );

        let project_vault = Vault::standard();
        fs::write(project_vault.path("notes/project.md"), PROJECT)
            .expect("write project");
        let project_set = project_vault.capture("notes/project.md");
        assert_eq!(
            paths_and_roles(&project_set),
            vec![
                ("notes/part.md", ContentRole::Embed),
                ("notes/project.md", ContentRole::Subject),
            ],
            "the parent crumb's Area.md title is a lookup"
        );
    }

    #[test]
    fn kept_rendering_matches_live_rendering_when_nothing_changed() {
        let vault = Vault::standard();
        let live = vault.render_live("notes/host.md");
        let set = vault.capture("notes/host.md");
        let (kept, verified) = render_kept(&vault, &set.files, "notes/host.md");
        assert_eq!(kept, live);
        assert_eq!(verified, Ok(()));
        assert!(kept.contains("Original embed text"), "{kept}");
        assert!(kept.contains("A labelled line"), "{kept}");
    }

    #[test]
    fn an_embed_edited_between_keep_and_print_prints_the_kept_embed() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        fs::write(
            vault.path("notes/part.md"),
            "# Part\n\nEdited embed text.\n",
        )
        .expect("edit embed");
        assert!(vault
            .render_live("notes/host.md")
            .contains("Edited embed text"));

        let (kept, verified) = render_kept(&vault, &set.files, "notes/host.md");
        assert!(kept.contains("Original embed text"), "{kept}");
        assert!(!kept.contains("Edited embed text"), "{kept}");
        assert_eq!(verified, Ok(()));
    }

    #[test]
    fn kept_files_print_after_the_live_files_are_deleted() {
        let vault = Vault::standard();
        let live = vault.render_live("notes/host.md");
        let set = vault.capture("notes/host.md");
        fs::remove_file(vault.path("notes/part.md")).expect("delete embed");
        fs::remove_file(vault.path("notes/host.md")).expect("delete subject");

        let (kept, verified) = render_kept(&vault, &set.files, "notes/host.md");
        assert_eq!(kept, live);
        assert_eq!(verified, Ok(()));
    }

    #[test]
    fn a_moved_embed_prints_from_its_kept_path() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        fs::create_dir_all(vault.path("archive")).expect("archive dir");
        fs::rename(vault.path("notes/part.md"), vault.path("archive/part.md"))
            .expect("move embed");
        fs::write(vault.path("archive/part.md"), "# Part\n\nMoved text.\n")
            .expect("edit moved embed");
        assert!(vault.render_live("notes/host.md").contains("Moved text"));

        let (kept, verified) = render_kept(&vault, &set.files, "notes/host.md");
        assert!(kept.contains("Original embed text"), "{kept}");
        assert!(!kept.contains("Moved text"), "{kept}");
        assert_eq!(verified, Ok(()));
    }

    #[test]
    fn an_unseeded_content_read_is_typed_and_trips_the_check() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        let subject_only = vec![set.subject().clone()];

        let mut store =
            SourceStore::from_kept(&vault.root, &subject_only).expect("store");
        let embed = vault.path("notes/part.md");
        assert_eq!(
            store.read_canonical(
                &embed,
                SourceRead::Content(ContentRole::Embed)
            ),
            Err(SourceReadError::OutsideKeptSet {
                path: embed.clone()
            })
        );
        assert_eq!(
            store
                .read_canonical(&embed, SourceRead::Lookup)
                .expect("lookups stay live")
                .as_ref(),
            PART.as_bytes()
        );

        let (_, verified) = render_kept(&vault, &subject_only, "notes/host.md");
        let error = verified.expect_err("the embed was never kept");
        assert_eq!(
            error,
            RenderedFromError::OutsideKeptSet {
                paths: vec!["notes/part.md".to_string()]
            }
        );
        assert_eq!(error.code(), "outside-kept-set");
    }

    #[test]
    fn a_kept_file_the_print_never_read_fails_the_check() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        let mut kept = set.files.clone();
        kept.push(SourceFile::new(
            "notes/stray.md",
            ContentRole::Embed,
            b"# Stray\n".to_vec(),
        ));
        let (_, verified) = render_kept(&vault, &kept, "notes/host.md");
        let error = verified.expect_err("stray kept file was never read");
        assert_eq!(
            error,
            RenderedFromError::SourceMismatch {
                unread: vec!["notes/stray.md".to_string()],
                changed: Vec::new(),
                unexpected: Vec::new(),
            }
        );
        assert_eq!(error.code(), "source-mismatch");
    }

    #[test]
    fn a_live_render_that_drifted_from_the_kept_set_fails_the_check() {
        let vault = Vault::standard();
        let set = vault.capture("notes/host.md");
        fs::write(vault.path("notes/part.md"), "# Part\n\nEdited.\n")
            .expect("edit embed");
        let mut store = SourceStore::open(&vault.root).expect("live store");
        let note = classify_member_note(
            &mut store,
            &vault.path("notes/host.md"),
            "notes/host.md",
        )
        .expect("classify");
        render(&mut store, note);
        assert_eq!(
            verify_rendered_from(&set.files, &store),
            Err(RenderedFromError::SourceMismatch {
                unread: Vec::new(),
                changed: vec!["notes/part.md".to_string()],
                unexpected: Vec::new(),
            })
        );
    }

    #[test]
    fn an_empty_then_restored_file_never_captures_empty_bytes() {
        let vault = Vault::new(&[
            ("notes/host.md", b"# Host\n\n![[part]]\n"),
            ("notes/part.md", b""),
        ]);
        let part = vault.path("notes/part.md");
        let restore = {
            let part = part.clone();
            move || {
                if fs::read(&part).is_ok_and(|bytes| bytes.is_empty()) {
                    fs::write(&part, PART).expect("finish the save");
                }
            }
        };

        // A plain read in the save window would keep the empty file.
        let racy = capture_source_set_with(
            &vault.root,
            Path::new("notes/host.md"),
            || FilesystemSourceLoader,
        )
        .expect("plain capture");
        assert_eq!(
            racy.files
                .iter()
                .find(|file| file.path == "notes/part.md")
                .map(|file| file.bytes.len()),
            Some(0)
        );

        let set = capture_source_set_with(
            &vault.root,
            Path::new("notes/host.md"),
            || SavedNoteLoader::with_wait(restore.clone()),
        )
        .expect("capture");
        let kept_part = set
            .files
            .iter()
            .find(|file| file.path == "notes/part.md")
            .expect("embed kept");
        assert_eq!(kept_part.bytes.as_ref(), PART.as_bytes());
    }

    /// Serves `moving` with a new version on every read until `settle`
    /// reads have happened; every other file reads from disk.
    struct MovingLoader {
        moving: PathBuf,
        reads: Rc<Cell<usize>>,
        settle: usize,
    }

    impl SourceLoader for MovingLoader {
        fn load(&self, path: &Path) -> io::Result<Vec<u8>> {
            if path != self.moving {
                return fs::read(path);
            }
            let read = self.reads.get();
            self.reads.set(read + 1);
            let version = read.min(self.settle);
            Ok(format!("# Part\n\nVersion {version}.\n").into_bytes())
        }
    }

    fn capture_moving(
        vault: &Vault,
        note: &str,
        moving: &str,
        settle: usize,
    ) -> (Result<SourceSet, SourceSetError>, usize) {
        let reads = Rc::new(Cell::new(0));
        let result =
            capture_source_set_with(&vault.root, Path::new(note), || {
                MovingLoader {
                    moving: vault.path(moving),
                    reads: reads.clone(),
                    settle,
                }
            });
        (result, reads.get())
    }

    #[test]
    fn two_reads_that_keep_disagreeing_refuse_as_text_moving() {
        let vault = Vault::standard();
        let (result, reads) = capture_moving(
            &vault,
            "notes/host.md",
            "notes/part.md",
            usize::MAX,
        );
        let error = result.expect_err("the embed never settles");
        assert_eq!(
            error,
            SourceSetError::TextMoving {
                paths: vec!["notes/part.md".to_string()]
            }
        );
        assert_eq!(error.code(), "text-moving");
        assert_eq!(reads, 2 * (STABILITY_RETRIES + 1));
    }

    #[test]
    fn a_set_that_settles_on_a_retry_is_kept() {
        let vault = Vault::standard();
        let (result, reads) =
            capture_moving(&vault, "notes/host.md", "notes/part.md", 1);
        let set = result.expect("settles on the second pass");
        let part = set
            .files
            .iter()
            .find(|file| file.path == "notes/part.md")
            .expect("embed kept");
        assert_eq!(part.bytes.as_ref(), b"# Part\n\nVersion 1.\n");
        assert_eq!(reads, 4, "two passes, each with a second read");
    }

    #[test]
    fn a_single_file_set_is_read_once() {
        let vault = Vault::new(&[("notes/solo.md", b"# Solo\n\nAlone.\n")]);
        let (result, reads) = capture_moving(
            &vault,
            "notes/solo.md",
            "notes/solo.md",
            usize::MAX,
        );
        let set = result.expect("one file needs no second read");
        assert_eq!(
            paths_and_roles(&set),
            vec![("notes/solo.md", ContentRole::Subject)]
        );
        assert_eq!(reads, 1);
    }

    #[test]
    fn capture_refuses_paths_that_are_not_vault_notes() {
        let vault = Vault::standard();
        for note in ["../outside.md", "/abs.md", "notes/missing.md", ""] {
            let error = capture_source_set(&vault.root, Path::new(note))
                .expect_err("not a vault note");
            assert_eq!(error.code(), "note-not-found", "{note}");
        }
        fs::create_dir_all(vault.path(".bob")).expect("dot dir");
        fs::write(vault.path(".bob/hidden.md"), "# Hidden\n").expect("write");
        let error =
            capture_source_set(&vault.root, Path::new(".bob/hidden.md"))
                .expect_err("dot directories hold no notes");
        assert_eq!(error.code(), "note-not-found");
    }

    #[test]
    fn a_kept_store_refuses_unsafe_or_damaged_files() {
        let vault = Vault::standard();
        let escape = SourceFile::new(
            "../outside.md",
            ContentRole::Subject,
            b"x".to_vec(),
        );
        assert_eq!(
            SourceStore::from_kept(&vault.root, &[escape])
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::InvalidInput)
        );
        let mut damaged = SourceFile::new(
            "notes/host.md",
            ContentRole::Subject,
            b"x".to_vec(),
        );
        damaged.sha256 = sha256_hex(b"y");
        assert_eq!(
            SourceStore::from_kept(&vault.root, &[damaged])
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::InvalidData)
        );
        let twice = SourceFile::new(
            "notes/host.md",
            ContentRole::Subject,
            b"x".to_vec(),
        );
        assert_eq!(
            SourceStore::from_kept(&vault.root, &[twice.clone(), twice])
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::InvalidInput)
        );
    }
}
