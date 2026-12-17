//! Post-render link gate for every bob-rendered PDF.
//!
//! [`GateContext`] carries the vault root, the current render's carry plan,
//! and an optional reference lookup so the same classifier serves renders
//! and `bob ref doctor` without a render. [`inspect`] is the read-only
//! check, [`gate_and_strip`] removes offending annotations in production,
//! and [`filter_catalog`] drops matching catalog entries so copy equals
//! click.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use lopdf::{Document, Object};

use super::pdf_dests;

/// One classified link action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkClass {
    OkUri,
    ObsidianOpen,
    GotoOk,
    SchemeLess,
    GotoMissing,
    GotoR,
    Launch,
    UnknownScheme,
    BobRef,
}

#[allow(dead_code)]
impl LinkClass {
    pub(crate) fn is_ok(&self) -> bool {
        matches!(
            self,
            Self::OkUri | Self::ObsidianOpen | Self::GotoOk | Self::BobRef
        )
    }

    fn label(&self) -> &'static str {
        match self {
            Self::OkUri => "ok_uri",
            Self::ObsidianOpen => "obsidian_open",
            Self::GotoOk => "goto_ok",
            Self::SchemeLess => "scheme_less",
            Self::GotoMissing => "goto_missing",
            Self::GotoR => "goto_r",
            Self::Launch => "launch",
            Self::UnknownScheme => "unknown_scheme",
            Self::BobRef => "bob_ref",
        }
    }
}

/// Context the classifier needs. `carry_rel_paths` holds vault-relative
/// paths from this render's carry plan. `reference_resolves` overrides
/// the vault lookup for `obsidian://bob-ref` links; `None` uses the
/// read-only reference index.
pub(crate) struct GateContext<'a> {
    pub(crate) vault_root: &'a Path,
    pub(crate) carry_rel_paths: &'a [PathBuf],
    pub(crate) reference_resolves:
        Option<&'a dyn Fn(Option<&str>, Option<&str>) -> bool>,
    lookup: OnceCell<super::local_links::reference::Lookup>,
}

impl<'a> GateContext<'a> {
    pub(crate) fn for_vault(vault_root: &'a Path) -> Self {
        static EMPTY: &[PathBuf] = &[];
        Self {
            vault_root,
            carry_rel_paths: EMPTY,
            reference_resolves: None,
            lookup: OnceCell::new(),
        }
    }

    pub(crate) fn for_render(
        vault_root: &'a Path,
        carry_rel_paths: &'a [PathBuf],
    ) -> Self {
        Self {
            vault_root,
            carry_rel_paths,
            reference_resolves: None,
            lookup: OnceCell::new(),
        }
    }

    fn reference_ok(&self, src: Option<&str>, id: Option<&str>) -> bool {
        if let Some(resolves) = self.reference_resolves {
            return resolves(src, id);
        }
        self.lookup
            .get_or_init(|| {
                super::local_links::reference::Lookup::load(self.vault_root)
            })
            .resolves(src, id)
    }
}

/// One offending or counted annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateFinding {
    pub(crate) uri: String,
    pub(crate) page: u32,
    pub(crate) class: LinkClass,
}

/// Read-only counts plus every violation.
#[derive(Debug, Clone, Default)]
pub(crate) struct GateStats {
    pub(crate) ok_uri: usize,
    pub(crate) obsidian_open: usize,
    pub(crate) goto_ok: usize,
    pub(crate) bob_ref: usize,
    pub(crate) violations: Vec<GateFinding>,
}

#[allow(dead_code)]
impl GateStats {
    pub(crate) fn total_ok(&self) -> usize {
        self.ok_uri + self.obsidian_open + self.goto_ok + self.bob_ref
    }

    pub(crate) fn has_violations(&self) -> bool {
        !self.violations.is_empty()
    }
}

/// Outcome of a production strip.
#[derive(Debug, Clone)]
pub(crate) struct GateOutcome {
    #[allow(dead_code)]
    pub(crate) stats: GateStats,
    pub(crate) removed: Vec<GateFinding>,
}

fn split_scheme(uri: &str) -> Option<(String, &str)> {
    let (scheme, rest) = uri.split_once(':')?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !scheme.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')
        })
    {
        return None;
    }
    // A scheme must not contain `/`, `?`, or `#` before the colon;
    // `split_once` already guarantees the colon is first, so only
    // validate the scheme shape above.
    Some((scheme.to_ascii_lowercase(), rest))
}

fn percent_decode(value: &str) -> String {
    let mut out = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) =
                (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn query_param<'u>(query: &'u str, key: &str) -> Option<&'u str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

fn has_dot_component(rel: &str) -> bool {
    Path::new(rel).components().any(|c| match c {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        _ => false,
    })
}

fn classify_obsidian(uri: &str, ctx: &GateContext<'_>) -> LinkClass {
    if uri.starts_with("obsidian://bob-ref")
        || uri.starts_with("obsidian://Bob-Ref")
    {
        let query = uri.split_once('?').map(|(_, q)| q).unwrap_or("");
        // `page` is ignored for openability.
        let src = query_param(query, "src");
        let id = query_param(query, "id").map(percent_decode);
        if ctx.reference_ok(src, id.as_deref()) {
            return LinkClass::BobRef;
        }
        return LinkClass::UnknownScheme;
    }
    let Some((_, after)) = uri.split_once('?') else {
        // No query means no `file=` to validate; keep byte-exact
        // generic obsidian links.
        return LinkClass::OkUri;
    };
    let Some(encoded) = query_param(after, "file") else {
        return LinkClass::OkUri;
    };
    // The fragment rides inside `file=` percent-encoded.
    let decoded = percent_decode(encoded);
    let (rel, _) = decoded
        .split_once('#')
        .map_or((decoded.as_str(), None), |(p, f)| (p, Some(f)));
    if rel.is_empty() {
        return LinkClass::GotoMissing;
    }
    if has_dot_component(rel) {
        return LinkClass::GotoMissing;
    }
    let rel_path = PathBuf::from(rel);
    if ctx.carry_rel_paths.contains(&rel_path) {
        return LinkClass::ObsidianOpen;
    }
    let joined = ctx.vault_root.join(&rel_path);
    match std::fs::symlink_metadata(&joined) {
        Ok(meta) if meta.is_file() => LinkClass::ObsidianOpen,
        _ => LinkClass::GotoMissing,
    }
}

fn classify_uri(
    uri: &str,
    ctx: &GateContext<'_>,
    dests: &BTreeMap<String, u32>,
) -> LinkClass {
    if uri.starts_with('#') {
        let name = &uri[1..];
        if dests.contains_key(name) || dests.contains_key(uri) {
            return LinkClass::GotoOk;
        }
        return LinkClass::GotoMissing;
    }
    let Some((scheme, _)) = split_scheme(uri) else {
        return LinkClass::SchemeLess;
    };
    match scheme.as_str() {
        "http" | "https" | "mailto" | "tel" => LinkClass::OkUri,
        "obsidian" => classify_obsidian(uri, ctx),
        _ => LinkClass::UnknownScheme,
    }
}

struct RawAnnotation {
    page: u32,
    index: usize,
    kind: RawKind,
}

enum RawKind {
    Uri { uri: String },
    Goto { dest: String, display: String },
    GotoR { detail: String },
    Launch { detail: String },
    UnknownAction { name: String },
    Dest { dest: String, display: String },
}

fn object_name(object: &Object) -> Option<String> {
    match object {
        Object::Name(name) => Some(String::from_utf8_lossy(name).into_owned()),
        _ => None,
    }
}

fn object_string(document: &Document, object: &Object) -> Option<String> {
    match super::pdf_dests::resolve_object(document, object)? {
        Object::String(bytes, _) => {
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        Object::Name(name) => Some(String::from_utf8_lossy(&name).into_owned()),
        _ => None,
    }
}

fn dest_display(
    document: &Document,
    value: &Object,
) -> Option<(String, String)> {
    let resolved = super::pdf_dests::resolve_object(document, value)?;
    match resolved {
        Object::String(bytes, _) => {
            let name = String::from_utf8_lossy(&bytes).into_owned();
            Some((name.clone(), format!("#{name}")))
        }
        Object::Name(name) => {
            let name = String::from_utf8_lossy(&name).into_owned();
            Some((name.clone(), format!("#{name}")))
        }
        Object::Array(_) => {
            // Explicit destination array: it points at a page in this
            // document, so it is openable without a name lookup.
            Some((String::from("page"), String::from("#page")))
        }
        Object::Dictionary(_) => {
            // e.g. `<< /D [...] >>`; same-document explicit dest.
            Some((String::from("page"), String::from("#page")))
        }
        _ => None,
    }
}

fn collect_annotations(document: &Document) -> Vec<RawAnnotation> {
    let mut out = Vec::new();
    for (page, page_id) in document.get_pages() {
        let Ok(page_dict) = document.get_dictionary(page_id) else {
            continue;
        };
        let Some(Object::Array(items)) = page_dict
            .get(b"Annots")
            .ok()
            .and_then(|o| super::pdf_dests::resolve_object(document, o))
        else {
            continue;
        };
        for (index, item) in items.iter().enumerate() {
            let Some(dict) = super::pdf_dests::dictionary(document, item)
            else {
                continue;
            };
            if !matches!(dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Link")
            {
                continue;
            }
            if let Ok(action_obj) = dict.get(b"A")
                && let Some(action) =
                    super::pdf_dests::dictionary(document, action_obj)
            {
                let s = action
                    .get(b"S")
                    .ok()
                    .and_then(object_name)
                    .unwrap_or_default();
                match s.as_str() {
                    "URI" => {
                        if let Ok(uri_obj) = action.get(b"URI")
                            && let Some(uri) = object_string(document, uri_obj)
                        {
                            out.push(RawAnnotation {
                                page,
                                index,
                                kind: RawKind::Uri { uri },
                            });
                        }
                    }
                    "GoTo" => {
                        if let Ok(d) = action.get(b"D")
                            && let Some((dest, display)) =
                                dest_display(document, d)
                        {
                            out.push(RawAnnotation {
                                page,
                                index,
                                kind: RawKind::Goto { dest, display },
                            });
                        } else {
                            out.push(RawAnnotation {
                                page,
                                index,
                                kind: RawKind::UnknownAction {
                                    name: "GoTo".to_string(),
                                },
                            });
                        }
                    }
                    "GoToR" => {
                        let detail = action
                            .get(b"F")
                            .ok()
                            .and_then(|o| object_string(document, o))
                            .unwrap_or_else(|| "remote".to_string());
                        out.push(RawAnnotation {
                            page,
                            index,
                            kind: RawKind::GotoR { detail },
                        });
                    }
                    "Launch" => {
                        let detail = action
                            .get(b"F")
                            .ok()
                            .and_then(|o| object_string(document, o))
                            .unwrap_or_else(|| "launch".to_string());
                        out.push(RawAnnotation {
                            page,
                            index,
                            kind: RawKind::Launch { detail },
                        });
                    }
                    other => out.push(RawAnnotation {
                        page,
                        index,
                        kind: RawKind::UnknownAction {
                            name: other.to_string(),
                        },
                    }),
                }
                continue;
            }
            if let Ok(dest_obj) = dict.get(b"Dest")
                && let Some((dest, display)) = dest_display(document, dest_obj)
            {
                out.push(RawAnnotation {
                    page,
                    index,
                    kind: RawKind::Dest { dest, display },
                });
            }
        }
    }
    out
}

fn classify_raw(
    raw: &RawAnnotation,
    ctx: &GateContext<'_>,
    dests: &BTreeMap<String, u32>,
) -> GateFinding {
    match &raw.kind {
        RawKind::Uri { uri } => GateFinding {
            uri: uri.clone(),
            page: raw.page,
            class: classify_uri(uri, ctx, dests),
        },
        RawKind::Goto { dest, display } | RawKind::Dest { dest, display } => {
            let ok = dest == "page"
                || dests.contains_key(dest)
                || dests.contains_key(display)
                || display
                    .strip_prefix('#')
                    .is_some_and(|n| dests.contains_key(n));
            GateFinding {
                uri: display.clone(),
                page: raw.page,
                class: if ok {
                    LinkClass::GotoOk
                } else {
                    LinkClass::GotoMissing
                },
            }
        }
        RawKind::GotoR { detail } => GateFinding {
            uri: detail.clone(),
            page: raw.page,
            class: LinkClass::GotoR,
        },
        RawKind::Launch { detail } => GateFinding {
            uri: detail.clone(),
            page: raw.page,
            class: LinkClass::Launch,
        },
        RawKind::UnknownAction { name } => GateFinding {
            uri: name.clone(),
            page: raw.page,
            class: LinkClass::UnknownScheme,
        },
    }
}

/// Read-only classification shared with `bob ref doctor`.
pub(crate) fn inspect(
    pdf_path: &Path,
    ctx: &GateContext<'_>,
) -> Result<GateStats, String> {
    let document = Document::load(pdf_path)
        .map_err(|e| format!("read PDF {}: {e}", pdf_path.display()))?;
    let dests = pdf_dests::named_dest_pages(&document);
    let raws = collect_annotations(&document);
    let mut stats = GateStats::default();
    for raw in &raws {
        let finding = classify_raw(raw, ctx, &dests);
        match finding.class {
            LinkClass::OkUri => stats.ok_uri += 1,
            LinkClass::ObsidianOpen => stats.obsidian_open += 1,
            LinkClass::GotoOk => stats.goto_ok += 1,
            LinkClass::BobRef => stats.bob_ref += 1,
            _ => stats.violations.push(finding),
        }
    }
    Ok(stats)
}

/// Strip every violating annotation in place. The text keeps its ink;
/// this is a safety net, not the primary link mechanism.
pub(crate) fn gate_and_strip(
    pdf_path: &Path,
    ctx: &GateContext<'_>,
) -> Result<GateOutcome, String> {
    let mut document = Document::load(pdf_path)
        .map_err(|e| format!("read PDF {}: {e}", pdf_path.display()))?;
    let dests = pdf_dests::named_dest_pages(&document);
    let raws = collect_annotations(&document);
    let mut stats = GateStats::default();
    let mut bad: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
    let mut removed = Vec::new();
    for raw in &raws {
        let finding = classify_raw(raw, ctx, &dests);
        match finding.class {
            LinkClass::OkUri => stats.ok_uri += 1,
            LinkClass::ObsidianOpen => stats.obsidian_open += 1,
            LinkClass::GotoOk => stats.goto_ok += 1,
            LinkClass::BobRef => stats.bob_ref += 1,
            _ => {
                bad.entry(raw.page).or_default().insert(raw.index);
                removed.push(finding.clone());
                stats.violations.push(finding);
            }
        }
    }
    if !bad.is_empty() {
        let pages = document.get_pages();
        // Map page number back to its object id.
        let mut id_by_number = BTreeMap::new();
        for (number, id) in pages {
            id_by_number.insert(number, id);
        }
        for (page, indices) in bad {
            let Some(page_id) = id_by_number.get(&page) else {
                continue;
            };
            let Ok(mut page_dict) = document.get_dictionary(*page_id).cloned()
            else {
                continue;
            };
            let Some(Object::Array(items)) = page_dict
                .get(b"Annots")
                .ok()
                .and_then(|o| pdf_dests::resolve_object(&document, o))
            else {
                continue;
            };
            let kept: Vec<Object> = items
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !indices.contains(i))
                .map(|(_, o)| o)
                .collect();
            page_dict.set("Annots", Object::Array(kept));
            document
                .objects
                .insert(*page_id, Object::Dictionary(page_dict));
        }
        document.save(pdf_path).map_err(|e| {
            format!("rewrite gated PDF {}: {e}", pdf_path.display())
        })?;
    }
    Ok(GateOutcome { stats, removed })
}

/// Drop catalog links whose URL was stripped so copy equals click.
pub(crate) fn filter_catalog(
    links: Vec<super::code_catalog::CatalogLink>,
    removed: &[GateFinding],
) -> Vec<super::code_catalog::CatalogLink> {
    if removed.is_empty() {
        return links;
    }
    let bad: BTreeSet<&str> = removed.iter().map(|r| r.uri.as_str()).collect();
    links
        .into_iter()
        .filter(|link| !bad.contains(link.url.as_str()))
        .collect()
}

/// Warn once per removed link on stderr, matching create's `warning:` style.
pub(crate) fn emit_removed(removed: &[GateFinding]) {
    for finding in removed {
        eprintln!(
            "warning: removed a link that could not open: {} (p. {})",
            finding.uri, finding.page
        );
    }
}

#[cfg(test)]
pub(crate) fn assert_gate_clean(
    pdf_path: &Path,
    ctx: &GateContext<'_>,
    min_ok: usize,
) -> GateStats {
    let stats =
        inspect(pdf_path, ctx).unwrap_or_else(|e| panic!("gate inspect: {e}"));
    assert!(
        stats.violations.is_empty(),
        "link gate found {} violation(s): {:?} in {}",
        stats.violations.len(),
        stats
            .violations
            .iter()
            .map(|f| format!("{} (p. {}, {})", f.uri, f.page, f.class.label()))
            .collect::<Vec<_>>(),
        pdf_path.display()
    );
    assert!(
        stats.total_ok() >= min_ok,
        "link gate expected at least {min_ok} openable link(s), found {} in {}",
        stats.total_ok(),
        pdf_path.display()
    );
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};
    use std::fs;

    fn vault_with_note(tmp: &Path, rel: &str) -> PathBuf {
        let vault = tmp.join("vault");
        let target = vault.join(rel);
        fs::create_dir_all(target.parent().unwrap()).expect("vault dirs");
        fs::write(&target, "# Note\n").expect("vault note");
        vault
    }

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("bob-link-gate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("tempdir");
        dir
    }

    fn pdf_with_links(
        path: &Path,
        uris: &[(&str, [i64; 4])],
        dests: &[(&str, u32)],
    ) {
        let mut document = Document::with_version("1.5");
        let pages_id = document.new_object_id();
        let mut page_ids = Vec::new();
        // Two pages so page numbers are meaningful.
        for _ in 0..2 {
            let content =
                document.add_object(Stream::new(dictionary! {}, Vec::new()));
            let page_id = document.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(612),
                    Object::Integer(792),
                ],
                "Contents" => content,
            });
            page_ids.push(page_id);
        }
        // Named destinations for GotoOk.
        let mut dest_entries = Vec::new();
        for (name, page_no) in dests {
            let idx = (*page_no as usize).saturating_sub(1);
            let pid = page_ids[idx.min(page_ids.len() - 1)];
            dest_entries.push(Object::string_literal(*name));
            dest_entries.push(Object::Array(vec![Object::Reference(pid)]));
        }
        if !dest_entries.is_empty() {
            let tree = document.add_object(dictionary! {
                "Names" => dest_entries,
            });
            let names = document.add_object(dictionary! {
                "Dests" => Object::Reference(tree),
            });
            // Catalog later; store names id for reuse.
            document.set_object(
                pages_id,
                dictionary! {
                    "Type" => "Pages",
                    "Kids" => page_ids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>(),
                    "Count" => 2,
                },
            );
            let catalog_id = document.add_object(dictionary! {
                "Type" => "Catalog",
                "Pages" => pages_id,
                "Names" => Object::Reference(names),
            });
            document.trailer.set("Root", catalog_id);
            // Add annotations to first page.
            let first_page = page_ids[0];
            let mut annots = Vec::new();
            for (uri, rect) in uris {
                let action = if uri.starts_with("goto:") {
                    let dest = uri.strip_prefix("goto:").unwrap();
                    dictionary! {
                        "S" => "GoTo",
                        "D" => Object::string_literal(dest),
                    }
                } else if uri.starts_with("gotor:") {
                    dictionary! {
                        "S" => "GoToR",
                        "F" => Object::string_literal(uri.strip_prefix("gotor:").unwrap()),
                    }
                } else if uri.starts_with("launch:") {
                    dictionary! {
                        "S" => "Launch",
                        "F" => Object::string_literal(uri.strip_prefix("launch:").unwrap()),
                    }
                } else {
                    dictionary! {
                        "S" => "URI",
                        "URI" => Object::string_literal(*uri),
                    }
                };
                annots.push(Object::Reference(document.add_object(
                    dictionary! {
                        "Type" => "Annot",
                        "Subtype" => "Link",
                        "Rect" => Object::Array(
                            rect.iter().map(|v| Object::Integer(*v)).collect(),
                        ),
                        "A" => action,
                    },
                )));
            }
            // Attach annots to first page dict.
            if let Ok(Object::Dictionary(dict)) =
                document.get_object_mut(first_page)
            {
                dict.set("Annots", Object::Array(annots));
            }
            document.save(path).expect("save fixture pdf");
            return;
        }
        document.set_object(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => page_ids.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>(),
                "Count" => 2,
            },
        );
        let catalog_id = document.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        document.trailer.set("Root", catalog_id);
        let first_page = page_ids[0];
        let mut annots = Vec::new();
        for (uri, rect) in uris {
            let action = if uri.starts_with("goto:") {
                let dest = uri.strip_prefix("goto:").unwrap();
                dictionary! {
                    "S" => "GoTo",
                    "D" => Object::string_literal(dest),
                }
            } else if uri.starts_with("gotor:") {
                dictionary! {
                    "S" => "GoToR",
                    "F" => Object::string_literal(uri.strip_prefix("gotor:").unwrap()),
                }
            } else if uri.starts_with("launch:") {
                dictionary! {
                    "S" => "Launch",
                    "F" => Object::string_literal(uri.strip_prefix("launch:").unwrap()),
                }
            } else {
                dictionary! {
                    "S" => "URI",
                    "URI" => Object::string_literal(*uri),
                }
            };
            annots.push(Object::Reference(document.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Link",
                "Rect" => Object::Array(
                    rect.iter().map(|v| Object::Integer(*v)).collect(),
                ),
                "A" => action,
            })));
        }
        if let Ok(Object::Dictionary(dict)) =
            document.get_object_mut(first_page)
        {
            dict.set("Annots", Object::Array(annots));
        }
        document.save(path).expect("save fixture pdf");
    }

    #[test]
    fn keeps_openable_and_flags_dead_links() {
        let tmp = tempdir("keep-flag");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let pdf = tmp.join("gate.pdf");
        let obs_ok = format!(
            "obsidian://open?vault=v&file={}",
            super::super::note_snapshot::percent_encode("notes/hello.md")
        );
        pdf_with_links(
            &pdf,
            &[
                ("https://example.test/a", [10, 700, 100, 720]),
                (obs_ok.as_str(), [10, 680, 100, 700]),
                ("goto:bob-link-1", [10, 660, 100, 680]),
                ("relative/path.md", [10, 640, 100, 660]),
                ("ftp://files.example/a", [10, 620, 100, 640]),
                ("gotor:other.pdf", [10, 600, 100, 620]),
                ("launch:run.sh", [10, 580, 100, 600]),
            ],
            &[("bob-link-1", 1)],
        );
        let ctx = GateContext::for_vault(&vault);
        let stats = inspect(&pdf, &ctx).expect("inspect");
        assert_eq!(stats.ok_uri, 1, "https kept");
        assert_eq!(stats.obsidian_open, 1, "existing vault file kept");
        assert_eq!(stats.goto_ok, 1, "existing dest kept");
        assert_eq!(stats.violations.len(), 4, "{:?}", stats.violations);
        let classes: Vec<_> =
            stats.violations.iter().map(|f| f.class.clone()).collect();
        assert!(classes.contains(&LinkClass::SchemeLess));
        assert!(classes.contains(&LinkClass::UnknownScheme));
        assert!(classes.contains(&LinkClass::GotoR));
        assert!(classes.contains(&LinkClass::Launch));
    }

    #[test]
    fn bob_ref_resolves_from_the_vault_lookup() {
        let tmp = tempdir("bob-ref");
        let vault = tmp.join("vault");
        fs::create_dir_all(vault.join("ref/chat")).expect("ref dir");
        let bytes = b"# Weekly\n";
        let digest = super::super::source_store::sha256_hex(bytes);
        let hash12 = digest[..12].to_string();
        let store =
            vault.join(format!(".bob/ref-sources/chat/weekly--{hash12}"));
        fs::create_dir_all(&store).expect("store");
        fs::write(store.join("source.md"), bytes).expect("source.md");
        let catalog = format!(
            r#"{{"version":1,"captured_at":"2026-01-01T00:00:00Z","route":"markdown","source":{{"sha256":"{digest}","bytes":{},"origin":"/tmp/weekly.md"}},"pdf":{{"path":"lib/chat/weekly.pdf","sha256":"aa"}},"renderer":{{"bob":"test","pandoc":"test"}},"blocks":[]}}"#,
            bytes.len()
        );
        fs::write(store.join("code.json"), catalog).expect("code.json");
        fs::write(
            vault.join("ref/chat/weekly.md"),
            format!(
                "---\ntype: \"[[ref]]\"\nid: weekly\nref_type: chat\ntitle: Weekly\nsource_markdown: .bob/ref-sources/chat/weekly--{hash12}/source.md\n---\n# Weekly\n"
            ),
        )
        .expect("note");
        let uri = format!("obsidian://bob-ref?src={hash12}&id=weekly");
        let pdf = tmp.join("bob-ref.pdf");
        pdf_with_links(&pdf, &[(uri.as_str(), [10, 700, 100, 720])], &[]);
        let ctx = GateContext::for_vault(&vault);
        let stats = inspect(&pdf, &ctx).expect("inspect bob-ref");
        assert_eq!(stats.bob_ref, 1, "{stats:?}");
        assert!(stats.violations.is_empty());

        let dead = tmp.join("dead-ref.pdf");
        pdf_with_links(
            &dead,
            &[(
                "obsidian://bob-ref?src=ffffffffffff&id=missing",
                [10, 700, 100, 720],
            )],
            &[],
        );
        let dead_stats = inspect(&dead, &ctx).expect("inspect missing");
        assert_eq!(dead_stats.bob_ref, 0);
        assert_eq!(dead_stats.violations.len(), 1);
        assert_eq!(dead_stats.violations[0].class, LinkClass::UnknownScheme);
    }

    #[test]
    fn render_gate_accepts_a_carried_destination_from_this_render() {
        let tmp = tempdir("carried-destination");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let relative = PathBuf::from(
            "_generated/ref-files/chat/reading--123456789abc/reports/sibling.md",
        );
        let uri = format!(
            "obsidian://open?vault=v&file={}",
            super::super::note_snapshot::percent_encode(
                &relative.to_string_lossy()
            )
        );
        let pdf = tmp.join("carried.pdf");
        pdf_with_links(&pdf, &[(uri.as_str(), [10, 700, 100, 720])], &[]);
        let ctx =
            GateContext::for_render(&vault, std::slice::from_ref(&relative));
        let stats = inspect(&pdf, &ctx).expect("inspect carried link");
        assert_eq!(stats.obsidian_open, 1);
        assert!(stats.violations.is_empty());
    }

    #[test]
    fn strip_keeps_text_and_catalog_matches() {
        let tmp = tempdir("strip");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let pdf = tmp.join("strip.pdf");
        let obs_ok = format!(
            "obsidian://open?vault=v&file={}",
            super::super::note_snapshot::percent_encode("notes/hello.md")
        );
        pdf_with_links(
            &pdf,
            &[
                ("https://example.test/keep", [10, 700, 100, 720]),
                (obs_ok.as_str(), [10, 680, 100, 700]),
                ("relative/dead.md", [10, 660, 100, 680]),
            ],
            &[],
        );
        let ctx = GateContext::for_vault(&vault);
        let outcome = gate_and_strip(&pdf, &ctx).expect("strip");
        assert_eq!(outcome.removed.len(), 1);
        assert_eq!(outcome.removed[0].uri, "relative/dead.md");
        assert_eq!(outcome.stats.ok_uri, 1);
        assert_eq!(outcome.stats.obsidian_open, 1);
        // Catalog filtering keeps copy equal to click.
        let links = vec![
            super::super::code_catalog::CatalogLink {
                n: 1,
                url: "https://example.test/keep".to_string(),
                text: "keep".to_string(),
                title: None,
                autolink: false,
                context: None,
                section: None,
                page: None,
                page_source: None,
            },
            super::super::code_catalog::CatalogLink {
                n: 2,
                url: "relative/dead.md".to_string(),
                text: "dead".to_string(),
                title: None,
                autolink: false,
                context: None,
                section: None,
                page: None,
                page_source: None,
            },
        ];
        let kept = filter_catalog(links, &outcome.removed);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].url, "https://example.test/keep");
        // Stripped PDF still inspects clean with positive counts.
        let again = assert_gate_clean(&pdf, &ctx, 2);
        assert_eq!(again.total_ok(), 2);
    }

    #[test]
    fn missing_obsidian_and_goto_are_violations() {
        let tmp = tempdir("missing");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let pdf = tmp.join("missing.pdf");
        pdf_with_links(
            &pdf,
            &[
                (
                    "obsidian://open?vault=v&file=notes%2Fgone.md",
                    [10, 700, 100, 720],
                ),
                ("goto:bob-link-9", [10, 680, 100, 700]),
            ],
            &[("bob-link-1", 1)],
        );
        let ctx = GateContext::for_vault(&vault);
        let stats = inspect(&pdf, &ctx).expect("inspect");
        assert_eq!(stats.violations.len(), 2);
        assert!(stats
            .violations
            .iter()
            .all(|f| f.class == LinkClass::GotoMissing));
    }

    #[test]
    fn stamp_save_preserves_gate_kept_annotations() {
        // The marker stamp rewrites the PDF without touching link
        // annotations; a second save (what stamping does) must keep the
        // gate-kept URIs and destinations.
        let tmp = tempdir("stamp-preserve");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let pdf = tmp.join("stamp.pdf");
        let obs_ok = format!(
            "obsidian://open?vault=v&file={}",
            super::super::note_snapshot::percent_encode("notes/hello.md")
        );
        pdf_with_links(
            &pdf,
            &[
                ("https://example.test/keep", [10, 700, 100, 720]),
                (obs_ok.as_str(), [10, 680, 100, 700]),
                ("goto:bob-link-1", [10, 660, 100, 680]),
            ],
            &[("bob-link-1", 1)],
        );
        let ctx = GateContext::for_vault(&vault);
        let before = assert_gate_clean(&pdf, &ctx, 3);
        assert_eq!(before.total_ok(), 3);
        // Simulate the stamp's save/reload round-trip.
        let stamped = tmp.join("stamped.pdf");
        let mut document = Document::load(&pdf).expect("load gated pdf");
        document.save(&stamped).expect("re-save like stamp");
        let after = assert_gate_clean(&stamped, &ctx, 3);
        assert_eq!(after.total_ok(), 3);
        assert_eq!(after.ok_uri, before.ok_uri);
        assert_eq!(after.obsidian_open, before.obsidian_open);
        assert_eq!(after.goto_ok, before.goto_ok);
    }
}
