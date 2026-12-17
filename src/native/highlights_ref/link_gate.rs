//! Post-render link gate for every bob-rendered PDF.
//!
//! [`GateContext`] carries the vault root, the current render's expected
//! vault-relative paths (carry plan plus bound companion audio), and an
//! optional reference lookup so the same classifier serves renders and
//! `bob ref doctor` without a render. [`inspect`] is the read-only check,
//! [`gate_and_strip`] removes offending annotations in production, and
//! [`filter_catalog`] drops matching catalog entries so copy equals click.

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

impl LinkClass {
    pub(crate) fn is_ok(&self) -> bool {
        matches!(
            self,
            Self::OkUri | Self::ObsidianOpen | Self::GotoOk | Self::BobRef
        )
    }

    #[cfg(test)]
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
/// paths this render will install after the gate: the carry plan and the
/// bound companion-audio Play target. `reference_resolves` overrides
/// the vault lookup for `obsidian://bob-ref` links; `None` uses the
/// read-only reference index.
pub(crate) struct GateContext<'a> {
    pub(crate) vault_root: &'a Path,
    pub(crate) carry_rel_paths: &'a [PathBuf],
    pub(crate) reference_resolves:
        Option<&'a dyn Fn(Option<&str>, Option<&str>) -> bool>,
    lookup: OnceCell<super::local_links::reference::Lookup>,
    notes: OnceCell<crate::native::vault_links::NoteIndex>,
}

impl<'a> GateContext<'a> {
    pub(crate) fn for_vault(vault_root: &'a Path) -> Self {
        static EMPTY: &[PathBuf] = &[];
        Self {
            vault_root,
            carry_rel_paths: EMPTY,
            reference_resolves: None,
            lookup: OnceCell::new(),
            notes: OnceCell::new(),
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
            notes: OnceCell::new(),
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

    fn vault_name(&self) -> Option<&str> {
        self.vault_root.file_name().and_then(|name| name.to_str())
    }

    fn unique_note(&self, name: &str) -> bool {
        let index = self.notes.get_or_init(|| {
            crate::native::vault_links::resolver_visible_markdown(
                self.vault_root,
            )
            .map(crate::native::vault_links::NoteIndex::from_paths)
            .unwrap_or_default()
        });
        index.basename_candidates(name).len() == 1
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

impl GateStats {
    #[cfg(test)]
    pub(crate) fn total_ok(&self) -> usize {
        self.ok_uri + self.obsidian_open + self.goto_ok + self.bob_ref
    }

    pub(crate) fn has_violations(&self) -> bool {
        !self.violations.is_empty()
    }

    pub(crate) fn is_ok(&self) -> bool {
        !self.has_violations()
    }
}

/// Outcome of a production strip.
#[derive(Debug, Clone)]
pub(crate) struct GateOutcome {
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

/// Vault-relative `file=` path from an `obsidian://open` URI, if any.
pub(crate) fn rel_path_from_open_uri(uri: &str) -> Option<PathBuf> {
    let after = uri.split_once('?')?.1;
    let encoded = query_param(after, "file")?;
    let decoded = percent_decode(encoded);
    let rel = decoded.split_once('#').map_or(decoded.as_str(), |(p, _)| p);
    if rel.is_empty() {
        None
    } else {
        Some(PathBuf::from(rel))
    }
}

fn is_in_vault_file(vault_root: &Path, rel: &Path) -> bool {
    if rel.as_os_str().is_empty() || rel.is_absolute() {
        return false;
    }
    if rel.components().any(|component| {
        !matches!(component, Component::Normal(_) | Component::CurDir)
    }) {
        return false;
    }
    if has_dot_component(&rel.to_string_lossy()) {
        return false;
    }
    let joined = vault_root.join(rel);
    let Ok(canon) = std::fs::canonicalize(&joined) else {
        return false;
    };
    if !canon.is_file() {
        return false;
    }
    let Ok(vault_canon) = std::fs::canonicalize(vault_root) else {
        return false;
    };
    let Ok(inside) = canon.strip_prefix(&vault_canon) else {
        return false;
    };
    !has_dot_component(&inside.to_string_lossy())
}

fn with_markdown_extension(rel: &Path) -> Option<PathBuf> {
    let name = rel.to_string_lossy();
    if name.is_empty() || name.to_ascii_lowercase().ends_with(".md") {
        None
    } else {
        let mut os = rel.as_os_str().to_os_string();
        os.push(".md");
        Some(PathBuf::from(os))
    }
}

fn names_other_vault(query: &str, ctx: &GateContext<'_>) -> bool {
    let Some(encoded) = query_param(query, "vault") else {
        return false;
    };
    let named = percent_decode(encoded);
    let Some(ours) = ctx.vault_name() else {
        return false;
    };
    !named.is_empty() && named != ours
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
    if names_other_vault(after, ctx) {
        return LinkClass::OkUri;
    }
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
    if is_in_vault_file(ctx.vault_root, &rel_path) {
        return LinkClass::ObsidianOpen;
    }
    // Hand-written forms Obsidian opens: a vault path missing `.md`
    // (including names that already contain a dot, such as
    // `notes/release.2` → `notes/release.2.md`), or a bare note name
    // that uniquely matches one vault note.
    if let Some(with_md) = with_markdown_extension(&rel_path)
        && (ctx.carry_rel_paths.contains(&with_md)
            || is_in_vault_file(ctx.vault_root, &with_md))
    {
        return LinkClass::ObsidianOpen;
    }
    if !rel.contains('/') && ctx.unique_note(rel) {
        return LinkClass::ObsidianOpen;
    }
    LinkClass::GotoMissing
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

/// PDF-derived facts for one link annotation. Vault-dependent
/// classification (`obsidian://open`, `obsidian://bob-ref`) happens later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfLinkFact {
    pub page: u32,
    pub uri: String,
    pub action: PdfLinkAction,
    pub dest_exists: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PdfLinkAction {
    Uri,
    Goto,
    GotoR,
    Launch,
    Unknown,
}

impl PdfLinkAction {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Uri => "uri",
            Self::Goto => "goto",
            Self::GotoR => "gotor",
            Self::Launch => "launch",
            Self::Unknown => "unknown",
        }
    }

    pub(crate) fn from_label(label: &str) -> Option<Self> {
        match label {
            "uri" => Some(Self::Uri),
            "goto" => Some(Self::Goto),
            "gotor" => Some(Self::GotoR),
            "launch" => Some(Self::Launch),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

fn dest_exists_named(
    dest: &str,
    display: &str,
    dests: &BTreeMap<String, u32>,
) -> bool {
    dest == "page"
        || dests.contains_key(dest)
        || dests.contains_key(display)
        || display
            .strip_prefix('#')
            .is_some_and(|name| dests.contains_key(name))
}

fn fact_from_raw(
    raw: &RawAnnotation,
    dests: &BTreeMap<String, u32>,
) -> PdfLinkFact {
    match &raw.kind {
        RawKind::Uri { uri } => {
            let dest_exists = uri.strip_prefix('#').is_some_and(|name| {
                dests.contains_key(name) || dests.contains_key(uri)
            });
            PdfLinkFact {
                page: raw.page,
                uri: uri.clone(),
                action: PdfLinkAction::Uri,
                dest_exists,
            }
        }
        RawKind::Goto { dest, display } | RawKind::Dest { dest, display } => {
            PdfLinkFact {
                page: raw.page,
                uri: display.clone(),
                action: PdfLinkAction::Goto,
                dest_exists: dest_exists_named(dest, display, dests),
            }
        }
        RawKind::GotoR { detail } => PdfLinkFact {
            page: raw.page,
            uri: detail.clone(),
            action: PdfLinkAction::GotoR,
            dest_exists: false,
        },
        RawKind::Launch { detail } => PdfLinkFact {
            page: raw.page,
            uri: detail.clone(),
            action: PdfLinkAction::Launch,
            dest_exists: false,
        },
        RawKind::UnknownAction { name } => PdfLinkFact {
            page: raw.page,
            uri: name.clone(),
            action: PdfLinkAction::Unknown,
            dest_exists: false,
        },
    }
}

/// Load link annotations without classifying vault-dependent classes.
pub(crate) fn extract_link_facts(
    pdf_path: &Path,
) -> Result<Vec<PdfLinkFact>, String> {
    let document = Document::load(pdf_path)
        .map_err(|e| format!("read PDF {}: {e}", pdf_path.display()))?;
    let dests = pdf_dests::named_dest_pages(&document);
    Ok(collect_annotations(&document)
        .iter()
        .map(|raw| fact_from_raw(raw, &dests))
        .collect())
}

/// Classify one cached or freshly extracted PDF fact against the vault.
pub(crate) fn classify_fact(
    fact: &PdfLinkFact,
    ctx: &GateContext<'_>,
) -> GateFinding {
    let class = match fact.action {
        PdfLinkAction::GotoR => LinkClass::GotoR,
        PdfLinkAction::Launch => LinkClass::Launch,
        PdfLinkAction::Unknown => LinkClass::UnknownScheme,
        PdfLinkAction::Goto => {
            if fact.dest_exists {
                LinkClass::GotoOk
            } else {
                LinkClass::GotoMissing
            }
        }
        PdfLinkAction::Uri => {
            if fact.uri.starts_with('#') {
                if fact.dest_exists {
                    LinkClass::GotoOk
                } else {
                    LinkClass::GotoMissing
                }
            } else {
                classify_uri(&fact.uri, ctx, &BTreeMap::new())
            }
        }
    };
    GateFinding {
        uri: fact.uri.clone(),
        page: fact.page,
        class,
    }
}

pub(crate) fn stats_from_facts(
    facts: &[PdfLinkFact],
    ctx: &GateContext<'_>,
) -> GateStats {
    let mut stats = GateStats::default();
    for fact in facts {
        let finding = classify_fact(fact, ctx);
        if finding.class.is_ok() {
            match finding.class {
                LinkClass::OkUri => stats.ok_uri += 1,
                LinkClass::ObsidianOpen => stats.obsidian_open += 1,
                LinkClass::GotoOk => stats.goto_ok += 1,
                LinkClass::BobRef => stats.bob_ref += 1,
                _ => {}
            }
        } else {
            stats.violations.push(finding);
        }
    }
    stats
}

/// Read-only classification shared with `bob ref doctor`.
pub(crate) fn inspect(
    pdf_path: &Path,
    ctx: &GateContext<'_>,
) -> Result<GateStats, String> {
    Ok(stats_from_facts(&extract_link_facts(pdf_path)?, ctx))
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
        if finding.class.is_ok() {
            match finding.class {
                LinkClass::OkUri => stats.ok_uri += 1,
                LinkClass::ObsidianOpen => stats.obsidian_open += 1,
                LinkClass::GotoOk => stats.goto_ok += 1,
                LinkClass::BobRef => stats.bob_ref += 1,
                _ => {}
            }
        } else {
            bad.entry(raw.page).or_default().insert(raw.index);
            removed.push(finding.clone());
            stats.violations.push(finding);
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
/// Matching uses [`super::pdf_links::same_uri`] so spaces and non-ASCII
/// percent-encoding still drop the catalog entry.
pub(crate) fn filter_catalog(
    links: Vec<super::code_catalog::CatalogLink>,
    removed: &[GateFinding],
) -> Vec<super::code_catalog::CatalogLink> {
    if removed.is_empty() {
        return links;
    }
    links
        .into_iter()
        .filter(|link| {
            !removed.iter().any(|finding| {
                super::pdf_links::same_uri(&link.url, &finding.uri)
            })
        })
        .collect()
}

/// Production strip, or fail the render in tests so a finding cannot hide.
pub(crate) fn apply_gate(
    pdf_path: &Path,
    ctx: &GateContext<'_>,
) -> Result<Vec<GateFinding>, String> {
    if cfg!(test) {
        let stats = inspect(pdf_path, ctx)?;
        if !stats.is_ok() {
            let detail = stats
                .violations
                .iter()
                .map(|f| format!("{} (p. {})", f.uri, f.page))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "link gate found {} violation(s): {detail}",
                stats.violations.len()
            ));
        }
        Ok(Vec::new())
    } else {
        let outcome = gate_and_strip(pdf_path, ctx)?;
        if outcome.stats.has_violations() {
            emit_removed(&outcome.removed);
        }
        Ok(outcome.removed)
    }
}

/// Gate a bob-rendered capture PDF. Direct third-party PDFs (`kind=pdf`)
/// stay byte-exact. Test builds fail the render on a finding; production
/// strips and warns.
pub(crate) fn gate_capture_pdf(
    pdf_path: &Path,
    kind: Option<&str>,
    vault_root: &Path,
) -> Result<Vec<GateFinding>, String> {
    if kind == Some("pdf") {
        return Ok(Vec::new());
    }
    gate_rendered_pdf(pdf_path, vault_root)
}

/// Gate any bob-rendered PDF (web collections, dossiers, ingest) with a
/// vault context. Missing files are a no-op. Routes through [`apply_gate`]
/// so tests fail closed and production strips.
pub(crate) fn gate_rendered_pdf(
    pdf_path: &Path,
    vault_root: &Path,
) -> Result<Vec<GateFinding>, String> {
    if !pdf_path.is_file() {
        return Ok(Vec::new());
    }
    let ctx = GateContext::for_vault(vault_root);
    apply_gate(pdf_path, &ctx)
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
        stats.is_ok(),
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

    fn open_uri(vault: &Path, file: &str) -> String {
        let name = vault.file_name().and_then(|n| n.to_str()).unwrap();
        format!(
            "obsidian://open?vault={name}&file={}",
            super::super::note_snapshot::percent_encode(file)
        )
    }

    fn catalog_link(
        n: u32,
        url: &str,
    ) -> super::super::code_catalog::CatalogLink {
        super::super::code_catalog::CatalogLink {
            n,
            url: url.to_string(),
            text: url.to_string(),
            title: None,
            autolink: false,
            context: None,
            section: None,
            page: None,
            page_source: None,
        }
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
        let obs_ok = open_uri(&vault, "notes/hello.md");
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
        let uri = open_uri(&vault, &relative.to_string_lossy());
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
        let obs_ok = open_uri(&vault, "notes/hello.md");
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
                    "obsidian://open?vault=vault&file=notes%2Fgone.md",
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
        let obs_ok = open_uri(&vault, "notes/hello.md");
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

    #[test]
    fn play_link_survives_when_the_companion_path_is_expected() {
        let tmp = tempdir("play-expected");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let relative = PathBuf::from("lib/listen/episode.mp3");
        let uri = open_uri(&vault, &relative.to_string_lossy());
        let pdf = tmp.join("play.pdf");
        pdf_with_links(&pdf, &[(uri.as_str(), [10, 700, 100, 720])], &[]);
        let missing = GateContext::for_vault(&vault);
        let stripped = inspect(&pdf, &missing).expect("inspect missing audio");
        assert_eq!(stripped.violations.len(), 1);
        assert_eq!(stripped.violations[0].class, LinkClass::GotoMissing);

        let ctx =
            GateContext::for_render(&vault, std::slice::from_ref(&relative));
        let stats = inspect(&pdf, &ctx).expect("inspect expected audio");
        assert_eq!(stats.obsidian_open, 1);
        assert!(stats.is_ok());
    }

    #[test]
    fn direct_pdf_capture_bytes_are_untouched() {
        let tmp = tempdir("direct-pdf");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        let pdf = tmp.join("third-party.pdf");
        pdf_with_links(&pdf, &[("relative/dead.md", [10, 700, 100, 720])], &[]);
        let before = fs::read(&pdf).expect("read fixture");
        let skipped =
            gate_capture_pdf(&pdf, Some("pdf"), &vault).expect("skip");
        assert!(skipped.is_empty());
        assert_eq!(fs::read(&pdf).expect("reread skipped"), before);

        let article = tmp.join("article.pdf");
        fs::copy(&pdf, &article).expect("copy");
        let err = gate_capture_pdf(&article, Some("article"), &vault)
            .expect_err("test builds fail the render");
        assert!(err.contains("violation"), "{err}");
        assert_eq!(
            fs::read(&article).expect("reread gated"),
            before,
            "a test-build finding leaves the fixture untouched"
        );
        let ctx = GateContext::for_vault(&vault);
        let outcome = gate_and_strip(&article, &ctx).expect("production strip");
        assert_eq!(outcome.removed.len(), 1);
        assert_ne!(fs::read(&article).expect("reread stripped"), before);
    }

    #[test]
    fn dotted_note_names_resolve_and_escapes_are_rejected() {
        let tmp = tempdir("dotted-escape");
        let vault = vault_with_note(&tmp, "notes/release.2.md");
        fs::write(vault.join("notes/hello.md"), "# Hello\n").expect("hello");
        let outside = tmp.join("outside");
        fs::create_dir_all(&outside).expect("outside");
        fs::write(outside.join("test.md"), "# Outside\n")
            .expect("outside note");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, vault.join("exit"))
                .expect("escaping directory symlink");
        }
        let dotted = open_uri(&vault, "notes/release.2");
        let traversal = open_uri(&vault, "../outside/test.md");
        #[cfg(unix)]
        let escaped = open_uri(&vault, "exit/test.md");
        let hidden = open_uri(&vault, "notes/.hidden.md");
        fs::write(vault.join("notes/.hidden.md"), "# Hidden\n")
            .expect("hidden");
        let mut uris = vec![
            (dotted.as_str(), [10, 700, 100, 720]),
            (traversal.as_str(), [10, 680, 100, 700]),
            (hidden.as_str(), [10, 640, 100, 660]),
        ];
        #[cfg(unix)]
        uris.push((escaped.as_str(), [10, 660, 100, 680]));
        let pdf = tmp.join("escape.pdf");
        pdf_with_links(&pdf, &uris, &[]);
        let ctx = GateContext::for_vault(&vault);
        let stats = inspect(&pdf, &ctx).expect("inspect dotted");
        assert_eq!(stats.obsidian_open, 1, "release.2.md kept: {stats:?}");
        assert!(
            stats.violations.iter().any(|f| f.uri.contains("outside")
                && f.class == LinkClass::GotoMissing),
            "parent traversal stripped: {:?}",
            stats.violations
        );
        assert!(
            stats.violations.iter().any(|f| f.uri.contains(".hidden")
                && f.class == LinkClass::GotoMissing),
            "hidden path stripped: {:?}",
            stats.violations
        );
        #[cfg(unix)]
        assert!(
            stats
                .violations
                .iter()
                .any(|f| f.uri.contains("exit")
                    && f.class == LinkClass::GotoMissing),
            "directory symlink escape stripped: {:?}",
            stats.violations
        );
    }

    #[test]
    fn handwritten_obsidian_open_forms_resolve_like_obsidian() {
        let tmp = tempdir("handwritten-open");
        let vault = vault_with_note(&tmp, "notes/hello.md");
        fs::write(vault.join("unique.md"), "# Unique\n").expect("unique");
        fs::create_dir_all(vault.join("nested")).expect("nested");
        fs::write(vault.join("nested/only.md"), "# Only\n").expect("only");
        fs::create_dir_all(vault.join("a")).expect("a");
        fs::create_dir_all(vault.join("b")).expect("b");
        fs::write(vault.join("a/dup.md"), "# A\n").expect("dup a");
        fs::write(vault.join("b/dup.md"), "# B\n").expect("dup b");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                vault.join("notes/hello.md"),
                vault.join("notes/alias.md"),
            )
            .expect("in-vault symlink");
        }

        let without_md = open_uri(&vault, "notes/hello");
        let unique = open_uri(&vault, "unique");
        let unique_md = open_uri(&vault, "unique.md");
        let only = open_uri(&vault, "only");
        let other_vault =
            "obsidian://open?vault=OtherVault&file=notes%2Fmissing.md";
        let dead = open_uri(&vault, "notes/gone.md");
        let ambiguous = open_uri(&vault, "dup");
        #[cfg(unix)]
        let alias = open_uri(&vault, "notes/alias.md");
        let mut uris = vec![
            (without_md.as_str(), [10, 700, 100, 720]),
            (unique.as_str(), [10, 680, 100, 700]),
            (unique_md.as_str(), [10, 660, 100, 680]),
            (only.as_str(), [10, 560, 100, 580]),
            (other_vault, [10, 640, 100, 660]),
            (dead.as_str(), [10, 620, 100, 640]),
            (ambiguous.as_str(), [10, 600, 100, 620]),
        ];
        #[cfg(unix)]
        uris.push((alias.as_str(), [10, 580, 100, 600]));
        let pdf = tmp.join("handwritten.pdf");
        pdf_with_links(&pdf, &uris, &[]);
        let ctx = GateContext::for_vault(&vault);
        let stats = inspect(&pdf, &ctx).expect("inspect handwritten");
        assert!(stats.obsidian_open >= 4, "{stats:?}");
        assert!(stats.ok_uri >= 1, "other vault kept: {stats:?}");
        let dead_hits: Vec<_> = stats
            .violations
            .iter()
            .filter(|f| f.class == LinkClass::GotoMissing)
            .map(|f| f.uri.as_str())
            .collect();
        assert!(
            dead_hits.iter().any(|uri| uri.contains("gone.md")),
            "dead path stripped: {dead_hits:?}"
        );
        assert!(
            dead_hits.iter().any(|uri| uri.contains("dup")),
            "ambiguous basename stripped: {dead_hits:?}"
        );
        #[cfg(unix)]
        {
            assert!(
                stats.obsidian_open >= 5,
                "in-vault symlink kept: {stats:?}"
            );
        }
    }

    #[test]
    fn filter_catalog_uses_uri_equivalence() {
        let removed = vec![GateFinding {
            uri: "https://example.test/a%20b".to_string(),
            page: 1,
            class: LinkClass::GotoMissing,
        }];
        let links = vec![
            catalog_link(1, "https://example.test/a b"),
            catalog_link(2, "https://example.test/keep"),
            catalog_link(3, "https://example.test/caf%C3%A9"),
        ];
        let kept = filter_catalog(links, &removed);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].url, "https://example.test/keep");
        assert_eq!(kept[1].url, "https://example.test/caf%C3%A9");

        let utf8_removed = vec![GateFinding {
            uri: "https://example.test/café".to_string(),
            page: 1,
            class: LinkClass::UnknownScheme,
        }];
        let utf8_links =
            vec![catalog_link(1, "https://example.test/caf%C3%A9")];
        let utf8_kept = filter_catalog(utf8_links, &utf8_removed);
        assert!(utf8_kept.is_empty(), "{utf8_kept:?}");
    }
}
