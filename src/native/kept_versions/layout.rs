//! Where each layout keeps a subject's versions, and the names it uses.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use super::parse_timestamp;

const PROSE_ROOT: &str = ".bob/prose-snapshots";
const NOTES_ROOT: &str = ".bob/snapshots";
/// The suffix that marks a subject's folder in the notes layout. A vault
/// route mirrored under it can't collide with a folder of the same name.
pub(super) const SUBJECT_SUFFIX: &str = ".snap";
pub(super) const LOCK_FILE: &str = ".write.lock";
pub(super) const MANIFEST_FILE: &str = "snapshot.json";
/// The legacy prose layout's one text file.
pub(super) const PROSE_TEXT_FILE: &str = "original.md";
/// The notes layout's folder of kept files, mirrored by vault path.
pub(super) const NOTES_FILES_DIR: &str = "files";

/// One on-disk store layout. Serialized as a version's `store`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Layout {
    /// `.bob/prose-snapshots/<note-stem>/<id>/original.md`, schema 1.
    Prose,
    /// `.bob/snapshots/<route>.snap/<id>/files/<path>`, schema 2.
    Notes,
}

impl Layout {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const ALL: [Self; 2] = [Self::Prose, Self::Notes];

    /// The store's folder, relative to the vault.
    pub(crate) fn root(self) -> &'static str {
        match self {
            Self::Prose => PROSE_ROOT,
            Self::Notes => NOTES_ROOT,
        }
    }

    /// The vault Git rules this store needs, so a version syncs byte for
    /// byte: its manifests must be tracked and its text kept exact.
    pub(super) fn git_rules(self) -> [(&'static str, &'static str); 2] {
        match self {
            Self::Prose => [
                (".gitignore", "!/.bob/prose-snapshots/**/*.json"),
                (
                    ".gitattributes",
                    ".bob/prose-snapshots/**/original.md -text",
                ),
            ],
            Self::Notes => [
                (".gitignore", "!/.bob/snapshots/**/*.json"),
                (".gitattributes", ".bob/snapshots/**/*.md -text"),
            ],
        }
    }

    /// How `bob ref doctor` names this store.
    pub(super) fn doctor_label(self) -> &'static str {
        match self {
            Self::Prose => "prose snapshots",
            Self::Notes => "snapshots",
        }
    }

    /// The machine-local folder of reading-copy locks for this store.
    pub(super) fn reading_lock_directory(self) -> &'static str {
        match self {
            Self::Prose => "prose-snapshot-readings",
            Self::Notes => "snapshot-readings",
        }
    }

    /// The one folder that holds a subject's versions. Prose names it after
    /// the note's stem; the notes layout mirrors the note's vault route.
    pub(crate) fn subject_store(
        self,
        bob_dir: &Path,
        subject: &str,
    ) -> Result<PathBuf, String> {
        Ok(bob_dir
            .join(self.root())
            .join(self.subject_folder(subject)?))
    }

    /// A version's folder, relative to the vault, for people to read.
    pub(crate) fn shown_directory(self, subject: &str, id: &str) -> String {
        let folder = match self {
            Self::Prose => Path::new(subject)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_string(),
            Self::Notes => format!(
                "{}{SUBJECT_SUFFIX}",
                subject.strip_suffix(".md").unwrap_or(subject)
            ),
        };
        format!("{}/{folder}/{id}", self.root())
    }

    fn subject_folder(self, subject: &str) -> Result<PathBuf, String> {
        match self {
            Self::Prose => {
                let note = safe_relative(Path::new(subject))?;
                let stem = note
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| {
                        "snapshot note path has no UTF-8 stem".to_string()
                    })?;
                Ok(PathBuf::from(stem))
            }
            Self::Notes => {
                let route = subject_route(subject)?;
                Ok(PathBuf::from(format!("{route}{SUBJECT_SUFFIX}")))
            }
        }
    }
}

/// The folder name for a version: local capture time to the minute, then
/// the first 12 digits of the version digest.
pub(crate) fn version_id(captured: &str, digest: &str) -> String {
    let minute = parse_timestamp(captured)
        .map(|time| time.format("%Y-%m-%d_%H%M").to_string())
        .unwrap_or_else(|| "1970-01-01_0000".to_string());
    format!("{minute}--{}", digest.get(..12).unwrap_or(digest))
}

/// Whether a folder name has a version id's shape.
pub(super) fn is_version_id(name: &str) -> bool {
    let Some((minute, digest)) = name.split_once("--") else {
        return false;
    };
    digest.len() == 12
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && chrono::NaiveDateTime::parse_from_str(minute, "%Y-%m-%d_%H%M")
            .is_ok()
}

/// Whether a folder is an interrupted publish: `<version-id>.<pid>.tmp`.
pub(super) fn is_staging(name: &str) -> bool {
    name.strip_suffix(".tmp")
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(id, pid)| {
            is_version_id(id) && pid.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// A safe folder name for a version: not empty, not a path, not staging.
pub(super) fn check_id(id: &str, digest: &str) -> Result<(), String> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.ends_with(".tmp")
    {
        return Err("snapshot id is not a safe directory name".to_string());
    }
    if digest.len() < 12 || !id.ends_with(&digest[..12]) {
        return Err("snapshot manifest digest does not match its text and id"
            .to_string());
    }
    Ok(())
}

/// A vault-relative path, as the legacy prose store accepts it.
pub(super) fn safe_relative(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
            )
        })
    {
        return Err("snapshot note path must be vault-relative".to_string());
    }
    Ok(path.to_path_buf())
}

/// A vault path the notes layout accepts: forward slashes, plain names only,
/// so the same manifest reads the same on every host.
pub(super) fn vault_path(path: &str) -> Result<&str, String> {
    let plain = !path.is_empty()
        && !path.contains('\\')
        && path.split('/').all(|segment| {
            !segment.is_empty() && segment != "." && segment != ".."
        })
        && !Path::new(path).is_absolute();
    if plain {
        Ok(path)
    } else {
        Err(format!("snapshot path {path:?} must be a plain vault path"))
    }
}

/// A subject's vault route: its Markdown path without `.md`.
pub(super) fn subject_route(subject: &str) -> Result<&str, String> {
    let route = vault_path(subject)?
        .strip_suffix(".md")
        .filter(|route| !route.is_empty() && !route.ends_with('/'))
        .ok_or_else(|| {
            format!("snapshot subject {subject:?} must be a Markdown path")
        })?;
    Ok(route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_subjects_mirror_their_route_and_prose_keeps_its_stem() {
        let vault = Path::new("/vault");
        assert_eq!(
            Layout::Notes
                .subject_store(vault, "projects/sase_blog.md")
                .unwrap(),
            Path::new("/vault/.bob/snapshots/projects/sase_blog.snap")
        );
        // A note and a folder of the same name get different stores.
        assert_ne!(
            Layout::Notes
                .subject_store(vault, "sase_blog_zettel.md")
                .unwrap(),
            Layout::Notes
                .subject_store(vault, "sase_blog_zettel/close.md")
                .unwrap()
                .parent()
                .unwrap()
        );
        assert_eq!(
            Layout::Prose
                .subject_store(vault, "drafts/post.md")
                .unwrap(),
            Path::new("/vault/.bob/prose-snapshots/post")
        );
        assert_eq!(
            Layout::Notes.shown_directory("a/b.md", "id"),
            ".bob/snapshots/a/b.snap/id"
        );
        assert_eq!(
            Layout::Prose.shown_directory("a/b.md", "id"),
            ".bob/prose-snapshots/b/id"
        );
    }

    #[test]
    fn notes_subjects_must_be_plain_markdown_paths() {
        for bad in [
            "",
            "/abs.md",
            "../up.md",
            "a/../b.md",
            "./a.md",
            "a//b.md",
            "a\\b.md",
            "note.txt",
            ".md",
            "dir/.md",
        ] {
            assert!(subject_route(bad).is_err(), "{bad:?} should be refused");
        }
        assert_eq!(subject_route("a/b.c.md").unwrap(), "a/b.c");
    }

    #[test]
    fn version_ids_have_one_shape() {
        let id = version_id(
            "2026-12-13T20:12:05-0500",
            "85ad5ffa3da3fa37001478707fe7af6b1fc7b7202b361714f4e7841eba22ef3a",
        );
        assert_eq!(id, "2026-12-13_2012--85ad5ffa3da3");
        assert!(is_version_id(&id));
        assert!(is_staging(&format!("{id}.4242.tmp")));
        assert!(!is_staging("drafts.tmp"));
        assert!(!is_staging(&format!("{id}.tmp")));
        for other in [
            "x.snap",
            "2026-12-13_2012--85AD5FFA3DA3",
            "2026-12-13_2012--85ad5ffa3da",
            "2026-12-13--85ad5ffa3da3",
            "drafts",
        ] {
            assert!(!is_version_id(other), "{other}");
        }
    }
}
