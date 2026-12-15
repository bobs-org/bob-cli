//! Which notes keep snapshots, and the subject a gesture joins.
//!
//! Eight kinds are eligible: prose, the album family (album, track page,
//! record), project (including a terminal one), area, notebook, and an
//! ordinary note. An album, its track pages, and its records share one
//! subject, the album. Five meta and dated kinds are refused with a
//! teaching sentence: reference notes, daily and period notes, bank notes,
//! the vault root, and mail notes. Every test is an existing predicate:
//! the vault root and bank notes by path, daily notes by path, reference,
//! period, and mail notes by the rules their own features use. Nothing is
//! guessed from a name.

use std::path::{Path, PathBuf};

use crate::native::{
    highlights_ref::note_snapshot::{
        classify_member_note, resolve_subject, NoteKind, SourceLoader,
        SourceRead, SourceStore,
    },
    kept_versions::SubjectKind,
};

/// A note that keeps snapshots: its subject, the page named, and the
/// subject's kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Eligible {
    /// The note that owns the history, vault-relative
    /// (`sase_blog_zettel.md`).
    pub(crate) subject: String,
    /// The page the gesture named, vault-relative: the subject itself, or
    /// a track page or record of the subject's album.
    pub(crate) target: String,
    pub(crate) kind: SubjectKind,
}

impl Eligible {
    pub(crate) fn subject_route(&self) -> &str {
        route_of(&self.subject)
    }

    pub(crate) fn target_route(&self) -> &str {
        route_of(&self.target)
    }
}

/// A refused kind and the sentence that teaches the right action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefusedKind {
    Reference,
    Daily,
    Period,
    Bank,
    Root,
    Mail,
}

impl RefusedKind {
    /// The kind as JSON names it.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Daily => "daily",
            Self::Period => "period",
            Self::Bank => "bank",
            Self::Root => "root",
            Self::Mail => "mail",
        }
    }

    /// The kind as a sentence names it.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Reference => "a reference note",
            Self::Daily => "a daily note",
            Self::Period => "a period note",
            Self::Bank => "a bank note",
            Self::Root => "the vault root",
            Self::Mail => "a mail note",
        }
    }

    /// What to do instead.
    pub(crate) const fn teaching(self) -> &'static str {
        match self {
            Self::Reference => {
                "Reference notes are already reading copies; snapshot the note it was printed from."
            }
            Self::Daily | Self::Period => {
                "Daily and period notes are already dated records; vault Git keeps their history."
            }
            Self::Bank => {
                "Bank notes are ledgers; vault Git keeps their history."
            }
            Self::Root => {
                "The vault root is a hub, not a document; snapshot an area or project instead."
            }
            Self::Mail => {
                "Mail notes mirror Gmail; snapshot the note you are writing from it."
            }
        }
    }
}

/// Why a note has no snapshot subject. Every refusal writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// NOTE names no vault note.
    NoteNotFound { message: String },
    /// NOTE is a refused kind.
    NotEligible { note: String, kind: RefusedKind },
    /// The vault could not be read.
    Unreadable { message: String },
}

impl Refusal {
    pub(crate) const fn code(&self) -> &'static str {
        match self {
            Self::NoteNotFound { .. } => "note-not-found",
            Self::NotEligible { .. } => "not-eligible",
            Self::Unreadable { .. } => "unreadable",
        }
    }

    pub(crate) fn message(&self) -> String {
        match self {
            Self::NoteNotFound { message } | Self::Unreadable { message } => {
                message.clone()
            }
            Self::NotEligible { note, kind } => {
                format!("{note} is {}. {}", kind.label(), kind.teaching())
            }
        }
    }

    /// The refused kind, for JSON.
    pub(crate) fn refused_kind(&self) -> Option<RefusedKind> {
        match self {
            Self::NotEligible { kind, .. } => Some(*kind),
            _ => None,
        }
    }
}

/// Resolve NOTE (a vault-relative path, route, or unique stem) to its
/// snapshot subject.
pub(crate) fn resolve(bob_dir: &Path, note: &str) -> Result<Eligible, Refusal> {
    let relative = crate::native::prose::resolve_vault_note(bob_dir, note)
        .map_err(|message| Refusal::NoteNotFound { message })?;
    let mut store =
        SourceStore::open(bob_dir).map_err(|error| Refusal::Unreadable {
            message: format!("open vault {}: {error}", bob_dir.display()),
        })?;
    classify(&mut store, bob_dir, &relative)
}

/// [`resolve`] for a vault-relative note path, over an open store. Every
/// read is a lookup.
pub(crate) fn classify<L: SourceLoader>(
    store: &mut SourceStore<L>,
    bob_dir: &Path,
    relative: &Path,
) -> Result<Eligible, Refusal> {
    let shown = relative.to_string_lossy().replace('\\', "/");
    let refuse = |kind| {
        Err(Refusal::NotEligible {
            note: shown.clone(),
            kind,
        })
    };
    if crate::native::vault_root::is_vault_root_path(&shown) {
        return refuse(RefusedKind::Root);
    }
    if crate::native::note_catalog::is_bank_note(relative) {
        return refuse(RefusedKind::Bank);
    }
    if crate::native::note_catalog::is_daily(relative) {
        return refuse(RefusedKind::Daily);
    }
    let not_found = || Refusal::NoteNotFound {
        message: format!("{shown} is not a vault note"),
    };
    let canonical = store
        .vault_root()
        .join(relative)
        .canonicalize()
        .map_err(|_| not_found())?;
    let note = classify_member_note(store, &canonical, &shown)
        .map_err(|_| not_found())?;
    let own = |kind| {
        Ok(Eligible {
            subject: note.identity.vault_relative_path.clone(),
            target: note.identity.vault_relative_path.clone(),
            kind,
        })
    };
    match note.kind {
        NoteKind::Prose => return own(SubjectKind::Prose),
        NoteKind::Area => return own(SubjectKind::Area),
        NoteKind::Project | NoteKind::TerminalProject => {
            return own(SubjectKind::Project)
        }
        NoteKind::Album | NoteKind::Track | NoteKind::Record => {
            let family = resolve_subject(store, &note);
            if family.is_album_family() {
                return Ok(Eligible {
                    subject: family.subject.identity.vault_relative_path,
                    target: family.target.identity.vault_relative_path,
                    kind: SubjectKind::Album,
                });
            }
            // A record or track whose album does not resolve prints as an
            // ordinary note, so it keeps an ordinary note's history.
        }
        NoteKind::Ordinary => {}
    }
    let bytes = store
        .read_canonical(&note.canonical_path, SourceRead::Lookup)
        .map_err(|error| Refusal::Unreadable {
            message: format!("read {shown}: {error}"),
        })?;
    let text = String::from_utf8_lossy(&bytes);
    let frontmatter = crate::native::projects::parse_frontmatter(&text);
    let types = frontmatter
        .as_ref()
        .map(crate::native::projects::frontmatter_type_names)
        .unwrap_or_default();
    let has_type = |name: &str| types.iter().any(|value| value == name);
    if has_type("ref") || under_ref_dir(store.vault_root(), bob_dir, relative) {
        return refuse(RefusedKind::Reference);
    }
    let stem = relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if crate::native::note_catalog::is_period_note(stem, has_type("day")) {
        return refuse(RefusedKind::Period);
    }
    if crate::native::gmail::note::parse::parse_frontmatter_only(&text)
        .is_some_and(|front| {
            crate::native::gmail::close_guard::predicate::is_mail_note_frontmatter(
                &front,
            )
        })
    {
        return refuse(RefusedKind::Mail);
    }
    if frontmatter
        .as_ref()
        .is_some_and(crate::native::projects::frontmatter_is_notebook)
    {
        return own(SubjectKind::Notebook);
    }
    own(SubjectKind::Note)
}

/// Whether the note lives in the configured reference directory, where
/// every note is a reference note.
fn under_ref_dir(vault_root: &Path, bob_dir: &Path, relative: &Path) -> bool {
    let ref_dir = crate::native::ref_library::configured_ref_dir(bob_dir);
    let ref_dir = ref_dir.canonicalize().unwrap_or(ref_dir);
    ref_dir
        .strip_prefix(vault_root)
        .ok()
        .map(PathBuf::from)
        .is_some_and(|prefix| {
            !prefix.as_os_str().is_empty() && relative.starts_with(prefix)
        })
}

/// A vault path's route: the path without `.md`.
pub(crate) fn route_of(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}
