//! Version manifests: the legacy prose schema 1 and the notes schema 2.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    forward,
    layout::{check_id, safe_relative, subject_route, vault_path, version_id},
    sha256_hex, valid_sha256,
};

pub(super) const PROSE_SCHEMA_VERSION: u8 = 1;
pub(super) const NOTES_SCHEMA_VERSION: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SnapshotMode {
    Reading,
    MarkdownOnly,
}

/// The legacy prose manifest. Its fields and their order are a wire
/// contract: every prose version ever kept was written with them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProseManifest {
    pub(crate) schema_version: u8,
    pub(crate) id: String,
    pub(crate) note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note_created: Option<String>,
    pub(crate) captured: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    pub(crate) words: usize,
    pub(crate) sha256: String,
    pub(crate) host: String,
    pub(crate) mode: SnapshotMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recovered: Option<String>,
}

impl ProseManifest {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        note: &Path,
        note_created: Option<String>,
        captured: String,
        label: Option<String>,
        words: usize,
        host: String,
        mode: SnapshotMode,
        bytes: &[u8],
    ) -> Self {
        let sha256 = sha256_hex(bytes);
        Self {
            schema_version: PROSE_SCHEMA_VERSION,
            id: version_id(&captured, &sha256),
            note: forward(note),
            note_created,
            captured,
            label,
            words,
            sha256,
            host,
            mode,
            recovered: None,
        }
    }

    /// Whether this manifest describes exactly `bytes` under a safe name.
    pub(super) fn validate(&self, bytes: &[u8]) -> Result<(), String> {
        if self.schema_version != PROSE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported prose snapshot schema {}",
                self.schema_version
            ));
        }
        let note = safe_relative(Path::new(&self.note))?;
        if note.extension().and_then(|value| value.to_str()) != Some("md") {
            return Err("snapshot note must be a Markdown path".to_string());
        }
        let digest = sha256_hex(bytes);
        check_id(&self.id, &digest)?;
        if self.sha256 != digest {
            return Err(
                "snapshot manifest digest does not match its text and id"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// What kind of note owns a history. A newer Bob may record a kind this one
/// doesn't know; such a version still reads, but this Bob never writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SubjectKind {
    Prose,
    Album,
    Project,
    Area,
    Notebook,
    Note,
    #[serde(other)]
    Unknown,
}

/// The unit a version is measured in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MeasureUnit {
    Words,
    Records,
    OpenTasks,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Measure {
    pub(crate) unit: MeasureUnit,
    pub(crate) value: u64,
}

/// Why a file is in a source set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileRole {
    /// The note that owns the history.
    Subject,
    /// A note the subject embeds, one level deep.
    Embed,
    /// An album member record.
    Member,
    /// The prose note an album's story order reads.
    Story,
    #[serde(other)]
    Unknown,
}

/// How a version's digest is computed from its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DigestScheme {
    /// The subject file's own SHA-256, as reading copies record it.
    #[serde(rename = "sha256")]
    Sha256,
    /// The album composite over the album note and its members.
    #[serde(rename = "bob-album-edition-v1")]
    AlbumEditionV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ManifestFile {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
    pub(crate) role: FileRole,
}

/// An image or other attachment the print read. Recorded, never copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ManifestAttachment {
    pub(crate) path: String,
    pub(crate) sha256: String,
}

/// The schema 2 manifest of one notes-layout version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NoteManifest {
    pub(crate) schema_version: u8,
    pub(crate) id: String,
    pub(crate) subject: String,
    pub(crate) subject_kind: SubjectKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) subject_created: Option<String>,
    pub(crate) captured: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    pub(crate) mode: SnapshotMode,
    pub(crate) host: String,
    pub(crate) digest: String,
    pub(crate) digest_scheme: DigestScheme,
    pub(crate) measure: Measure,
    pub(crate) files: Vec<ManifestFile>,
    #[serde(default)]
    pub(crate) attachments: Vec<ManifestAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recovered: Option<String>,
}

impl NoteManifest {
    /// Check everything a manifest says about itself: its schema, paths,
    /// one subject file, unique paths, well-formed digests, and an id that
    /// ends with its digest. File bytes are checked separately.
    pub(super) fn check_structure(&self) -> Result<(), String> {
        if self.schema_version != NOTES_SCHEMA_VERSION {
            return Err(format!(
                "unsupported snapshot schema {}",
                self.schema_version
            ));
        }
        subject_route(&self.subject)?;
        if !valid_sha256(&self.digest) {
            return Err("snapshot digest is not a SHA-256".to_string());
        }
        check_id(&self.id, &self.digest)?;
        if self.files.is_empty() {
            return Err("snapshot lists no files".to_string());
        }
        let mut seen = BTreeSet::new();
        for file in &self.files {
            vault_path(&file.path)?;
            if !valid_sha256(&file.sha256) {
                return Err(format!(
                    "snapshot file {} has no valid SHA-256",
                    file.path
                ));
            }
            if !seen.insert(file.path.as_str()) {
                return Err(format!("snapshot lists {} twice", file.path));
            }
        }
        let subjects = self
            .files
            .iter()
            .filter(|file| file.role == FileRole::Subject)
            .collect::<Vec<_>>();
        if !matches!(subjects.as_slice(), [file] if file.path == self.subject) {
            return Err(
                "snapshot must list its subject as its one subject file"
                    .to_string(),
            );
        }
        for attachment in &self.attachments {
            vault_path(&attachment.path)?;
            if !valid_sha256(&attachment.sha256) {
                return Err(format!(
                    "snapshot attachment {} has no valid SHA-256",
                    attachment.path
                ));
            }
        }
        Ok(())
    }

    /// The version digest its files' recorded SHA-256s give under its
    /// scheme. Readers pass digests they computed from the kept bytes.
    pub(super) fn digest_of(
        &self,
        sha256_of: impl Fn(&ManifestFile) -> Option<String>,
    ) -> Option<String> {
        let subject = self
            .files
            .iter()
            .find(|file| file.role == FileRole::Subject)?;
        let subject_sha = sha256_of(subject)?;
        match self.digest_scheme {
            DigestScheme::Sha256 => Some(subject_sha),
            DigestScheme::AlbumEditionV1 => {
                let stem = subject_route(&self.subject).ok()?;
                let mut members = BTreeMap::new();
                for file in &self.files {
                    if file.role == FileRole::Member {
                        members.insert(
                            PathBuf::from(&file.path),
                            sha256_of(file)?,
                        );
                    }
                }
                Some(album_edition_digest(stem, &subject_sha, &members))
            }
        }
    }

    /// The digest the manifest's own per-file SHA-256s give.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn recorded_digest(&self) -> Option<String> {
        self.digest_of(|file| Some(file.sha256.clone()))
    }
}

fn album_edition_digest(
    stem: &str,
    album_sha256: &str,
    members: &BTreeMap<PathBuf, String>,
) -> String {
    use crate::native::highlights_ref::note_snapshot::album;
    album::edition_digest(&album::edition_sources(stem, album_sha256, members))
}

// The notes-layout writer is wired by `bob snapshots keep` (bob-cli-z0.8)
// and its history by `bob snapshots` (bob-cli-z0.6); until then tests are
// the only caller.

/// One file of a frozen source set: its vault path, role, and exact bytes.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFile {
    pub(crate) path: String,
    pub(crate) role: FileRole,
    pub(crate) bytes: Vec<u8>,
}

/// Everything a notes-layout version records besides its files.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteVersionSpec {
    pub(crate) subject: String,
    pub(crate) subject_kind: SubjectKind,
    pub(crate) subject_created: Option<String>,
    pub(crate) captured: String,
    pub(crate) label: Option<String>,
    pub(crate) mode: SnapshotMode,
    pub(crate) host: String,
    pub(crate) digest_scheme: DigestScheme,
    pub(crate) measure: Measure,
    pub(crate) attachments: Vec<ManifestAttachment>,
    pub(crate) recovered: Option<String>,
}

/// A notes-layout version ready to publish: a manifest and the bytes of
/// each file it lists, in the same order.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteVersion {
    manifest: NoteManifest,
    contents: Vec<Vec<u8>>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl NoteVersion {
    /// Freeze a source set. The subject file comes first, then the rest by
    /// path; the digest and id follow from the bytes and the scheme.
    pub(crate) fn new(
        spec: NoteVersionSpec,
        mut files: Vec<SourceFile>,
    ) -> Result<Self, String> {
        if spec.subject_kind == SubjectKind::Unknown
            || spec.measure.unit == MeasureUnit::Unknown
            || files.iter().any(|file| file.role == FileRole::Unknown)
        {
            return Err(
                "snapshot kind, measure, and roles must be known".to_string()
            );
        }
        files.sort_by(|left, right| {
            (left.role != FileRole::Subject, &left.path)
                .cmp(&(right.role != FileRole::Subject, &right.path))
        });
        let listed = files
            .iter()
            .map(|file| ManifestFile {
                path: file.path.clone(),
                sha256: sha256_hex(&file.bytes),
                bytes: file.bytes.len() as u64,
                role: file.role,
            })
            .collect::<Vec<_>>();
        let mut manifest = NoteManifest {
            schema_version: NOTES_SCHEMA_VERSION,
            id: String::new(),
            subject: spec.subject,
            subject_kind: spec.subject_kind,
            subject_created: spec.subject_created,
            captured: spec.captured,
            label: spec.label,
            mode: spec.mode,
            host: spec.host,
            digest: String::new(),
            digest_scheme: spec.digest_scheme,
            measure: spec.measure,
            files: listed,
            attachments: spec.attachments,
            recovered: spec.recovered,
        };
        manifest.digest = manifest
            .recorded_digest()
            .ok_or_else(|| "snapshot has no subject file".to_string())?;
        manifest.id = version_id(&manifest.captured, &manifest.digest);
        let version = Self {
            manifest,
            contents: files.into_iter().map(|file| file.bytes).collect(),
        };
        version.validate()?;
        Ok(version)
    }

    pub(crate) fn manifest(&self) -> &NoteManifest {
        &self.manifest
    }

    /// Each listed file with its bytes, in manifest order.
    pub(crate) fn contents(
        &self,
    ) -> impl Iterator<Item = (&ManifestFile, &[u8])> {
        self.manifest
            .files
            .iter()
            .zip(self.contents.iter().map(Vec::as_slice))
    }

    /// Whether the manifest describes exactly these bytes.
    pub(super) fn validate(&self) -> Result<(), String> {
        let manifest = &self.manifest;
        manifest.check_structure()?;
        if manifest.subject_kind == SubjectKind::Unknown
            || manifest.measure.unit == MeasureUnit::Unknown
            || manifest
                .files
                .iter()
                .any(|file| file.role == FileRole::Unknown)
        {
            return Err(
                "snapshot kind, measure, and roles must be known".to_string()
            );
        }
        if self.contents.len() != manifest.files.len() {
            return Err("snapshot files and contents differ".to_string());
        }
        for (file, bytes) in self.contents() {
            if sha256_hex(bytes) != file.sha256
                || bytes.len() as u64 != file.bytes
            {
                return Err(format!(
                    "snapshot file {} does not match its digest",
                    file.path
                ));
            }
        }
        if manifest.recorded_digest().as_deref()
            != Some(manifest.digest.as_str())
        {
            return Err("snapshot digest does not match its files".to_string());
        }
        Ok(())
    }
}
