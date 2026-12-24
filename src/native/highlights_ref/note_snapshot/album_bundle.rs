//! Album bundles: the exact files one album edition is assembled from.
//!
//! An album is one snapshot subject. Its album note, every record in its
//! folder, and (on a prose album whose story order applies) its bound story
//! note make one bundle. Track pages are `bob albums sync` output and never
//! belong to it. A live print discovers the bundle from the vault: the album
//! registry, then the record folder. A kept version rebuilds it from its kept
//! files alone ([`kept_album_bundle`]) and never walks the vault, so a record
//! added, edited, or removed after the keep never changes a reprint.
//! Assembly ([`assemble_album_edition`](super::album::assemble_album_edition))
//! is pure over the bundle, so both routes print the same edition under the
//! same `bob-album-edition-v1` digest.
//!
//! The digest covers the album note and its records only. The story note
//! decides whether story order applies, but it stays outside the digest so
//! every existing reading copy still joins its version; a version keeps it
//! beside the records with role `story`.
//!
//! Two display details come from the vault as it is now, on both routes and
//! outside the digest: the parent crumb, and the names and order of the roots
//! an album with a `values: root` field files its records under. A reprint
//! after a project is renamed or moved shows today's heading over the same
//! kept records.
//!
//! An album, its track pages, and its records share one history:
//! [`resolve_subject`] maps a print target to the note that owns it, and
//! [`target_sources`] names the part of a version one target prints.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{
    album::{
        edition_digest, edition_sources, parse_bundle_declaration,
        record_parent_stem, AlbumEdition, AlbumEditionError, AlbumSource,
    },
    album_projection::track_page_routes,
    classify::{
        cached_track_album_link, classify_member_note, ClassifiedNote,
        ContentRole, NoteKind, SourceFile, SourceLoader, SourceRead,
        SourceStore,
    },
    resolve::parse_link_target,
};
use crate::native::{
    albums::{
        confined_album_route,
        grouping::root_field,
        registry::{
            AlbumEntry, AlbumRegistry, DiscoveryHealth, RouteResolution,
        },
        AlbumDeclaration,
    },
    prose,
    records::{
        area::AreaLookup,
        catalog::{list_folder_candidates, IndexedRecord},
        root::RootOutline,
        schema::RecordType,
    },
};

const PLAIN_HINT: &str = "`-M` prints the note as written";

/// One note of an album bundle and the exact bytes assembly reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BundleNote {
    pub(crate) relative_path: PathBuf,
    pub(crate) bytes: Arc<[u8]>,
}

/// One record of an album bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BundleMember {
    pub(crate) note: BundleNote,
    /// The file stem, as the record folder listing names it.
    pub(crate) stem: String,
    /// Listed although its file type could not be inspected. Such a member
    /// stays a structural member and is never reported for its frontmatter.
    /// Only live discovery sets it.
    pub(crate) uninspected: bool,
}

/// Everything one album edition is assembled from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AlbumBundle {
    /// The album's vault-root capture stem (lowercase).
    pub(crate) stem: String,
    pub(crate) album: BundleNote,
    /// Records in folder-listing order.
    pub(crate) members: Vec<BundleMember>,
    /// The bound prose note of an album whose story order applies.
    pub(crate) story: Option<BundleNote>,
    /// The parent crumb's display title. It labels the print, so it is a
    /// lookup and stays live.
    pub(crate) parent_crumb: String,
    /// The vault's roots, for an album that groups its index or walk by a
    /// `root` field. They name and order the headings, so like the crumb
    /// they are a lookup, stay live, and never enter the digest.
    pub(crate) roots: Option<RootOutline>,
}

/// The live roots an album's headings need, or `None` when it has no
/// `root` field and nothing is read.
fn live_roots<L: SourceLoader>(
    store: &SourceStore<L>,
    record_type: &RecordType,
) -> Option<RootOutline> {
    root_field(&record_type.fields)?;
    let lookup = AreaLookup::load(store.vault_root());
    Some(lookup.as_context().roots().clone())
}

fn confined_stem(album_route: &str) -> Result<String, AlbumEditionError> {
    confined_album_route(album_route).ok_or_else(|| {
        AlbumEditionError::refuse(format!(
            "album route {album_route:?} must be a vault-root capture stem"
        ))
    })
}

/// Discover an album's bundle from the live vault: the album registry, one
/// read of the album note, the record folder listing, one read per record,
/// and the bound story note when story order applies.
pub(super) fn discover_album_bundle<L: SourceLoader>(
    store: &mut SourceStore<L>,
    bob_dir: &Path,
    album_route: &str,
) -> Result<AlbumBundle, AlbumEditionError> {
    let stem = confined_stem(album_route)?;
    let entry = registry_entry(bob_dir, &stem)?;

    // One read of the album through the shared store.
    let album_relative = PathBuf::from(entry.declaration.path.clone());
    let (_, album_bytes) = store
        .read_vault_relative(&album_relative, SourceRead::SUBJECT)
        .map_err(|message| {
            AlbumEditionError::new(
                format!("album {stem} could not be read: {message}"),
                Some(PLAIN_HINT.to_owned()),
            )
        })?;
    let album_text = String::from_utf8_lossy(&album_bytes).into_owned();
    if entry
        .contents
        .as_deref()
        .is_some_and(|expected| expected != album_text)
    {
        return Err(AlbumEditionError::refuse(
            "album changed while reading; rerun",
        ));
    }
    let (declaration, record_type) =
        parse_bundle_declaration(&stem, &album_relative, &album_text)?;
    let parent_crumb = parent_display_crumb(store, Some(&entry), &declaration);
    let roots = live_roots(store, &record_type);
    let members = discover_members(store, &stem)?;
    let story = live_story(store, &entry);
    Ok(AlbumBundle {
        stem,
        album: BundleNote {
            relative_path: album_relative,
            bytes: album_bytes,
        },
        members,
        story,
        parent_crumb,
        roots,
    })
}

/// An album's live bundle read without the album registry: the album note
/// at `album_relative`, one listing of its record folder, and one read per
/// record. Live drift compares records and track scopes with it, and must
/// stay cheap enough for a card to ask, so it skips the vault-wide registry
/// walk. It binds no story note and no parent crumb: neither is part of the
/// edition's sources or its track model. Roots only name and order records,
/// so they load only when `grouped` asks for the headings a print shows.
pub(super) fn live_drift_bundle<L: SourceLoader>(
    store: &mut SourceStore<L>,
    album_relative: &Path,
    grouped: bool,
) -> Result<AlbumBundle, AlbumEditionError> {
    let shown = album_relative.to_string_lossy().replace('\\', "/");
    let stem = confined_stem(shown.strip_suffix(".md").unwrap_or(&shown))?;
    let (_, album_bytes) = store
        .read_vault_relative(album_relative, SourceRead::SUBJECT)
        .map_err(|message| {
            AlbumEditionError::new(
                format!("album {stem} could not be read: {message}"),
                Some(PLAIN_HINT.to_owned()),
            )
        })?;
    let members = discover_members(store, &stem)?;
    let roots = if grouped {
        let album_text = String::from_utf8_lossy(&album_bytes);
        let (_, record_type) =
            parse_bundle_declaration(&stem, album_relative, &album_text)?;
        live_roots(store, &record_type)
    } else {
        None
    };
    Ok(AlbumBundle {
        stem,
        album: BundleNote {
            relative_path: album_relative.to_path_buf(),
            bytes: album_bytes,
        },
        members,
        story: None,
        parent_crumb: String::new(),
        roots,
    })
}

/// The registry entry of a valid, usable album, or the refusal that names
/// why the album can't print as an edition.
fn registry_entry(
    bob_dir: &Path,
    stem: &str,
) -> Result<AlbumEntry, AlbumEditionError> {
    let registry = AlbumRegistry::discover_read_only(bob_dir);
    match registry.resolve_route(stem) {
        RouteResolution::AlbumValid { .. } => {}
        RouteResolution::AlbumInvalid {
            paths, findings, ..
        } => {
            let first = findings.first().map_or_else(
                || "album is invalid".to_owned(),
                |finding| finding.message.clone(),
            );
            return Err(AlbumEditionError::new(
                format!("album {stem} is invalid: {first}"),
                Some(format!(
                    "run `bob albums list {stem}` for details, or `-M` to print the note as written (paths: {})",
                    paths.join(", ")
                )),
            ));
        }
        RouteResolution::DiscoveryIncomplete { errors } => {
            let first = errors
                .first()
                .cloned()
                .unwrap_or_else(|| "album discovery is incomplete".to_owned());
            return Err(AlbumEditionError::new(
                format!("album {stem} discovery is incomplete: {first}"),
                Some(format!(
                    "run `bob albums list {stem}` for details, or `-M` to print the note as written"
                )),
            ));
        }
        RouteResolution::Unclaimed { health } => {
            if matches!(health, DiscoveryHealth::Partial(_)) {
                return Err(AlbumEditionError::new(
                    format!("album {stem} discovery is incomplete"),
                    Some(format!(
                        "run `bob albums list {stem}` for details, or `-M` to print the note as written"
                    )),
                ));
            }
            return Err(AlbumEditionError::new(
                format!("{stem} is not an album"),
                Some(PLAIN_HINT.to_owned()),
            ));
        }
    }
    let Some(entry) = registry
        .albums
        .iter()
        .find(|candidate| candidate.declaration.stem.eq_ignore_ascii_case(stem))
        .cloned()
    else {
        return Err(AlbumEditionError::new(
            format!("{stem} is not an album"),
            Some(PLAIN_HINT.to_owned()),
        ));
    };
    if entry.usable_type.is_none() {
        let first = entry.findings.first().map_or_else(
            || "album has no usable record type".to_owned(),
            |finding| finding.message.clone(),
        );
        return Err(AlbumEditionError::new(
            format!("album {stem} is invalid: {first}"),
            Some(format!(
                "run `bob albums list {stem}` for details, or `-M` to print the note as written"
            )),
        ));
    }
    Ok(entry)
}

/// Membership: one shared folder listing, then one store read per record.
fn discover_members<L: SourceLoader>(
    store: &mut SourceStore<L>,
    stem: &str,
) -> Result<Vec<BundleMember>, AlbumEditionError> {
    let listing = list_folder_candidates(store.vault_root(), stem);
    if !listing.present {
        let message = listing
            .unusable_message
            .clone()
            .unwrap_or_else(|| format!("record folder {stem:?} is missing"));
        return Err(AlbumEditionError::new(
            format!("album {stem} folder could not be read: {message}"),
            Some(PLAIN_HINT.to_owned()),
        ));
    }
    if !listing.diagnostics.is_empty() || listing.create_refusal.is_some() {
        let first = listing.diagnostics.first().map_or_else(
            || {
                listing.create_refusal.clone().unwrap_or_else(|| {
                    "record folder could not be read".to_owned()
                })
            },
            |d| d.message.clone(),
        );
        return Err(AlbumEditionError::new(
            format!("album {stem} folder could not be read: {first}"),
            Some(PLAIN_HINT.to_owned()),
        ));
    }

    let member_read = SourceRead::Content(ContentRole::Member);
    let mut members = Vec::new();
    for candidate in &listing.candidates {
        let relative = candidate.relative_path.clone();
        let bytes = match store.read_vault_relative(&relative, member_read) {
            Ok((_, bytes)) => bytes,
            Err(_) => {
                // One re-list covers a rename race.
                let relisted = list_folder_candidates(store.vault_root(), stem);
                let still_listed = relisted
                    .candidates
                    .iter()
                    .any(|item| item.relative_path == relative);
                if !still_listed {
                    return Err(AlbumEditionError::refuse(format!(
                        "album {stem} changed while reading; rerun"
                    )));
                }
                match store.read_vault_relative(&relative, member_read) {
                    Ok((_, bytes)) => bytes,
                    Err(message) => {
                        return Err(AlbumEditionError::new(
                            format!(
                                "album {stem} member {} could not be read: {message}",
                                relative.display()
                            ),
                            Some(PLAIN_HINT.to_owned()),
                        ));
                    }
                }
            }
        };
        members.push(BundleMember {
            note: BundleNote {
                relative_path: relative,
                bytes,
            },
            stem: candidate.stem.clone(),
            uninspected: false,
        });
    }
    // Members the folder listing could not inspect stay visible as
    // structural members.
    for IndexedRecord {
        relative_path,
        stem: member_stem,
        ..
    } in listing.unreadable
    {
        let Ok((_, bytes)) =
            store.read_vault_relative(&relative_path, member_read)
        else {
            return Err(AlbumEditionError::new(
                format!(
                    "album {stem} member {} could not be read",
                    relative_path.display()
                ),
                Some(PLAIN_HINT.to_owned()),
            ));
        };
        members.push(BundleMember {
            note: BundleNote {
                relative_path,
                bytes,
            },
            stem: member_stem,
            uninspected: true,
        });
    }
    Ok(members)
}

/// The bound prose note of an album whose story order applies, read for
/// content. The registry decides readiness; a note that stopped being prose
/// since discovery holds story order, exactly as a kept version would.
fn live_story<L: SourceLoader>(
    store: &mut SourceStore<L>,
    entry: &AlbumEntry,
) -> Option<BundleNote> {
    if !entry.prose_ready() {
        return None;
    }
    let relative = entry.prose.as_ref()?.note.clone()?;
    let (_, bytes) = store
        .read_vault_relative(&relative, SourceRead::Lookup)
        .ok()?;
    if !prose::is_prose_note(&relative, &String::from_utf8_lossy(&bytes)) {
        return None;
    }
    let (_, bytes) = store
        .read_vault_relative(&relative, SourceRead::Content(ContentRole::Story))
        .ok()?;
    Some(BundleNote {
        relative_path: relative,
        bytes,
    })
}

/// Rebuild an album's bundle from a kept-universe store's kept files only:
/// the album note, each kept record of its folder, and the kept story note.
/// Nothing outside the kept set is ever listed or read for content.
pub(super) fn kept_album_bundle<L: SourceLoader>(
    store: &mut SourceStore<L>,
    album_route: &str,
) -> Result<AlbumBundle, AlbumEditionError> {
    let stem = confined_stem(album_route)?;
    let roles = store.kept_roles().cloned().unwrap_or_default();
    let Some(album_path) = roles
        .keys()
        .find(|path| {
            !path.contains('/') && route_of(path).eq_ignore_ascii_case(&stem)
        })
        .cloned()
    else {
        return Err(AlbumEditionError::new(
            format!("album {stem} is not part of this kept version"),
            Some(PLAIN_HINT.to_owned()),
        ));
    };
    let album_relative = PathBuf::from(album_path);
    let (_, album_bytes) = store
        .read_vault_relative(&album_relative, SourceRead::SUBJECT)
        .map_err(|message| {
            AlbumEditionError::new(
                format!("album {stem} could not be read: {message}"),
                Some(PLAIN_HINT.to_owned()),
            )
        })?;
    let (declaration, record_type) = parse_bundle_declaration(
        &stem,
        &album_relative,
        &String::from_utf8_lossy(&album_bytes),
    )?;
    let parent_crumb = parent_display_crumb(store, None, &declaration);
    let roots = live_roots(store, &record_type);

    let mut members = Vec::new();
    let mut story = None;
    for (path, role) in &roles {
        let relative = PathBuf::from(path);
        match role {
            ContentRole::Member => {
                let Some(member_stem) = member_file_stem(&stem, path) else {
                    continue;
                };
                let (_, bytes) = store
                    .read_vault_relative(&relative, SourceRead::Content(*role))
                    .map_err(|message| {
                        AlbumEditionError::new(
                            format!(
                                "album {stem} member {path} could not be read: {message}"
                            ),
                            Some(PLAIN_HINT.to_owned()),
                        )
                    })?;
                members.push(BundleMember {
                    note: BundleNote {
                        relative_path: relative,
                        bytes,
                    },
                    stem: member_stem.to_owned(),
                    uninspected: false,
                });
            }
            ContentRole::Story => {
                let Ok((_, bytes)) = store
                    .read_vault_relative(&relative, SourceRead::Content(*role))
                else {
                    continue;
                };
                if prose::is_prose_note(
                    &relative,
                    &String::from_utf8_lossy(&bytes),
                ) {
                    story = Some(BundleNote {
                        relative_path: relative,
                        bytes,
                    });
                }
            }
            ContentRole::Subject | ContentRole::Embed => {}
        }
    }
    Ok(AlbumBundle {
        stem,
        album: BundleNote {
            relative_path: album_relative,
            bytes: album_bytes,
        },
        members,
        story,
        parent_crumb,
        roots,
    })
}

/// A vault-relative path without its Markdown suffix.
fn route_of(path: &str) -> &str {
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(path)
}

/// The record stem of `path` when it is a Markdown file directly inside the
/// album's record folder, which is what makes a note one of its records.
fn member_file_stem<'a>(stem: &str, path: &'a str) -> Option<&'a str> {
    let (folder, file) = path.split_once('/')?;
    if !folder.eq_ignore_ascii_case(stem) || file.contains('/') {
        return None;
    }
    let (file_stem, extension) = file.rsplit_once('.')?;
    (extension.eq_ignore_ascii_case("md") && !file_stem.is_empty())
        .then_some(file_stem)
}

/// The `bob-album-edition-v1` digest of an album-family source set: the
/// album (the one `subject` file) and every `member`, computed exactly as
/// assembly computes it. `None` when the set holds no single root-level
/// album. Story and embed files never enter the digest.
pub(crate) fn album_family_digest(files: &[SourceFile]) -> Option<String> {
    let mut subjects = files
        .iter()
        .filter(|file| file.role == ContentRole::Subject);
    let album = subjects.next()?;
    if subjects.next().is_some() || album.path.contains('/') {
        return None;
    }
    let stem = confined_album_route(route_of(&album.path))?;
    let members = files
        .iter()
        .filter(|file| file.role == ContentRole::Member)
        .map(|file| (PathBuf::from(&file.path), file.sha256.clone()))
        .collect::<BTreeMap<_, _>>();
    Some(edition_digest(&edition_sources(
        &stem,
        &album.sha256,
        &members,
    )))
}

/// Which note owns a print's history, and which page the print targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotSubject {
    /// The note whose versions a print joins: the album for an album, a
    /// track page, or a record, and otherwise the note itself.
    pub subject: ClassifiedNote,
    /// The page the print targets.
    pub target: ClassifiedNote,
}

impl SnapshotSubject {
    /// The subject is an album, versioned under the album edition digest.
    pub(crate) fn is_album_family(&self) -> bool {
        self.subject.kind == NoteKind::Album
    }
}

/// Resolve a print target to its subject: Track → (album, track page),
/// Record → (album, record), Album → (album, album), and anything else →
/// (note, note). A record whose parent album does not resolve, or that does
/// not live in that album's record folder, owns its own history, as it
/// prints as an ordinary note. Every read here is a lookup.
pub(crate) fn resolve_subject<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
) -> SnapshotSubject {
    let album = match note.kind {
        NoteKind::Album => Some(note.clone()),
        NoteKind::Track => linked_album(store, note, cached_track_album_link),
        NoteKind::Record => linked_album(store, note, record_parent_stem)
            .filter(|album| {
                member_file_stem(
                    &album.identity.route.to_ascii_lowercase(),
                    &note.identity.vault_relative_path,
                )
                .is_some()
            }),
        _ => None,
    };
    SnapshotSubject {
        subject: album.unwrap_or_else(|| note.clone()),
        target: note.clone(),
    }
}

/// The root-level album a note's frontmatter link (`link_of`) resolves to.
fn linked_album<L: SourceLoader>(
    store: &mut SourceStore<L>,
    note: &ClassifiedNote,
    link_of: impl FnOnce(&str) -> Option<String>,
) -> Option<ClassifiedNote> {
    let bytes = store
        .read_canonical(&note.canonical_path, SourceRead::Lookup)
        .ok()?;
    let link = link_of(&String::from_utf8_lossy(&bytes))?;
    let resolved = store
        .vault_notes()
        .resolve_note(
            Path::new(&note.identity.vault_relative_path),
            &parse_link_target(&link),
        )
        .ok()?;
    let relative = resolved.vault_relative_path.to_string_lossy();
    if relative.contains(['/', '\\']) {
        return None;
    }
    let display = relative.replace('\\', "/");
    let album =
        classify_member_note(store, &resolved.canonical_path, &display).ok()?;
    (album.kind == NoteKind::Album).then_some(album)
}

/// The content set one print target reads from an album version: the album
/// note plus the records in the target's scope, from the edition's own track
/// model. The album prints every record, a track page its own records and
/// its subtracks', and a record only itself. `target` is the page's
/// vault-relative path; `None` when it is not a print target of `edition`.
///
/// Track and record surfaces compare these per-file digests between versions
/// to say "unchanged since", never the album-wide digest alone.
pub(crate) fn target_sources(
    edition: &AlbumEdition,
    target: &str,
) -> Option<Vec<AlbumSource>> {
    let target = target.replace('\\', "/");
    let (album, members) = edition.sources.split_first()?;
    let routes: Vec<String> = if !target.contains('/')
        && route_of(&target).eq_ignore_ascii_case(&edition.album_stem)
    {
        return Some(edition.sources.clone());
    } else if let Some(member) = edition.members.iter().find(|member| {
        member.relative_path.to_string_lossy().replace('\\', "/") == target
    }) {
        vec![member.route.clone()]
    } else {
        track_page_routes(edition, &target)?
    };
    let wanted = routes
        .iter()
        .map(|route| route.to_lowercase())
        .collect::<HashSet<_>>();
    Some(
        std::iter::once(album.clone())
            .chain(
                members
                    .iter()
                    .filter(|source| {
                        wanted.contains(&source.route.to_lowercase())
                    })
                    .cloned(),
            )
            .collect(),
    )
}

/// The stem of the album's parent crumb: the registry's breadcrumb when live
/// discovery has one, otherwise the album's `parent:` link, otherwise its
/// owner.
fn parent_stem(
    entry: Option<&AlbumEntry>,
    declaration: &AlbumDeclaration,
) -> String {
    if let Some(entry) = entry
        && entry.breadcrumb.len() >= 2
    {
        return entry.breadcrumb[entry.breadcrumb.len() - 2].clone();
    }
    if let Some(raw) = declaration.parent.as_deref() {
        let trimmed = raw.trim().trim_matches('"');
        let inner = trimmed
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
            .unwrap_or(trimmed);
        let (target, _) = inner.split_once('|').unwrap_or((inner, ""));
        let base = target.split('/').next_back().unwrap_or(target);
        let base = base.split('#').next().unwrap_or(base);
        if !base.trim().is_empty() {
            return base.trim().to_owned();
        }
    }
    entry
        .and_then(|entry| entry.owner.clone())
        .unwrap_or_default()
}

/// The parent crumb's display title. When the crumb is an area or project,
/// use that note's title by the rule area and project snapshots already use
/// (frontmatter `title`, then first H1, then humanized stem).
fn parent_display_crumb<L: SourceLoader>(
    store: &mut SourceStore<L>,
    entry: Option<&AlbumEntry>,
    declaration: &AlbumDeclaration,
) -> String {
    let stem = parent_stem(entry, declaration);
    if stem.trim().is_empty() {
        return stem;
    }
    let relative = PathBuf::from(format!(
        "{}.md",
        stem.trim().trim_matches(|ch| ch == '[' || ch == ']')
    ));
    let Ok((_, bytes)) =
        store.read_vault_relative(&relative, SourceRead::Lookup)
    else {
        return humanized_parent_title(&stem);
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if let Some(title) = parent_frontmatter_title(&text)
        && !title.trim().is_empty()
    {
        return title;
    }
    if let Some(heading) = parent_first_h1(&text) {
        return heading;
    }
    humanized_parent_title(&stem)
}

fn humanized_parent_title(stem: &str) -> String {
    let base = stem
        .rsplit('/')
        .next()
        .unwrap_or(stem)
        .split('#')
        .next()
        .unwrap_or(stem);
    crate::native::ref_library::migrate_zorg::titleize_id(base.trim())
}

fn parent_frontmatter_title(text: &str) -> Option<String> {
    use crate::native::projects::{frontmatter_value, parse_frontmatter};
    let frontmatter = parse_frontmatter(text)?;
    let raw = frontmatter_value(&frontmatter, "title")?;
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

fn parent_first_h1(text: &str) -> Option<String> {
    use crate::native::albums::projection::frontmatter_line_count;
    let lines: Vec<&str> = text.lines().collect();
    let skip = frontmatter_line_count(&lines);
    let mut in_fence: Option<crate::native::markdown::MarkdownFence> = None;
    for line in lines.iter().skip(skip) {
        if let Some(marker) = in_fence {
            if crate::native::markdown::closes_fence(line, marker) {
                in_fence = None;
            }
            continue;
        }
        if let Some(marker) = crate::native::markdown::fence_marker(line) {
            in_fence = Some(marker);
            continue;
        }
        if let Some(title) = line.trim_start().strip_prefix("# ") {
            let title = title.trim();
            if !title.is_empty() {
                return Some(title.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;

    use chrono::NaiveDate;

    use super::*;
    use crate::native::highlights_ref::note_snapshot::{
        album::{load_album_edition, load_album_edition_from_bundle},
        album_projection::tests::{
            nested_track_files, record, story_files, story_track_pages,
            synthetic_files, track_page,
        },
        obsidian::SnapshotSettings,
        plan::plan_projection,
        source_set::{
            capture_source_set, verify_album_rendered_from,
            verify_rendered_from, DigestScheme, RenderedFromError, SourceSet,
        },
    };

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 12, 3) {
        Some(date) => date,
        None => panic!("snapshot date"),
    };

    struct Vault {
        _directory: tempfile::TempDir,
        root: PathBuf,
    }

    impl Vault {
        fn new(files: &[(String, String)]) -> Self {
            let directory = tempfile::tempdir().expect("temp vault");
            let root = directory.path().join("vault");
            for (relative, text) in files {
                let path = root.join(relative);
                fs::create_dir_all(path.parent().expect("parent"))
                    .expect("create parent");
                fs::write(&path, text).expect("write fixture");
            }
            let root = root.canonicalize().expect("canonical vault");
            Self {
                _directory: directory,
                root,
            }
        }

        fn write(&self, relative: &str, text: &str) {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().expect("parent"))
                .expect("create parent");
            fs::write(path, text).expect("write note");
        }

        fn edit(&self, relative: &str, from: &str, to: &str) {
            let path = self.root.join(relative);
            let text = fs::read_to_string(&path).expect("read note");
            assert!(text.contains(from), "{relative} has no {from:?}");
            fs::write(path, text.replacen(from, to, 1)).expect("edit note");
        }

        fn capture(&self, target: &str) -> SourceSet {
            capture_source_set(&self.root, Path::new(target)).expect("capture")
        }

        /// Print `target` from the live vault, as `bob ref create` does.
        fn print_live(&self, target: &str) -> (String, String) {
            let mut store = SourceStore::open(&self.root).expect("store");
            print(&mut store, &self.root, target)
        }

        /// Print `target` from a kept version and run the album post-render
        /// check against the version digest.
        fn print_kept(
            &self,
            set: &SourceSet,
            target: &str,
        ) -> (String, String, Result<(), RenderedFromError>) {
            let mut store =
                SourceStore::from_kept(&self.root, &set.files).expect("kept");
            let (markdown, digest) = print(&mut store, &self.root, target);
            let verified =
                verify_album_rendered_from(&set.files, &set.digest, &store);
            (markdown, digest, verified)
        }

        fn kept_edition(&self, set: &SourceSet) -> AlbumEdition {
            let mut store =
                SourceStore::from_kept(&self.root, &set.files).expect("kept");
            load_album_edition_from_bundle(
                &mut store,
                &set.note.identity.route,
                DATE,
                false,
                false,
            )
            .expect("kept edition")
        }
    }

    /// Project `target` the way a default `bob ref create` does: the
    /// projected Markdown (vault name normalized) and its source digest.
    fn print<L: SourceLoader>(
        store: &mut SourceStore<L>,
        root: &Path,
        target: &str,
    ) -> (String, String) {
        let note = classify_member_note(store, &root.join(target), target)
            .expect("classify target");
        let settings = SnapshotSettings::read(root);
        let plan = plan_projection(
            store,
            note,
            &settings,
            DATE,
            None,
            false,
            false,
            &[],
            false,
        )
        .expect("project target");
        let vault = format!(
            "vault={}",
            super::super::resolve::percent_encode(store.vault_name())
        );
        (
            plan.projected_markdown.replace(&vault, "vault=VAULT"),
            plan.source_digest,
        )
    }

    fn paths_with_role(set: &SourceSet, role: ContentRole) -> Vec<&str> {
        set.files
            .iter()
            .filter(|file| file.role == role)
            .map(|file| file.path.as_str())
            .collect()
    }

    fn story_vault() -> Vault {
        let mut files = story_files(true);
        files.extend(story_track_pages());
        Vault::new(&files)
    }

    const MEMORY: &str = "z/tracks/section/parts/memory.md";

    #[test]
    fn live_and_kept_prints_match_for_every_album_family_target() {
        let cases = [
            (synthetic_files(), vec!["eat.md", "eat/r1.md", "eat/r2.md"]),
            (
                nested_track_files(),
                vec![
                    "eat.md",
                    "eat/tracks/section/what.md",
                    "eat/tracks/section/what/macros/inner.md",
                ],
            ),
            (
                {
                    let mut files = story_files(true);
                    files.extend(story_track_pages());
                    files
                },
                vec!["z.md", MEMORY, "z/tracks/section/what.md", "z/hot.md"],
            ),
            (story_files(false), vec!["z.md", "z/hot.md"]),
        ];
        for (files, targets) in cases {
            let vault = Vault::new(&files);
            for target in targets {
                let set = vault.capture(target);
                assert_eq!(set.scheme, DigestScheme::AlbumEdition, "{target}");
                assert_eq!(set.target.identity.vault_relative_path, target);
                let (live, live_digest) = vault.print_live(target);
                let (kept, kept_digest, verified) =
                    vault.print_kept(&set, target);
                assert_eq!(kept, live, "{target}");
                assert_eq!(kept_digest, live_digest, "{target}");
                assert_eq!(set.digest, live_digest, "{target}");
                assert_eq!(verified, Ok(()), "{target}");
                assert!(
                    set.files
                        .iter()
                        .all(|file| !file.path.contains("/tracks/")),
                    "{target}: track pages are never kept"
                );
            }
        }
    }

    #[test]
    fn the_album_is_the_one_subject_of_its_tracks_and_records() {
        let vault = Vault::new(&nested_track_files());
        let album = vault.capture("eat.md");
        assert_eq!(album.note.identity.vault_relative_path, "eat.md");
        assert_eq!(paths_with_role(&album, ContentRole::Subject), ["eat.md"]);
        assert_eq!(
            paths_with_role(&album, ContentRole::Member),
            [
                "eat/r1.md",
                "eat/r2.md",
                "eat/r3.md",
                "eat/r4.md",
                "eat/r5.md",
                "eat/r6.md"
            ]
        );
        assert_eq!(
            album_family_digest(&album.files),
            Some(album.digest.clone())
        );
        for target in [
            "eat/r4.md",
            "eat/tracks/section/what.md",
            "eat/tracks/section/what/macros/inner.md",
        ] {
            let set = vault.capture(target);
            assert_eq!(set.note, album.note, "{target}");
            assert_eq!(set.files, album.files, "{target}");
            assert_eq!(set.digest, album.digest, "{target}");
        }
    }

    #[test]
    fn a_record_added_after_the_keep_never_prints() {
        let vault = Vault::new(&synthetic_files());
        let set = vault.capture("eat.md");
        vault.write(
            "eat/r9.md",
            &record("Added Later", "memory", Some("seed"), "", "Late body.\n"),
        );
        let (live, live_digest) = vault.print_live("eat.md");
        assert!(live.contains("Added Later"), "{live}");

        let (kept, kept_digest, verified) = vault.print_kept(&set, "eat.md");
        assert!(!kept.contains("Added Later"), "{kept}");
        assert_eq!(kept_digest, set.digest);
        assert_ne!(kept_digest, live_digest);
        assert_eq!(verified, Ok(()));
        assert_eq!(vault.kept_edition(&set).members.len(), 6);
    }

    #[test]
    fn edited_and_deleted_records_print_their_kept_bytes() {
        let vault = Vault::new(&nested_track_files());
        let inner = "eat/tracks/section/what/macros/inner.md";
        let (before, _) = vault.print_live(inner);
        let (album_before, _) = vault.print_live("eat.md");
        let set = vault.capture(inner);
        vault.edit("eat/r4.md", "Inner Card", "Renamed Card");
        fs::remove_file(vault.root.join("eat/r1.md")).expect("delete record");

        let (kept, digest, verified) = vault.print_kept(&set, inner);
        assert_eq!(kept, before);
        assert_eq!(digest, set.digest);
        assert_eq!(verified, Ok(()));

        // The album prints from its kept bytes after the live note is gone.
        // Its track pages then stop classifying as tracks: that is a live
        // lookup, like every link label.
        fs::remove_file(vault.root.join("eat.md")).expect("delete album");
        let (kept, _, verified) = vault.print_kept(&set, "eat.md");
        assert_eq!(kept, album_before);
        assert_eq!(verified, Ok(()));
    }

    #[test]
    fn a_rewritten_track_page_never_changes_the_kept_set() {
        let vault = Vault::new(&nested_track_files());
        let page = "eat/tracks/section/what.md";
        let first = vault.capture(page);
        vault.write(
            page,
            &track_page("section", "what", "Rewritten by bob albums sync."),
        );
        let second = vault.capture(page);
        assert_eq!(second.files, first.files);
        assert_eq!(second.digest, first.digest);
        let (kept, _, verified) = vault.print_kept(&first, page);
        assert!(!kept.contains("Rewritten"), "{kept}");
        assert_eq!(verified, Ok(()));
    }

    #[test]
    fn a_sibling_edit_leaves_the_target_content_set_unchanged() {
        let vault = story_vault();
        let v1 = vault.capture(MEMORY);
        vault.edit("z/idea.md", "status: seed", "status: to_write");
        let v2 = vault.capture(MEMORY);
        assert_ne!(v2.digest, v1.digest, "a sibling edit is a new version");

        let (e1, e2) = (vault.kept_edition(&v1), vault.kept_edition(&v2));
        let memory = target_sources(&e1, MEMORY).expect("memory scope");
        assert_eq!(target_sources(&e2, MEMORY), Some(memory.clone()));
        assert_ne!(target_sources(&e1, "z.md"), target_sources(&e2, "z.md"));
        assert_ne!(
            target_sources(&e1, "z/idea.md"),
            target_sources(&e2, "z/idea.md")
        );

        vault.edit("z/hot.md", "Caches hide latency.", "Caches hide cost.");
        let e3 = vault.kept_edition(&vault.capture(MEMORY));
        assert_ne!(target_sources(&e3, MEMORY), Some(memory));
    }

    #[test]
    fn target_sources_follow_the_track_model() {
        let vault = Vault::new(&nested_track_files());
        let edition = vault.kept_edition(&vault.capture("eat.md"));
        let routes = |target: &str| {
            target_sources(&edition, target).map(|sources| {
                sources
                    .into_iter()
                    .map(|source| source.route)
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(routes("eat.md").map(|routes| routes.len()), Some(7));
        assert_eq!(
            routes("eat/r3.md"),
            Some(vec!["eat".into(), "eat/r3".into()])
        );
        // The parent track prints its own records, then its subtracks'.
        assert_eq!(
            routes("eat/tracks/section/what.md"),
            Some(vec![
                "eat".into(),
                "eat/r1".into(),
                "eat/r2".into(),
                "eat/r3".into(),
                "eat/r4".into(),
                "eat/r6".into(),
            ])
        );
        assert_eq!(
            routes("eat/tracks/section/what/macros/inner.md"),
            Some(vec!["eat".into(), "eat/r4".into()])
        );
        assert_eq!(routes("eat/tracks/section/nowhere.md"), None);
        assert_eq!(routes("Area.md"), None);
    }

    #[test]
    fn a_bound_story_note_is_kept_beside_the_records_but_never_digested() {
        let vault = story_vault();
        let v1 = vault.capture("z.md");
        assert_eq!(paths_with_role(&v1, ContentRole::Story), ["post.md"]);
        assert_eq!(album_family_digest(&v1.files), Some(v1.digest.clone()));

        vault.edit("post.md", "It started small.", "It started smaller.");
        let v2 = vault.capture("z.md");
        assert_eq!(
            v2.digest, v1.digest,
            "the story note is outside the digest"
        );
        assert_ne!(v2.files, v1.files, "but a version keeps its bytes");

        // Without the story note a kept print loses story order, so the
        // bundle can't print the bound edition from the records alone.
        let (bound, _, _) = vault.print_kept(&v1, "z.md");
        let records_only = v1
            .files
            .iter()
            .filter(|file| file.role != ContentRole::Story)
            .cloned()
            .collect::<Vec<_>>();
        let mut store =
            SourceStore::from_kept(&vault.root, &records_only).expect("kept");
        let (unbound, _) = print(&mut store, &vault.root, "z.md");
        assert_ne!(unbound, bound);

        let unbound_vault = Vault::new(&story_files(false));
        let unbound_set = unbound_vault.capture("z.md");
        assert!(paths_with_role(&unbound_set, ContentRole::Story).is_empty());
    }

    /// A root album filed by its `root` field, with a record under an area, a
    /// project, and a deleted note.
    fn root_field_vault() -> Vault {
        let note = |path: &str, frontmatter: &str, title: &str| {
            (
                path.to_owned(),
                format!("---\n{frontmatter}\n---\n\n# {title}\n"),
            )
        };
        let topic = |stem: &str, title: &str, root: &str| {
            note(
                &format!("topics/{stem}.md"),
                &format!(
                    "parent: \"[[topics]]\"\ntype: \"[[record]]\"\ntitle: {title}\nroot: \"[[{root}]]\"\ncreated: 2026-12-01"
                ),
                title,
            )
        };
        Vault::new(&[
            note("root.md", "title: Root", "Root"),
            note("dev.md", "type: [[area]]\nparent: \"[[root]]\"", "Dev"),
            note("gtd.md", "type: [[area]]\nparent: \"[[root]]\"", "GTD"),
            note("bob.md", "type: [[project]]\nparent: \"[[dev]]\"", "Bob"),
            note(
                "topics.md",
                "type: [[album]]\nparent: \"[[root]]\"\nsummary: Things to look into.\nrecord:\n  noun: topic\n  fields:\n    root:\n      required: true\n      values: root",
                "Topics",
            ),
            topic("a", "Apple", "deleted"),
            topic("b", "Banana", "gtd"),
            topic("c", "Cherry", "bob"),
            topic("d", "Date", "dev"),
        ])
    }

    #[test]
    fn a_root_field_edition_groups_by_the_roots_the_vault_has_now() {
        let vault = root_field_vault();
        let set = vault.capture("topics.md");
        let shape = |edition: &AlbumEdition| {
            let stems: Vec<&str> =
                edition.members.iter().map(|m| m.stem.as_str()).collect();
            (edition.tally.clone(), stems.join(" "))
        };
        let live = |vault: &Vault| {
            let mut store = SourceStore::open(&vault.root).expect("store");
            load_album_edition(
                &mut store,
                &vault.root,
                "topics",
                DATE,
                false,
                false,
            )
            .expect("live edition")
        };
        let expected = (
            "4 topics · 1 dev · 1 bob · 1 GTD · ⚠️ 1 needs a root".to_owned(),
            "d c b a".to_owned(),
        );
        assert_eq!(shape(&live(&vault)), expected);
        assert_eq!(shape(&vault.kept_edition(&set)), expected);
        let (markdown, digest) = vault.print_live("topics.md");
        let (kept, kept_digest, verified) = vault.print_kept(&set, "topics.md");
        assert_eq!((&kept, &kept_digest), (&markdown, &digest));
        verified.expect("the kept print joins its version");

        // Moving the project reorders a reprint without a new version.
        vault.edit("bob.md", "[[dev]]", "[[gtd]]");
        let moved = vault.kept_edition(&set);
        assert_eq!(
            shape(&moved),
            (
                "4 topics · 1 dev · 1 GTD · 1 bob · ⚠️ 1 needs a root"
                    .to_owned(),
                "d b c a".to_owned(),
            )
        );
        assert_eq!(shape(&moved), shape(&live(&vault)));
        assert_eq!(vault.capture("topics.md").digest, set.digest);
        let (_, digest, verified) = vault.print_kept(&set, "topics.md");
        assert_eq!(digest, kept_digest);
        verified.expect("still the same version");
    }

    #[test]
    fn record_embeds_are_kept_and_may_go_unread_by_a_narrower_target() {
        let mut files = nested_track_files();
        files.push(("aside.md".into(), "# Aside\n\nKept aside text.\n".into()));
        files
            .iter_mut()
            .find(|(path, _)| path == "eat/r5.md")
            .expect("box card")
            .1
            .push_str("![[aside]]\n");
        let vault = Vault::new(&files);
        let set = vault.capture("eat/tracks/section/what/macros/inner.md");
        assert_eq!(paths_with_role(&set, ContentRole::Embed), ["aside.md"]);
        vault.write("aside.md", "# Aside\n\nEdited aside text.\n");

        let (album, _, verified) = vault.print_kept(&set, "eat.md");
        assert!(album.contains("Kept aside text"), "{album}");
        assert!(!album.contains("Edited aside text"), "{album}");
        assert_eq!(verified, Ok(()));

        // The inner track never prints the Box Card, so its embed is unread:
        // fine for an album version, a mismatch under the single-note rule.
        let inner = "eat/tracks/section/what/macros/inner.md";
        let mut store =
            SourceStore::from_kept(&vault.root, &set.files).expect("kept");
        print(&mut store, &vault.root, inner);
        assert_eq!(
            verify_album_rendered_from(&set.files, &set.digest, &store),
            Ok(())
        );
        assert_eq!(
            verify_rendered_from(&set.files, &store),
            Err(RenderedFromError::SourceMismatch {
                unread: vec!["aside.md".into()],
                changed: Vec::new(),
                unexpected: Vec::new(),
            })
        );
    }

    #[test]
    fn an_album_capture_walks_the_vault_once() {
        // Every record embeds a note by bare name, so each one needs the
        // vault's basename index.
        let mut files = synthetic_files();
        let mut records = 0;
        for (path, text) in &mut files {
            if path.starts_with("eat/r") {
                text.push_str("\n![[aside]]\n");
                records += 1;
            }
        }
        assert!(records > 2, "{records} records");
        files.push(("notes/aside.md".into(), "# Aside\n\nShared.\n".into()));
        let vault = Vault::new(&files);

        let builds =
            crate::native::vault_links::test_resolver_index_build_count;
        let before = builds(&vault.root);
        let set = vault.capture("eat.md");
        assert_eq!(
            paths_with_role(&set, ContentRole::Embed),
            ["notes/aside.md"]
        );
        assert_eq!(builds(&vault.root) - before, 1);
    }

    #[test]
    fn the_album_check_refuses_a_digest_or_member_the_print_did_not_read() {
        let vault = Vault::new(&synthetic_files());
        let set = vault.capture("eat.md");
        let mut store =
            SourceStore::from_kept(&vault.root, &set.files).expect("kept");
        print(&mut store, &vault.root, "eat.md");
        let wrong = "0".repeat(64);
        assert_eq!(
            verify_album_rendered_from(&set.files, &wrong, &store),
            Err(RenderedFromError::DigestMismatch {
                expected: wrong.clone(),
                printed: set.digest.clone(),
            })
        );

        let mut stray = set.files.clone();
        stray.push(SourceFile::new(
            "eat/stray.md",
            ContentRole::Member,
            b"---\ntitle: Stray\n---\n".to_vec(),
        ));
        let error = verify_album_rendered_from(&stray, &set.digest, &store)
            .expect_err("an unread member is a mismatch");
        assert_eq!(error.code(), "source-mismatch");
    }

    #[test]
    fn a_kept_store_without_the_album_refuses_to_assemble_it() {
        let vault = Vault::new(&synthetic_files());
        let set = vault.capture("eat.md");
        let members = set
            .files
            .iter()
            .filter(|file| file.role == ContentRole::Member)
            .cloned()
            .collect::<Vec<_>>();
        let mut store =
            SourceStore::from_kept(&vault.root, &members).expect("kept");
        let error = load_album_edition(
            &mut store,
            &vault.root,
            "eat",
            DATE,
            false,
            false,
        )
        .expect_err("the album was never kept");
        assert_eq!(error.message, "album eat is not part of this kept version");
    }

    #[test]
    fn subjects_resolve_to_the_album_or_the_note_itself() {
        let mut files = nested_track_files();
        files.push((
            "loose/r1.md".into(),
            record("Loose", "what", None, "", ""),
        ));
        files.push(("notes/plain.md".into(), "# Plain\n".into()));
        let vault = Vault::new(&files);
        let mut store = SourceStore::open(&vault.root).expect("store");
        let mut subject_of = |target: &str| {
            let note = classify_member_note(
                &mut store,
                &vault.root.join(target),
                target,
            )
            .expect("classify");
            let subject = resolve_subject(&mut store, &note);
            assert_eq!(subject.target, note);
            let album_family = subject.is_album_family();
            (subject.subject.identity.vault_relative_path, album_family)
        };
        for target in [
            "eat.md",
            "eat/r2.md",
            "eat/tracks/section/what.md",
            "eat/tracks/section/what/macros/inner.md",
        ] {
            assert_eq!(subject_of(target), ("eat.md".into(), true), "{target}");
        }
        // A record outside its album's folder prints as an ordinary note.
        assert_eq!(subject_of("loose/r1.md"), ("loose/r1.md".into(), false));
        assert_eq!(
            subject_of("notes/plain.md"),
            ("notes/plain.md".into(), false)
        );
        assert_eq!(subject_of("Area.md"), ("Area.md".into(), false));
    }
}
