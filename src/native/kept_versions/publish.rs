//! Write-once publishing: stage, sync, read back, verify, rename.

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use super::{
    layout::subject_route,
    layout::{Layout, MANIFEST_FILE, NOTES_FILES_DIR, PROSE_TEXT_FILE},
    manifest::{NoteManifest, NoteVersion, ProseManifest},
    read::{read_notes_version, read_prose_version, KeptVersion, TextState},
    sha256_hex,
};

/// A published version and whether this call made it. An identical version
/// that already exists is success, not a second copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Published {
    pub(crate) directory: PathBuf,
    pub(crate) created: bool,
}

/// The points a publish passes, so tests can stop it at each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PublishStep {
    Directory,
    Text,
    Manifest,
    Synced,
    Verified,
}

/// Publish one prose version through a sibling `.tmp` directory, verifying
/// the bytes before the atomic rename. Published versions are never
/// replaced. Hold [`super::lock_subject`] across "check the latest version,
/// then publish".
pub(crate) fn publish_prose(
    bob_dir: &Path,
    manifest: &ProseManifest,
    bytes: &[u8],
) -> Result<Published, String> {
    publish_prose_with(bob_dir, manifest, bytes, |_| Ok(()))
}

pub(super) fn publish_prose_with(
    bob_dir: &Path,
    manifest: &ProseManifest,
    bytes: &[u8],
    checkpoint: impl FnMut(PublishStep) -> Result<(), String>,
) -> Result<Published, String> {
    manifest.validate(bytes)?;
    let staging = Staging {
        parent: Layout::Prose.subject_store(bob_dir, &manifest.note)?,
        id: &manifest.id,
        texts: vec![(PathBuf::from(PROSE_TEXT_FILE), bytes)],
        manifest: encode(manifest)?,
    };
    staging.publish(
        |raw, texts| {
            let decoded: ProseManifest = decode(raw)?;
            Ok(decoded == *manifest
                && texts.iter().all(|text| sha256_hex(text) == manifest.sha256))
        },
        |directory| {
            same_content(&read_prose_version(directory), |kept| {
                kept.digest.as_deref() == Some(&manifest.sha256)
                    && kept.subject_bytes() == Some(bytes)
                    && kept.id == manifest.id
                    && kept.subject == manifest.note
            })
        },
        checkpoint,
    )
}

// The notes-layout writer is wired by `bob snapshots keep` (bob-cli-z0.8);
// until then tests are the only caller.

/// Publish one notes-layout version: every source-set file under `files/`
/// plus its schema 2 manifest. Each file is read back and checked against
/// its digest, and the version digest is recomputed by its scheme, before
/// the folder is renamed into place.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn publish_notes(
    bob_dir: &Path,
    version: &NoteVersion,
) -> Result<Published, String> {
    publish_notes_with(bob_dir, version, |_| Ok(()))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn publish_notes_with(
    bob_dir: &Path,
    version: &NoteVersion,
    checkpoint: impl FnMut(PublishStep) -> Result<(), String>,
) -> Result<Published, String> {
    version.validate()?;
    let manifest = version.manifest();
    let staging = Staging {
        parent: Layout::Notes.subject_store(bob_dir, &manifest.subject)?,
        id: &manifest.id,
        texts: version
            .contents()
            .map(|(file, bytes)| {
                (Path::new(NOTES_FILES_DIR).join(&file.path), bytes)
            })
            .collect(),
        manifest: encode(manifest)?,
    };
    staging.publish(
        |raw, texts| {
            let decoded: NoteManifest = decode(raw)?;
            let shas = manifest
                .files
                .iter()
                .zip(texts)
                .map(|(file, text)| (file.path.as_str(), sha256_hex(text)))
                .collect::<std::collections::BTreeMap<_, _>>();
            let files_match = manifest
                .files
                .iter()
                .all(|file| shas.get(file.path.as_str()) == Some(&file.sha256));
            let digest = manifest
                .digest_of(|file| shas.get(file.path.as_str()).cloned());
            Ok(decoded == *manifest
                && files_match
                && digest.as_deref() == Some(manifest.digest.as_str()))
        },
        |directory| {
            let route = subject_route(&manifest.subject)?;
            same_content(&read_notes_version(directory, route), |kept| {
                kept.digest.as_deref() == Some(&manifest.digest)
                    && kept.id == manifest.id
                    && kept.subject == manifest.subject
                    && kept.files.len() == manifest.files.len()
                    && version.contents().all(|(file, bytes)| {
                        kept.file(&file.path).is_some_and(|kept| {
                            kept.bytes.as_deref() == Some(bytes)
                        })
                    })
            })
        },
        checkpoint,
    )
}

/// An existing folder counts as this version only when it reads back as
/// kept with the same content.
fn same_content(
    existing: &KeptVersion,
    matches: impl Fn(&KeptVersion) -> bool,
) -> Result<Published, String> {
    if existing.text == TextState::Kept && matches(existing) {
        Ok(Published {
            directory: existing.directory.clone(),
            created: false,
        })
    } else {
        Err(format!(
            "snapshot {} already exists with different or damaged content",
            existing.id
        ))
    }
}

fn encode(manifest: &impl serde::Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(manifest)
        .map_err(|error| format!("encode snapshot manifest: {error}"))
}

fn decode<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Result<T, String> {
    serde_json::from_slice(raw)
        .map_err(|error| format!("read back snapshot manifest: {error}"))
}

/// One version's files, staged under a subject's store folder.
struct Staging<'a> {
    parent: PathBuf,
    id: &'a str,
    /// Each text file, relative to the version folder, with its bytes.
    texts: Vec<(PathBuf, &'a [u8])>,
    manifest: Vec<u8>,
}

impl Staging<'_> {
    /// Stage, sync, read back, verify, then rename into place. `readback`
    /// decodes the manifest read back and checks it against the texts read
    /// back; `existing` decides whether a folder already published under
    /// this id holds the same content.
    fn publish(
        self,
        readback: impl FnOnce(&[u8], &[Vec<u8>]) -> Result<bool, String>,
        existing: impl FnOnce(&Path) -> Result<Published, String>,
        mut checkpoint: impl FnMut(PublishStep) -> Result<(), String>,
    ) -> Result<Published, String> {
        let parent = &self.parent;
        fs::create_dir_all(parent).map_err(|error| {
            format!("create snapshot store {}: {error}", parent.display())
        })?;
        let final_dir = parent.join(self.id);
        if final_dir.exists() {
            return existing(&final_dir);
        }

        let temp_dir =
            parent.join(format!("{}.{}.tmp", self.id, std::process::id()));
        fs::create_dir(&temp_dir).map_err(|error| {
            format!(
                "create snapshot staging directory {}: {error}",
                temp_dir.display()
            )
        })?;
        checkpoint(PublishStep::Directory)?;

        let mut folders = BTreeSet::new();
        for (relative, bytes) in &self.texts {
            let path = temp_dir.join(relative);
            if let Some(folder) = path.parent().filter(|dir| *dir != temp_dir) {
                fs::create_dir_all(folder).map_err(|error| {
                    format!(
                        "create snapshot staging directory {}: {error}",
                        folder.display()
                    )
                })?;
                folders.extend(
                    folder
                        .ancestors()
                        .take_while(|dir| *dir != temp_dir)
                        .map(Path::to_path_buf),
                );
            }
            write_synced(&path, bytes).map_err(|error| {
                format!("write snapshot text {}: {error}", path.display())
            })?;
        }
        checkpoint(PublishStep::Text)?;

        let manifest_path = temp_dir.join(MANIFEST_FILE);
        write_synced(&manifest_path, &self.manifest).map_err(|error| {
            format!(
                "write snapshot manifest {}: {error}",
                manifest_path.display()
            )
        })?;
        checkpoint(PublishStep::Manifest)?;

        // Deepest folders first, so each entry is durable before its parent.
        let mut folders = folders.into_iter().collect::<Vec<_>>();
        folders.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
        for folder in folders.iter().chain(std::iter::once(&temp_dir)) {
            sync_directory(folder).map_err(|error| {
                format!("sync snapshot staging directory: {error}")
            })?;
        }
        checkpoint(PublishStep::Synced)?;

        let mut texts = Vec::with_capacity(self.texts.len());
        let mut texts_match = true;
        for (relative, bytes) in &self.texts {
            let read = fs::read(temp_dir.join(relative))
                .map_err(|error| format!("read back snapshot text: {error}"))?;
            texts_match &= read == *bytes;
            texts.push(read);
        }
        let raw_manifest = fs::read(&manifest_path)
            .map_err(|error| format!("read back snapshot manifest: {error}"))?;
        if !(readback(&raw_manifest, &texts)?
            && texts_match
            && raw_manifest == self.manifest)
        {
            return Err(
                "snapshot read-back did not match the requested bytes and manifest"
                    .to_string(),
            );
        }
        checkpoint(PublishStep::Verified)?;

        match fs::rename(&temp_dir, &final_dir) {
            Ok(()) => {
                sync_directory(parent).map_err(|error| {
                    format!("sync snapshot store directory: {error}")
                })?;
                Ok(Published {
                    directory: final_dir,
                    created: true,
                })
            }
            Err(_error) if final_dir.exists() => existing(&final_dir),
            Err(error) => Err(format!(
                "publish snapshot {}: {error}",
                final_dir.display()
            )),
        }
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file =
        OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}
