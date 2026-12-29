//! Shared, vault-aware resolution of record kinds for consumers.
//!
//! The album registry owns schema parsing and claim precedence. This adapter
//! adds the consumer-facing identity and presentation data once, so command,
//! capture, and completion surfaces can share the same result and JSON shape.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::rc::Rc;

use serde::Serialize;

use crate::native::{
    albums::{parse_album_declaration, registry},
    notebooks::{
        rules,
        scan::{derive_title, first_alias},
        snapshot::display_slash,
    },
    pomodoro_homes::{HomeResolver, HomeSource, NoteFacts},
    projects::{
        frontmatter_is_area, frontmatter_is_project, parse_frontmatter,
    },
    vault_links::{LinkResolution, VaultLinkResolver},
};

use super::schema::RecordType;
use crate::native::albums::registry::{
    AlbumEntry, AlbumRegistry, DiscoveryHealth, RecordTypeSource,
    RouteResolution, SourcedRecordType,
};
use crate::native::albums::{AlbumFinding, AlbumIssueSeverity};

const PRESENTATION_HEAD_LIMIT: usize = 64 * 1024;

#[cfg(test)]
thread_local! {
    static PRESENTATION_HEAD_READS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_presentation_head_read_count() {
    PRESENTATION_HEAD_READS.with(|reads| reads.set(0));
}

#[cfg(test)]
pub(crate) fn presentation_head_read_count() -> usize {
    PRESENTATION_HEAD_READS.with(Cell::get)
}

/// Album-facing presentation shared by all record consumers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AlbumRecordIdentity {
    pub(crate) stem: String,
    pub(crate) title: String,
    pub(crate) owner: Option<String>,
    pub(crate) breadcrumb: Vec<String>,
    #[serde(skip)]
    pub(crate) schema_field_lines: HashMap<String, usize>,
}

/// A resolved schema plus its immutable source and optional album identity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedRecordKind {
    pub(crate) sourced: SourcedRecordType,
    pub(crate) album: Option<AlbumRecordIdentity>,
}

impl ResolvedRecordKind {
    pub(crate) fn record_type(&self) -> &RecordType {
        &self.sourced.record_type
    }

    pub(crate) fn source_name(&self) -> &'static str {
        match &self.sourced.source {
            RecordTypeSource::Album { .. } => "album",
        }
    }

    /// One canonical JSON fragment for all record payload surfaces.
    /// Album-backed results use the stable
    /// `{stem,title,owner,breadcrumb}` object.
    pub(crate) fn metadata_json(&self) -> serde_json::Value {
        #[derive(Serialize)]
        struct Metadata<'a> {
            source: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            album: Option<&'a AlbumRecordIdentity>,
        }

        serde_json::to_value(Metadata {
            source: self.source_name(),
            album: self.album.as_ref(),
        })
        .expect("record metadata is serializable")
    }

    pub(crate) fn render_identity(
        &self,
    ) -> super::render::RecordRenderIdentity {
        match &self.sourced.source {
            RecordTypeSource::Album { .. } => {
                super::render::RecordRenderIdentity::Album
            }
        }
    }
}

/// Consumer-facing album route result. Invalid album claims remain visible
/// with their diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RecordKindResolution {
    Valid {
        kind: ResolvedRecordKind,
        warnings: Vec<AlbumFinding>,
        health: DiscoveryHealth,
    },
    Invalid {
        paths: Vec<String>,
        findings: Vec<AlbumFinding>,
        health: DiscoveryHealth,
    },
    Unclaimed {
        health: DiscoveryHealth,
    },
    DiscoveryIncomplete {
        errors: Vec<String>,
    },
}

/// One invocation's registry and the resolved-kind views built from it.
#[derive(Debug, Clone)]
pub(crate) struct RecordContext {
    registry: AlbumRegistry,
}

impl RecordContext {
    pub(crate) fn discover(bob_dir: &Path) -> Self {
        Self {
            registry: AlbumRegistry::discover(bob_dir),
        }
    }

    pub(crate) fn discover_read_only(bob_dir: &Path) -> Self {
        Self {
            registry: AlbumRegistry::discover_read_only(bob_dir),
        }
    }

    pub(crate) fn from_registry(registry: AlbumRegistry) -> Self {
        Self { registry }
    }

    pub(crate) fn registry(&self) -> &AlbumRegistry {
        &self.registry
    }

    /// Resolve either a noun or folder stem without choosing among conflicts.
    pub(crate) fn resolve(&self, selector: &str) -> RecordKindResolution {
        self.adapt_resolution(self.registry.resolve_route(selector))
    }

    pub(crate) fn lookup_noun(&self, noun: &str) -> RecordKindResolution {
        self.resolve(noun)
    }

    pub(crate) fn lookup_stem(&self, stem: &str) -> RecordKindResolution {
        self.resolve(stem)
    }

    /// Valid kinds in a complete inventory, retaining album presentation.
    pub(crate) fn usable_kinds(&self) -> Vec<ResolvedRecordKind> {
        self.registry
            .usable_types
            .iter()
            .cloned()
            .map(|sourced| self.resolve_sourced(sourced))
            .collect()
    }

    /// All claims, including broken claims retained for list/check reports.
    pub(crate) fn album_claims(&self) -> &[AlbumEntry] {
        &self.registry.albums
    }

    /// Album summary for an inventory row. Summary stays presentation data;
    /// the shared record metadata object keeps its stable transport shape.
    pub(crate) fn album_summary_for(
        &self,
        kind: &ResolvedRecordKind,
    ) -> Option<&str> {
        self.album_entry(kind)?.declaration.summary.as_deref()
    }

    /// Whether the kind's album is bound to a prose note it can follow.
    pub(crate) fn prose_ready(&self, kind: &ResolvedRecordKind) -> bool {
        self.album_entry(kind).is_some_and(AlbumEntry::prose_ready)
    }

    /// The claimed album behind a resolved kind.
    pub(super) fn album_entry(
        &self,
        kind: &ResolvedRecordKind,
    ) -> Option<&AlbumEntry> {
        let RecordTypeSource::Album { path } = &kind.sourced.source;
        self.registry
            .albums
            .iter()
            .find(|entry| entry.declaration.path == *path)
    }

    /// Only invalid claims, while preserving their original folders/findings.
    pub(crate) fn invalid_album_claims(&self) -> Vec<&AlbumEntry> {
        self.registry
            .albums
            .iter()
            .filter(|entry| {
                entry.usable_type.is_none()
                    && entry.findings.iter().any(|finding| {
                        finding.severity == AlbumIssueSeverity::Error
                    })
            })
            .collect()
    }

    /// Route-local resolution uses the registry when it belongs to this
    /// vault. Otherwise it reads the target album head and its owner chain,
    /// never the record folder or unrelated note bodies.
    pub(crate) fn resolve_route_head(
        bob_dir: &Path,
        selector: &str,
        known: Option<&Self>,
    ) -> io::Result<RecordKindResolution> {
        Self::resolve_route_head_with_presentation(
            bob_dir, selector, known, true,
        )
    }

    /// Resolve only the schema and claim for an editor rewrite. The comma
    /// and plus typing assists need to know whether a route belongs to a
    /// valid album, but do not display its owner or breadcrumb.
    pub(crate) fn resolve_route_head_for_claim(
        bob_dir: &Path,
        selector: &str,
        known: Option<&Self>,
    ) -> io::Result<RecordKindResolution> {
        Self::resolve_route_head_with_presentation(
            bob_dir, selector, known, false,
        )
    }

    fn resolve_route_head_with_presentation(
        bob_dir: &Path,
        selector: &str,
        known: Option<&Self>,
        include_presentation: bool,
    ) -> io::Result<RecordKindResolution> {
        let matched_context =
            known.filter(|context| context.registry.is_for_target(bob_dir));
        let route = registry::resolve_route_head(
            bob_dir,
            selector,
            matched_context.map(|context| &context.registry),
        )?;
        let health = match &route {
            RouteResolution::AlbumValid { health, .. }
            | RouteResolution::AlbumInvalid { health, .. }
            | RouteResolution::Unclaimed { health, .. } => health.clone(),
            RouteResolution::DiscoveryIncomplete { errors } => {
                return Ok(RecordKindResolution::DiscoveryIncomplete {
                    errors: errors.clone(),
                });
            }
        };

        match route {
            RouteResolution::AlbumValid { record_type, .. } => {
                let album = if include_presentation {
                    let full_metadata = matched_context.and_then(|context| {
                        context.album_identity_for(&record_type)
                    });
                    Some(match full_metadata {
                        Some(metadata) => metadata,
                        None => route_album_identity(bob_dir, &record_type)?,
                    })
                } else {
                    None
                };
                Ok(RecordKindResolution::Valid {
                    kind: ResolvedRecordKind {
                        sourced: record_type,
                        album,
                    },
                    warnings: Vec::new(),
                    health,
                })
            }
            RouteResolution::AlbumInvalid {
                paths, findings, ..
            } => Ok(RecordKindResolution::Invalid {
                paths,
                findings,
                health,
            }),
            RouteResolution::Unclaimed { .. } => {
                Ok(RecordKindResolution::Unclaimed { health })
            }
            RouteResolution::DiscoveryIncomplete { .. } => {
                unreachable!("handled above")
            }
        }
    }

    fn adapt_resolution(&self, route: RouteResolution) -> RecordKindResolution {
        match route {
            RouteResolution::AlbumValid {
                record_type,
                health,
            } => RecordKindResolution::Valid {
                kind: self.resolve_sourced(record_type),
                warnings: Vec::new(),
                health,
            },
            RouteResolution::AlbumInvalid {
                paths,
                findings,
                health,
            } => RecordKindResolution::Invalid {
                paths,
                findings,
                health,
            },
            RouteResolution::Unclaimed { health } => {
                RecordKindResolution::Unclaimed { health }
            }
            RouteResolution::DiscoveryIncomplete { errors } => {
                RecordKindResolution::DiscoveryIncomplete { errors }
            }
        }
    }

    fn resolve_sourced(
        &self,
        sourced: SourcedRecordType,
    ) -> ResolvedRecordKind {
        let album = self.album_identity_for(&sourced);
        ResolvedRecordKind { sourced, album }
    }

    fn album_identity_for(
        &self,
        sourced: &SourcedRecordType,
    ) -> Option<AlbumRecordIdentity> {
        let RecordTypeSource::Album { path } = &sourced.source;
        self.registry
            .albums
            .iter()
            .find(|entry| entry.declaration.path == *path)
            .map(identity_from_entry)
    }
}

fn identity_from_entry(entry: &AlbumEntry) -> AlbumRecordIdentity {
    AlbumRecordIdentity {
        stem: entry.declaration.stem.clone(),
        title: entry.declaration.title.clone(),
        owner: entry.owner.clone(),
        breadcrumb: entry.breadcrumb.clone(),
        schema_field_lines: entry.declaration.schema_field_lines.clone(),
    }
}

fn route_album_identity(
    bob_dir: &Path,
    sourced: &SourcedRecordType,
) -> io::Result<AlbumRecordIdentity> {
    route_album_identity_with_source(
        sourced,
        RoutePresentationSource::new(bob_dir),
    )
}

fn route_album_identity_with_source(
    sourced: &SourcedRecordType,
    source: RoutePresentationSource,
) -> io::Result<AlbumRecordIdentity> {
    let RecordTypeSource::Album { path } = &sourced.source;
    let relative_path = PathBuf::from(path);
    let album_head = source.read_head(&relative_path)?.unwrap_or_default();
    let declaration =
        parse_album_declaration(&relative_path, &album_head).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "album {} changed while resolving its presentation metadata",
                    relative_path.display()
                ),
            )
        })?;

    if declaration
        .parent
        .as_deref()
        .is_some_and(super::area::parent_raw_targets_vault_root)
    {
        let root_path = PathBuf::from(crate::native::vault_root::path());
        let exists =
            relative_path != root_path && source.file_exists(&root_path)?;
        return Ok(AlbumRecordIdentity {
            stem: declaration.stem,
            title: declaration.title.clone(),
            owner: exists.then(|| crate::native::vault_root::stem().to_owned()),
            breadcrumb: vec![declaration.title],
            schema_field_lines: declaration.schema_field_lines,
        });
    }

    let mut resolver = HomeResolver::new(source);
    let home = resolver.resolve_note(&relative_path);
    let owner = home
        .residence_chain
        .get(1)
        .and_then(|path| Path::new(path).file_stem())
        .and_then(|stem| stem.to_str())
        .map(str::to_owned);
    let breadcrumb = if home.key == "@unfiled" {
        vec![declaration.title.clone()]
    } else {
        let mut paths = home
            .residence_chain
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if let Some(root_at) = paths
            .iter()
            .position(|candidate| display_slash(candidate) == home.root_parent)
        {
            paths.truncate(root_at + 1);
        }
        paths.reverse();
        if !paths.iter().any(|candidate| candidate == &relative_path) {
            paths.push(relative_path.clone());
        }
        paths
            .iter()
            .filter_map(|candidate| {
                if candidate == &relative_path {
                    return Some(declaration.title.clone());
                }
                let head =
                    resolver.source_mut().read_head(candidate).ok()??;
                let stem = candidate
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default();
                let frontmatter = parse_frontmatter(&head)?;
                if frontmatter_is_area(&frontmatter)
                    || frontmatter_is_project(&frontmatter)
                {
                    return Some(stem.to_owned());
                }
                Some(derive_title(&head, first_alias(&head).as_deref(), stem))
            })
            .collect()
    };

    Ok(AlbumRecordIdentity {
        stem: declaration.stem,
        title: declaration.title,
        owner,
        breadcrumb,
        schema_field_lines: declaration.schema_field_lines,
    })
}

/// A lazy, path-confined source used only for route presentation. It caches
/// the bounded note heads it reads so owner resolution and breadcrumb labels
/// do not read any target twice.
struct RoutePresentationSource {
    root: PathBuf,
    links: VaultLinkResolver,
    heads: RefCell<BTreeMap<PathBuf, Option<String>>>,
    #[cfg(test)]
    reads: Rc<RefCell<Vec<PathBuf>>>,
}

impl RoutePresentationSource {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            links: VaultLinkResolver::new(root),
            heads: RefCell::new(BTreeMap::new()),
            #[cfg(test)]
            reads: Rc::new(RefCell::new(Vec::new())),
        }
    }

    #[cfg(test)]
    fn with_read_recorder(
        root: &Path,
        reads: Rc<RefCell<Vec<PathBuf>>>,
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            links: VaultLinkResolver::new(root),
            heads: RefCell::new(BTreeMap::new()),
            reads,
        }
    }

    fn file_exists(&self, relative: &Path) -> io::Result<bool> {
        let absolute = self.root.join(relative);
        let metadata = match fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if let Err(message) =
            registry::confine_vault_file(&self.root, &absolute)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                message,
            ));
        }
        let root = fs::canonicalize(&self.root)?;
        let target = fs::canonicalize(&absolute)?;
        if !target.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "note {} resolves outside the vault",
                    absolute.display()
                ),
            ));
        }
        Ok(metadata.is_file() || target.is_file())
    }

    fn read_head(&self, relative: &Path) -> io::Result<Option<String>> {
        if let Some(cached) = self.heads.borrow().get(relative) {
            return Ok(cached.clone());
        }
        let absolute = self.root.join(relative);
        #[cfg(test)]
        self.reads.borrow_mut().push(relative.to_path_buf());
        #[cfg(test)]
        PRESENTATION_HEAD_READS.with(|reads| reads.set(reads.get() + 1));
        match fs::symlink_metadata(&absolute) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.heads.borrow_mut().insert(relative.to_path_buf(), None);
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        if let Err(message) =
            registry::confine_vault_file(&self.root, &absolute)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                message,
            ));
        }
        let root = fs::canonicalize(&self.root)?;
        let target = fs::canonicalize(&absolute)?;
        if !target.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "note {} resolves outside the vault",
                    absolute.display()
                ),
            ));
        }
        let result = read_presentation_head(&absolute)?;
        self.heads
            .borrow_mut()
            .insert(relative.to_path_buf(), result.clone());
        Ok(result)
    }
}

impl HomeSource for RoutePresentationSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.links.resolve(current, target)
    }

    fn read_facts(&self, path: &Path) -> Option<NoteFacts> {
        let head = self.read_head(path).ok()??;
        Some(NoteFacts::parse(&head))
    }
}

fn read_presentation_head(path: &Path) -> io::Result<Option<String>> {
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut head = String::new();
    let mut bytes = 0usize;
    let mut raw_line = Vec::new();
    let mut in_frontmatter = false;
    let mut frontmatter_seen = false;
    let mut fence = None;

    loop {
        raw_line.clear();
        let read = reader.read_until(b'\n', &mut raw_line)?;
        if read == 0 {
            break;
        }
        if bytes.saturating_add(read) > PRESENTATION_HEAD_LIMIT {
            break;
        }
        bytes += read;
        let line = String::from_utf8_lossy(&raw_line);
        let line = line.as_ref();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if !frontmatter_seen {
            if trimmed != "---" {
                return Ok(None);
            }
            frontmatter_seen = true;
            in_frontmatter = true;
            head.push_str(line);
            continue;
        }
        if in_frontmatter {
            head.push_str(line);
            if trimmed == "---" {
                in_frontmatter = false;
            }
            continue;
        }

        head.push_str(line);
        // The title is selected from the first H1 before an H2/column bullet.
        // Read one bounded head, keeping the shared title parser authoritative.
        if rules::track_fence(trimmed, &mut fence) || fence.is_some() {
            continue;
        }
        let heading = trimmed.trim_start();
        if heading.starts_with("# ")
            || heading == "#"
            || heading.starts_with("## ")
            || heading == "##"
        {
            break;
        }
    }

    if !frontmatter_seen || in_frontmatter {
        return Ok(None);
    }
    Ok(Some(head))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, fs, path::Path, rc::Rc};

    use super::{
        route_album_identity_with_source, AlbumRecordIdentity, RecordContext,
        RecordKindResolution, RoutePresentationSource,
    };
    use crate::native::albums::registry::{self, RouteResolution};

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent");
        }
        fs::write(path, text).expect("write fixture");
    }

    fn album_vault(root: &Path) {
        write(
            &root.join("dev.md"),
            "---\ntype: [[project]]\nparent: \"[[body]]\"\nroot: true\n---\n# Development\n",
        );
        write(&root.join("body.md"), "---\ntype: [[area]]\n---\n# Body\n");
        write(
            &root.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[dev]]\"\nsummary: Places\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields: {}\n---\n# Restaurants and Cafes\n",
        );
    }

    #[test]
    fn full_context_resolves_noun_and_stem_with_shared_album_metadata() {
        let temp = tempfile::tempdir().expect("fixture");
        let vault = temp.path().join("vault");
        album_vault(&vault);

        let context = RecordContext::discover(&vault);
        let by_noun = context.lookup_noun("restaurant");
        let by_stem = context.lookup_stem("eat");
        let RecordKindResolution::Valid { kind, warnings, .. } = by_noun else {
            panic!("expected album kind")
        };
        assert!(warnings.is_empty());
        assert_eq!(kind.record_type().id, "restaurant");
        assert_eq!(kind.record_type().dir, "eat");
        assert_eq!(
            kind.album,
            Some(AlbumRecordIdentity {
                stem: "eat".to_owned(),
                title: "Restaurants and Cafes".to_owned(),
                owner: Some("dev".to_owned()),
                breadcrumb: vec![
                    "dev".to_owned(),
                    "Restaurants and Cafes".to_owned()
                ],
                schema_field_lines: HashMap::new(),
            })
        );
        assert!(matches!(
            by_stem,
            RecordKindResolution::Valid { kind, .. }
                if kind.record_type().id == "restaurant"
        ));
        assert_eq!(
            kind.metadata_json(),
            serde_json::json!({
                "source": "album",
                "album": {
                    "stem": "eat",
                    "title": "Restaurants and Cafes",
                    "owner": "dev",
                    "breadcrumb": ["dev", "Restaurants and Cafes"]
                }
            })
        );
    }

    #[test]
    fn route_metadata_reads_only_the_album_and_its_owner_chain() {
        let temp = tempfile::tempdir().expect("fixture");
        let vault = temp.path().join("vault");
        album_vault(&vault);
        fs::create_dir_all(vault.join("eat")).expect("record folder");
        fs::write(vault.join("eat/record.md"), [0xff, 0xfe])
            .expect("binary record body");
        fs::write(vault.join("unrelated.md"), [0xff, 0xfe])
            .expect("binary unrelated body");

        let RouteResolution::AlbumValid { record_type, .. } =
            registry::resolve_route_head(&vault, "eat", None)
                .expect("route head")
        else {
            panic!("expected route-valid album")
        };
        let reads = Rc::new(std::cell::RefCell::new(Vec::new()));
        let source =
            RoutePresentationSource::with_read_recorder(&vault, reads.clone());
        let identity = route_album_identity_with_source(&record_type, source)
            .expect("bounded presentation metadata");

        assert_eq!(identity.title, "Restaurants and Cafes");
        assert_eq!(identity.owner.as_deref(), Some("dev"));
        assert_eq!(identity.breadcrumb, vec!["dev", "Restaurants and Cafes"]);
        let paths = reads
            .borrow()
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            paths,
            std::collections::BTreeSet::from([
                "body.md".to_owned(),
                "dev.md".to_owned(),
                "eat.md".to_owned(),
            ])
        );
    }

    #[test]
    fn contexts_keep_same_stem_schemas_scoped_to_their_vault() {
        let temp = tempfile::tempdir().expect("fixture");
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        album_vault(&first);
        album_vault(&second);
        write(
            &first.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[dev]]\"\nrecord:\n  noun: restaurant\n  fields: {rating: {values: number}}\n---\n# First\n",
        );
        write(
            &second.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[dev]]\"\nrecord:\n  noun: restaurant\n  fields: {cuisine: {}}\n---\n# Second\n",
        );

        let first_kind = RecordContext::discover(&first).resolve("eat");
        let second_kind = RecordContext::discover(&second).resolve("eat");
        let RecordKindResolution::Valid { kind: first, .. } = first_kind else {
            panic!("first vault album should resolve")
        };
        let RecordKindResolution::Valid { kind: second, .. } = second_kind
        else {
            panic!("second vault album should resolve")
        };
        assert_eq!(first.record_type().fields[0].key, "rating");
        assert_eq!(second.record_type().fields[0].key, "cuisine");
        assert_eq!(first.album.as_ref().unwrap().title, "First");
        assert_eq!(second.album.as_ref().unwrap().title, "Second");
    }

    #[test]
    fn legacy_records_config_does_not_resolve_a_record_kind() {
        let temp = tempfile::tempdir().expect("fixture");
        let vault = temp.path().join("vault");
        let config = temp.path().join("config.yml");
        fs::create_dir_all(&vault).expect("vault");
        write(
            &config,
            "records:\n  book:\n    dir: books\n    label: Book\n    fields: {}\n",
        );

        let context = RecordContext::discover(&vault);
        assert!(matches!(
            context.lookup_noun("book"),
            RecordKindResolution::Unclaimed { .. }
        ));
    }

    #[test]
    fn invalid_album_claims_remain_available_and_suppress_config_fallback() {
        let temp = tempfile::tempdir().expect("fixture");
        let vault = temp.path().join("vault");
        let config = temp.path().join("config.yml");
        write(&vault.join("body.md"), "---\ntype: [[area]]\n---\n# Body\n");
        write(
            &vault.join("eat.md"),
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nrecord: {noun: restaurant, fields: []}\n---\n# Restaurants\n",
        );
        write(
            &config,
            "records:\n  restaurant:\n    dir: eat\n    label: Restaurant\n    fields: {}\n",
        );

        let context = RecordContext::discover(&vault);
        assert_eq!(context.invalid_album_claims().len(), 1);
        assert!(context.album_claims()[0].usable_type.is_none());
        assert!(matches!(
            context.resolve("restaurant"),
            RecordKindResolution::Invalid { .. }
        ));
        assert!(context
            .usable_kinds()
            .iter()
            .all(|kind| { kind.record_type().id != "restaurant" }));
    }

    #[test]
    fn root_album_route_preview_matches_full_registry_under_configured_root() {
        let _life = crate::native::vault_root::TestVaultRootGuard::set("life");
        for (label, life_body) in [
            ("untyped_no_frontmatter", "# Life\n"),
            ("stray_area_type", "---\ntype: \"[[area]]\"\n---\n# Life\n"),
        ] {
            let temp = tempfile::tempdir().expect("fixture");
            let vault = temp.path().join("vault");
            write(&vault.join("life.md"), life_body);
            write(
                &vault.join("root.md"),
                "---\ntype: \"[[area]]\"\n---\n# Decoy root\n",
            );
            write(
                &vault.join("sub/life.md"),
                "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\n---\n# Nested life\n",
            );
            write(
                &vault.join("dev.md"),
                "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\n---\n# Dev\n",
            );
            write(
                &vault.join("podcasts.md"),
                "---\ntype: [[album]]\nparent: \"[[life]]\"\nsummary: Shows.\nrecord:\n  noun: podcast\n  label: Podcast\n  fields:\n    area:\n      label: Area\n      required: true\n      values: area\n---\n# Podcasts\n",
            );

            let full = RecordContext::discover(&vault).lookup_stem("podcasts");
            let preview =
                RecordContext::resolve_route_head(&vault, "podcasts", None)
                    .expect("route preview");

            let RecordKindResolution::Valid {
                kind: full_kind, ..
            } = full
            else {
                panic!("{label}: expected valid full registry kind");
            };
            let RecordKindResolution::Valid {
                kind: preview_kind, ..
            } = preview
            else {
                panic!("{label}: expected valid route preview kind");
            };
            assert_eq!(
                preview_kind.album, full_kind.album,
                "{label}: album identity mismatch"
            );
            assert_eq!(
                preview_kind.metadata_json(),
                full_kind.metadata_json(),
                "{label}: metadata JSON mismatch"
            );
            let album = preview_kind.album.expect("album identity");
            assert_eq!(album.owner.as_deref(), Some("life"), "{label}");
            assert_eq!(album.breadcrumb, vec!["Podcasts"], "{label}");
        }
    }
}
