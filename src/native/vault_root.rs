//! Vault-root identity: the one untyped, parentless, taskless hub.
//!
//! The vault root is the exact top-level path `<root_file>.md` (`/`-normalized),
//! named by `vault.root_file` in `config.yml` (`root` by default). Never
//! resolve it by basename: the unique-basename fallback would pick a nested
//! namesake or tag page. Name things `vault_root` in Rust.

use std::sync::OnceLock;

use super::config::{self, ConfigError};

#[cfg(test)]
use std::{cell::Cell, collections::HashMap, sync::Mutex};

/// Legacy vault-root stem, accepted only by the temporary periods problems
/// allowance; task bob-cli-tm removes both once a published release
/// contains `cli-root`.
pub(crate) const LEGACY_VAULT_ROOT_STEM: &str = "org";

struct VaultRootIdentity {
    stem: String,
    path: String,
    label: String,
}

impl VaultRootIdentity {
    fn from_stem(stem: &str) -> Self {
        Self {
            stem: stem.to_owned(),
            path: format!("{stem}.md"),
            label: display_label(stem),
        }
    }
}

/// Humanized display label for a vault-root stem (`root` -> `Root`,
/// `life` -> `Life`, `my_life` -> `My life`).
pub(crate) fn display_label(stem: &str) -> String {
    let mut words = String::new();
    let mut last_space = true;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            words.push(ch);
            last_space = false;
        } else if !last_space {
            words.push(' ');
            last_space = true;
        }
    }
    let trimmed = words.trim();
    let mut chars = trimmed.chars();
    match chars.next() {
        None => stem.to_owned(),
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
    }
}

#[cfg(not(test))]
static PROCESS_IDENTITY: OnceLock<VaultRootIdentity> = OnceLock::new();

#[cfg(test)]
static DEFAULT_IDENTITY: OnceLock<VaultRootIdentity> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_IDENTITY: Cell<Option<&'static VaultRootIdentity>> =
        const { Cell::new(None) };
}

/// Validate `vault.root_file` from config and seal the process-wide vault-root
/// identity once. Under `cfg(test)` this never reads the developer's config.
pub(crate) fn init_from_config() -> Result<(), ConfigError> {
    #[cfg(not(test))]
    {
        let configured = config::load_vault_root_file(&config::config_path())?;
        let stem = configured
            .as_deref()
            .unwrap_or(config::vault::DEFAULT_ROOT_FILE);
        let _ = PROCESS_IDENTITY.set(VaultRootIdentity::from_stem(stem));
    }
    Ok(())
}

fn current() -> &'static VaultRootIdentity {
    #[cfg(not(test))]
    {
        PROCESS_IDENTITY.get_or_init(|| {
            let configured =
                config::load_vault_root_file(&config::config_path())
                    .ok()
                    .flatten();
            let stem = configured
                .as_deref()
                .unwrap_or(config::vault::DEFAULT_ROOT_FILE);
            VaultRootIdentity::from_stem(stem)
        })
    }
    #[cfg(test)]
    {
        TEST_IDENTITY.with(|slot| {
            slot.get().unwrap_or_else(|| {
                DEFAULT_IDENTITY.get_or_init(|| {
                    VaultRootIdentity::from_stem(
                        config::vault::DEFAULT_ROOT_FILE,
                    )
                })
            })
        })
    }
}

/// Scoped, thread-local vault-root override for unit tests. Restores the
/// previous effective override on drop.
#[cfg(test)]
pub(crate) struct TestVaultRootGuard {
    previous: Option<&'static VaultRootIdentity>,
}

#[cfg(test)]
impl TestVaultRootGuard {
    pub(crate) fn set(stem: &str) -> Self {
        assert!(
            config::vault::is_valid_root_file(stem),
            "test vault root stem must be valid: {stem:?}"
        );
        static INTERNED: OnceLock<
            Mutex<HashMap<String, &'static VaultRootIdentity>>,
        > = OnceLock::new();
        let table = INTERNED.get_or_init(|| Mutex::new(HashMap::new()));
        let identity = {
            let mut guard = table
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard.entry(stem.to_owned()).or_insert_with(|| {
                Box::leak(Box::new(VaultRootIdentity::from_stem(stem)))
            })
        };
        let previous = TEST_IDENTITY.with(|slot| slot.replace(Some(identity)));
        Self { previous }
    }
}

#[cfg(test)]
impl Drop for TestVaultRootGuard {
    fn drop(&mut self) {
        TEST_IDENTITY.with(|slot| slot.set(self.previous));
    }
}

/// Stem of the configured vault-root note (default `"root"`).
pub(crate) fn stem() -> &'static str {
    &current().stem
}

/// Exact vault-relative path of the configured vault-root note (default
/// `"root.md"`).
pub(crate) fn path() -> &'static str {
    &current().path
}

/// Display label of the configured vault-root note (default `"Root"`,
/// `"life"` -> `"Life"`).
pub(crate) fn label() -> &'static str {
    &current().label
}

/// Exact-match identity after separator normalization. Nested namesakes
/// (`sub/<stem>.md`) and generated tag pages never match.
pub(crate) fn is_vault_root_path(relative: &str) -> bool {
    let mut normalized = relative.replace('\\', "/");
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_owned();
    }
    normalized == path()
}

/// The vault-root capture route, whatever the file's frontmatter says.
/// Case-insensitive, like the bank hub route.
pub(crate) fn is_vault_root_route(route: &str) -> bool {
    route.eq_ignore_ascii_case(stem())
}

/// Wikilink or CLI parent target that names the vault root (`<stem>` or
/// `<stem>.md`) with no folder. Nested `sub/<stem>` never matches, so unique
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
        .eq_ignore_ascii_case(stem())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_root_path_is_exact() {
        assert_eq!(stem(), "root");
        assert_eq!(path(), "root.md");
        assert_eq!(label(), "Root");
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

    #[test]
    fn scoped_override_switches_identity_and_restores_on_drop() {
        assert_eq!(stem(), "root");
        {
            let _life = TestVaultRootGuard::set("life");
            assert_eq!(stem(), "life");
            assert_eq!(path(), "life.md");
            assert_eq!(label(), "Life");
            assert!(is_vault_root_path("life.md"));
            assert!(is_vault_root_path("./life.md"));
            assert!(!is_vault_root_path("sub/life.md"));
            assert!(!is_vault_root_path("root.md"));
            assert!(is_vault_root_route("LIFE"));
            assert!(!is_vault_root_route("root"));
            assert!(is_vault_root_link_target("life"));
            assert!(is_vault_root_link_target("LIFE.MD"));
            assert!(!is_vault_root_link_target("sub/life.md"));
            assert!(!is_vault_root_link_target("root"));

            {
                let _nested = TestVaultRootGuard::set("my_life");
                assert_eq!(stem(), "my_life");
                assert_eq!(path(), "my_life.md");
                assert_eq!(label(), "My life");
            }
            assert_eq!(stem(), "life");
        }
        assert_eq!(stem(), "root");
        assert_eq!(display_label("top-1"), "Top 1");
    }
}
