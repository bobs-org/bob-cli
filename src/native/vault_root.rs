//! Vault-root identity: the one untyped, parentless, taskless hub.
//!
//! The vault root is the exact vault-relative path `root.md`
//! (`/`-normalized) in every repo. Never resolve it by basename: the
//! unique-basename fallback would pick the
//! `_generated/tag_pages/topic/root.md` tag page. Name things
//! `vault_root` in Rust (see `decisions:vault-root-is-path-canonical`).

/// Stem of the vault root note.
pub(crate) const VAULT_ROOT_STEM: &str = "root";
/// Exact vault-relative path of the vault root note.
pub(crate) const VAULT_ROOT_PATH: &str = "root.md";
/// Legacy vault-root stem, accepted only by the temporary periods problems
/// allowance; task bob-cli-tm removes both once a published release
/// contains `cli-root`.
pub(crate) const LEGACY_VAULT_ROOT_STEM: &str = "org";

/// Exact-match identity after separator normalization. `sub/root.md`
/// and the tag-page namesake never match.
pub(crate) fn is_vault_root_path(relative: &str) -> bool {
    let mut normalized = relative.replace('\\', "/");
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_owned();
    }
    normalized == VAULT_ROOT_PATH
}

/// The vault-root capture route (`root`), whatever `root.md`'s
/// frontmatter says. Case-insensitive, like the bank hub route.
pub(crate) fn is_vault_root_route(route: &str) -> bool {
    route.eq_ignore_ascii_case(VAULT_ROOT_STEM)
}

/// Wikilink or CLI parent target that names the vault root (`root` or
/// `root.md`) with no folder. Nested `sub/root` never matches, so unique
/// basename fallback cannot steal a tag page or nested namesake.
pub(crate) fn is_vault_root_link_target(target: &str) -> bool {
    let mut normalized = target.replace('\\', "/");
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_owned();
    }
    if normalized.contains('/') {
        return false;
    }
    normalized
        .strip_suffix(".md")
        .or_else(|| normalized.strip_suffix(".MD"))
        .unwrap_or(&normalized)
        .eq_ignore_ascii_case(VAULT_ROOT_STEM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_root_path_is_exact() {
        assert!(is_vault_root_path("root.md"));
        assert!(is_vault_root_path("./root.md"));
        assert!(is_vault_root_path("root.md".replace('/', "\\").as_str()));
        assert!(!is_vault_root_path("sub/root.md"));
        assert!(!is_vault_root_path("_generated/tag_pages/topic/root.md"));
        assert!(!is_vault_root_path("org.md"));
        assert!(!is_vault_root_path("root"));
    }

    #[test]
    fn vault_root_route_is_case_insensitive() {
        assert!(is_vault_root_route("root"));
        assert!(is_vault_root_route("ROOT"));
        assert!(is_vault_root_route("Root"));
        assert!(!is_vault_root_route("bank"));
        assert!(!is_vault_root_route("org"));
    }

    #[test]
    fn vault_root_link_target_is_exact_stem() {
        assert!(is_vault_root_link_target("root"));
        assert!(is_vault_root_link_target("ROOT"));
        assert!(is_vault_root_link_target("root.md"));
        assert!(is_vault_root_link_target("./root.md"));
        assert!(!is_vault_root_link_target("sub/root"));
        assert!(!is_vault_root_link_target("sub/root.md"));
        assert!(!is_vault_root_link_target("org"));
    }
}
