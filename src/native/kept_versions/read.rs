//! The union reader: legacy prose versions and notes-layout versions as one
//! type, each verified against its manifest and never repaired.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    captured_from_id,
    layout::{
        is_staging, is_version_id, subject_route, Layout, MANIFEST_FILE,
        NOTES_FILES_DIR, PROSE_TEXT_FILE, SUBJECT_SUFFIX,
    },
    manifest::{
        DigestScheme, FileRole, ManifestAttachment, Measure, MeasureUnit,
        NoteManifest, ProseManifest, SnapshotMode, SubjectKind,
    },
    sha256_hex, time_key,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextState {
    Kept,
    Damaged,
    NotKept,
}

/// One kept file of a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeptFile {
    /// The vault path the bytes were kept from.
    pub(crate) path: String,
    /// Where the bytes live, relative to the version folder: `original.md`
    /// in the prose layout, `files/<path>` in the notes layout.
    pub(crate) stored: PathBuf,
    pub(crate) role: FileRole,
    /// The SHA-256 the manifest records, when there is a manifest.
    pub(crate) sha256: Option<String>,
    /// The verified bytes. Absent whenever the version is damaged.
    pub(crate) bytes: Option<Vec<u8>>,
}

/// One version from either layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeptVersion {
    pub(crate) layout: Layout,
    pub(crate) id: String,
    pub(crate) directory: PathBuf,
    /// The subject's vault path as the manifest records it. Without a
    /// manifest, what the folder says: the prose note's stem, or the notes
    /// layout's mirrored route plus `.md`.
    pub(crate) subject: String,
    /// The subject came from the folder because the manifest is unreadable.
    pub(crate) folder_fallback: bool,
    pub(crate) subject_kind: Option<SubjectKind>,
    pub(crate) subject_created: Option<String>,
    pub(crate) captured: String,
    pub(crate) label: Option<String>,
    pub(crate) mode: Option<SnapshotMode>,
    pub(crate) host: Option<String>,
    pub(crate) digest_scheme: Option<DigestScheme>,
    /// The verified version digest. Absent whenever the version is damaged.
    pub(crate) digest: Option<String>,
    pub(crate) measure: Option<Measure>,
    pub(crate) files: Vec<KeptFile>,
    pub(crate) attachments: Vec<ManifestAttachment>,
    pub(crate) recovered: Option<String>,
    /// `kept` or `damaged`; never `not_kept`, which only history derives.
    pub(crate) text: TextState,
    /// Why the version is damaged, for `bob ref doctor`.
    pub(crate) damage: Option<String>,
}

impl KeptVersion {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn file(&self, path: &str) -> Option<&KeptFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// The subject note's verified bytes.
    pub(crate) fn subject_bytes(&self) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|file| file.role == FileRole::Subject)?
            .bytes
            .as_deref()
    }

    fn damaged(&mut self, reason: String) {
        self.text = TextState::Damaged;
        self.digest = None;
        for file in &mut self.files {
            file.bytes = None;
        }
        self.damage.get_or_insert(reason);
    }
}

// History across both layouts is derived by `bob snapshots` (bob-cli-z0.6);
// until then tests are the only caller.

/// Every version in both layouts, in capture order.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn read_all(bob_dir: &Path) -> Result<Vec<KeptVersion>, String> {
    let mut versions = Vec::new();
    for layout in Layout::ALL {
        versions.extend(read_store(bob_dir, layout)?);
    }
    versions.sort_by(order);
    Ok(versions)
}

/// Every version in one layout, in capture order. A folder that can't be
/// verified still reads, as `damaged`, so it stays visible.
pub(crate) fn read_store(
    bob_dir: &Path,
    layout: Layout,
) -> Result<Vec<KeptVersion>, String> {
    let root = bob_dir.join(layout.root());
    let mut versions = match layout {
        Layout::Prose => read_prose_store(&root)?,
        Layout::Notes => read_notes_store(&root)?,
    };
    versions.sort_by(order);
    Ok(versions)
}

fn order(left: &KeptVersion, right: &KeptVersion) -> std::cmp::Ordering {
    time_key(&left.captured)
        .cmp(&time_key(&right.captured))
        .then_with(|| left.id.cmp(&right.id))
}

fn read_prose_store(root: &Path) -> Result<Vec<KeptVersion>, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new())
        }
        Err(error) => {
            return Err(format!(
                "read snapshot store {}: {error}",
                root.display()
            ))
        }
    };
    let mut result = Vec::new();
    for note_entry in entries {
        let note_entry = note_entry
            .map_err(|error| format!("read snapshot store entry: {error}"))?;
        if !note_entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            continue;
        }
        let versions = fs::read_dir(note_entry.path()).map_err(|error| {
            format!(
                "read snapshot directory {}: {error}",
                note_entry.path().display()
            )
        })?;
        for version_entry in versions {
            let version_entry =
                version_entry.map_err(|error| error.to_string())?;
            if !version_entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let name = version_entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".tmp") || name == super::layout::LOCK_FILE {
                continue;
            }
            result.push(read_prose_version(&version_entry.path()));
        }
    }
    Ok(result)
}

/// A legacy prose version: one `original.md` as its subject file. With no
/// readable manifest, the folder's name still proves the text when its
/// digest matches, and the note's stem is all that is known of the subject.
pub(super) fn read_prose_version(directory: &Path) -> KeptVersion {
    let stem = |lossy: bool| {
        directory
            .parent()
            .and_then(Path::file_name)
            .map(|name| {
                if lossy {
                    name.to_string_lossy().into_owned()
                } else {
                    name.to_str().unwrap_or_default().to_string()
                }
            })
            .unwrap_or_default()
    };
    let Some(id) = directory
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_string)
    else {
        // An unreadable name still has a stable visible row.
        let id = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut version =
            prose_version(directory, id.clone(), stem(true), None);
        version.captured = captured_from_id(&id);
        version.damaged("the folder name is not UTF-8".to_string());
        return version;
    };
    let bytes = fs::read(directory.join(PROSE_TEXT_FILE)).ok();
    let manifest = fs::read(directory.join(MANIFEST_FILE))
        .ok()
        .and_then(|raw| serde_json::from_slice::<ProseManifest>(&raw).ok());
    let expected = manifest.as_ref().map(|manifest| manifest.sha256.clone());
    let mut version = match manifest {
        Some(manifest) => {
            let mut version = prose_version(
                directory,
                id.clone(),
                manifest.note,
                Some(manifest.sha256),
            );
            version.folder_fallback = false;
            version.subject_created = manifest.note_created;
            version.captured = manifest.captured;
            version.label = manifest.label;
            version.mode = Some(manifest.mode);
            version.host = Some(manifest.host);
            version.measure = Some(Measure {
                unit: MeasureUnit::Words,
                value: manifest.words as u64,
            });
            version.recovered = manifest.recovered;
            version
        }
        None => {
            let mut version =
                prose_version(directory, id.clone(), stem(false), None);
            version.captured = captured_from_id(&id);
            version
        }
    };
    let actual = bytes.as_deref().map(sha256_hex);
    let path_hash = id.rsplit_once("--").map(|(_, hash)| hash);
    let kept = match (actual.as_deref(), expected.as_deref(), path_hash) {
        (Some(actual), Some(expected), Some(path_hash)) => {
            actual == expected && expected.starts_with(path_hash)
        }
        (Some(actual), None, Some(path_hash)) => actual.starts_with(path_hash),
        _ => false,
    };
    if kept {
        version.digest = actual;
        version.files[0].bytes = bytes;
    } else {
        let reason = match (&bytes, &expected) {
            (None, _) => format!("{PROSE_TEXT_FILE} is missing"),
            (Some(_), Some(_)) => {
                format!("{PROSE_TEXT_FILE} does not match its manifest")
            }
            (Some(_), None) => {
                format!("{PROSE_TEXT_FILE} does not match its folder name")
            }
        };
        version.damaged(reason);
    }
    version
}

fn prose_version(
    directory: &Path,
    id: String,
    subject: String,
    sha256: Option<String>,
) -> KeptVersion {
    KeptVersion {
        layout: Layout::Prose,
        id,
        directory: directory.to_path_buf(),
        files: vec![KeptFile {
            path: subject.clone(),
            stored: PathBuf::from(PROSE_TEXT_FILE),
            role: FileRole::Subject,
            sha256,
            bytes: None,
        }],
        subject,
        folder_fallback: true,
        subject_kind: Some(SubjectKind::Prose),
        subject_created: None,
        captured: String::new(),
        label: None,
        mode: None,
        host: None,
        digest_scheme: Some(DigestScheme::Sha256),
        digest: None,
        measure: None,
        attachments: Vec::new(),
        recovered: None,
        text: TextState::Kept,
        damage: None,
    }
}

/// Walk `.bob/snapshots/`. A folder named `<name>.snap` holds one subject's
/// versions; a child with a version id's shape is a version, one with a
/// staging folder's shape is skipped, and anything else is a deeper route segment (a vault folder
/// whose own name ends in `.snap`, say).
fn read_notes_store(root: &Path) -> Result<Vec<KeptVersion>, String> {
    let mut result = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((directory, route)) = stack.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && directory == root =>
            {
                return Ok(Vec::new())
            }
            Err(error) => {
                return Err(format!(
                    "read snapshot store {}: {error}",
                    directory.display()
                ))
            }
        };
        // `route` mirrors the vault path down to this folder.
        let store_route = route
            .strip_suffix(SUBJECT_SUFFIX)
            .filter(|stem| subject_route(&format!("{stem}.md")).is_ok())
            .map(str::to_string);
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!("read snapshot store entry: {error}")
            })?;
            if !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if store_route.is_some() && is_staging(&name) {
                continue;
            }
            match &store_route {
                Some(subject) if is_version_id(&name) => {
                    result.push(read_notes_version(&entry.path(), subject));
                }
                _ => {
                    let child = if route.is_empty() {
                        name
                    } else {
                        format!("{route}/{name}")
                    };
                    stack.push((entry.path(), child));
                }
            }
        }
    }
    Ok(result)
}

/// A notes-layout version, checked file by file. Any missing file, digest
/// mismatch, or manifest that disagrees with its folder marks the whole
/// version damaged, and then none of its bytes are offered.
pub(super) fn read_notes_version(directory: &Path, route: &str) -> KeptVersion {
    let id = directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut version = KeptVersion {
        layout: Layout::Notes,
        id: id.clone(),
        directory: directory.to_path_buf(),
        subject: format!("{route}.md"),
        folder_fallback: true,
        subject_kind: None,
        subject_created: None,
        captured: captured_from_id(&id),
        label: None,
        mode: None,
        host: None,
        digest_scheme: None,
        digest: None,
        measure: None,
        files: Vec::new(),
        attachments: Vec::new(),
        recovered: None,
        text: TextState::Kept,
        damage: None,
    };
    let raw = match fs::read(directory.join(MANIFEST_FILE)) {
        Ok(raw) => raw,
        Err(_) => {
            version.damaged(format!("{MANIFEST_FILE} is missing"));
            return version;
        }
    };
    let manifest = match serde_json::from_slice::<NoteManifest>(&raw) {
        Ok(manifest) => manifest,
        Err(error) => {
            version.damaged(format!("{MANIFEST_FILE} is unreadable: {error}"));
            return version;
        }
    };
    version.folder_fallback = false;
    version.subject.clone_from(&manifest.subject);
    version.subject_kind = Some(manifest.subject_kind);
    version
        .subject_created
        .clone_from(&manifest.subject_created);
    version.captured.clone_from(&manifest.captured);
    version.label.clone_from(&manifest.label);
    version.mode = Some(manifest.mode);
    version.host = Some(manifest.host.clone());
    version.digest_scheme = Some(manifest.digest_scheme);
    version.measure = Some(manifest.measure);
    version.attachments.clone_from(&manifest.attachments);
    version.recovered.clone_from(&manifest.recovered);

    let mut actual = BTreeMap::new();
    let mut problem = None;
    for file in &manifest.files {
        let stored = Path::new(NOTES_FILES_DIR).join(&file.path);
        let bytes = super::layout::vault_path(&file.path)
            .ok()
            .and_then(|_| fs::read(directory.join(&stored)).ok());
        match &bytes {
            None => {
                problem.get_or_insert(format!(
                    "{} is missing",
                    stored.to_string_lossy()
                ));
            }
            Some(bytes) => {
                let sha = sha256_hex(bytes);
                if sha != file.sha256 || bytes.len() as u64 != file.bytes {
                    problem.get_or_insert(format!(
                        "{} does not match its digest",
                        stored.to_string_lossy()
                    ));
                }
                actual.insert(file.path.clone(), sha);
            }
        }
        version.files.push(KeptFile {
            path: file.path.clone(),
            stored,
            role: file.role,
            sha256: Some(file.sha256.clone()),
            bytes,
        });
    }

    let digest = manifest.digest_of(|file| actual.get(&file.path).cloned());
    let checks = [
        manifest.check_structure().err(),
        (manifest.id != id).then(|| {
            format!(
                "{MANIFEST_FILE} names {} but its folder is {id}",
                manifest.id
            )
        }),
        (subject_route(&manifest.subject).ok() != Some(route)).then(|| {
            format!(
                "{MANIFEST_FILE} subject {} is not this folder's",
                manifest.subject
            )
        }),
        problem,
        (digest.as_deref() != Some(manifest.digest.as_str()))
            .then(|| "the files do not give the recorded digest".to_string()),
    ];
    if let Some(reason) = checks.into_iter().flatten().next() {
        version.damaged(reason);
    } else {
        version.digest = digest;
    }
    version
}
