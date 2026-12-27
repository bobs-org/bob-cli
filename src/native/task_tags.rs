//! The task tags a capture directive can write.
//!
//! Three tags are reserved and always parse: the clock pair (`#off`, `#on`)
//! and the active agent request tag (`#agent`). Each carries a conflict
//! group: a task holds at most one clock tag and one agent request tag. The
//! retired agent spellings stay reserved against user configuration, but
//! are not writable catalog entries. The vault readers stay in `clock_tags`
//! and `agent_tags`; this table names their spellings instead of repeating
//! them.
//!
//! [`TaskTagCatalog`] is the ordered vocabulary capture resolves task-tag
//! names against: the three reserved built-ins plus `#hide` by default, or
//! the `capture.tags` list ([`TaskTagCatalog::configured`]) when the key is
//! present. Each process builds one catalog at its capture entry point and
//! threads it through the parse options; a `None` options field means
//! [`TaskTagCatalog::builtin_ref`].
//!
//! Grammar 50 writes any catalog tag through one capture directive,
//! `%o:<tag>`; grammar 51 also admits a guarded tag-only edit of an open
//! explicit plus target. The capture language owns that spelling, and
//! `task_tag_policy` owns the resolver's refusals.

use std::sync::LazyLock;

use crate::native::agent_tags::AGENT_TAG;
use crate::native::clock_tags::{OFF_TAG, ON_TAG};
use crate::native::note_tasks::bounded_levenshtein;
use crate::native::pomodoro_homes::Hue;

/// The built-in clock tag `%o:off` writes.
pub(crate) const OFF: &str = "off";

/// The built-in clock tag `%o:on` writes.
pub(crate) const ON: &str = "on";

/// The built-in agent request tag `%o:agent` writes.
pub(crate) const AGENT: &str = "agent";

/// A conflict group: a task holds at most one tag from each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum TaskTagGroup {
    /// `#off` / `#on`: at most one per task.
    Clock,
    /// `#agent`: at most one agent request tag.
    Agent,
}

impl TaskTagGroup {
    /// Stable machine name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Agent => "agent",
        }
    }
}

/// One reserved built-in task tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BuiltinTaskTag {
    /// Canonical name, without `#`.
    pub(crate) name: &'static str,
    /// Canonical Obsidian spelling, `#` included.
    pub(crate) tag: &'static str,
    pub(crate) group: TaskTagGroup,
    /// Draft hue for the tag; `None` paints the muted tag ink.
    pub(crate) hue: Option<Hue>,
    /// One-line menu description.
    pub(crate) description: &'static str,
}

/// The three reserved writable built-ins, in default menu order.
pub(crate) const BUILTIN_TASK_TAGS: [BuiltinTaskTag; 3] = [
    BuiltinTaskTag {
        name: AGENT,
        tag: AGENT_TAG,
        group: TaskTagGroup::Agent,
        hue: Some(Hue::Violet),
        description: "Hand to a SASE agent · links it into today",
    },
    BuiltinTaskTag {
        name: OFF,
        tag: OFF_TAG,
        group: TaskTagGroup::Clock,
        hue: None,
        description: "Keep Pomodoros linked only to this task off the work clock",
    },
    BuiltinTaskTag {
        name: ON,
        tag: ON_TAG,
        group: TaskTagGroup::Clock,
        hue: Some(Hue::Green),
        description:
            "Keep this task on the work clock where its note or type defaults off",
    },
];

/// Whether `name` (no `#`) is reserved against task-type or personal-tag
/// reuse. Current built-ins always parse whatever the configured catalog
/// lists; retired agent names remain reserved but never enter the catalog.
/// Matching ignores ASCII case like catalog lookup.
pub(crate) fn is_reserved(name: &str) -> bool {
    reserved_builtin(name).is_some() || retired_agent_tag(name).is_some()
}

/// Retired request-tag spelling reserved from capture configuration.
pub(crate) fn retired_agent_tag(
    name: &str,
) -> Option<&'static crate::native::agent_tags::AgentRequestTag> {
    crate::native::agent_tags::retired_request_tag(name)
}

/// The reserved built-in named `name`, ignoring ASCII case.
fn reserved_builtin(name: &str) -> Option<&'static BuiltinTaskTag> {
    BUILTIN_TASK_TAGS
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(name))
}

/// `#hide` keeps a task out of walks, plan counts, and pull-in offers;
/// the built-in catalog seeds it ungrouped after the reserved three.
const HIDE: &str = "hide";

/// The one built-in letter accelerator: `agent` claims `a`.
const AGENT_ACCELERATOR: char = 'a';

/// Where a catalog entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TaskTagOrigin {
    /// Bob's built-in default (the key-absent catalog).
    Builtin,
    /// The user's `capture.tags` config.
    Config,
}

impl TaskTagOrigin {
    /// Stable machine name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Config => "config",
        }
    }
}

/// One tag in a [`TaskTagCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTagEntry {
    /// Canonical name, without `#`. Lookup ignores ASCII case; this
    /// spelling is the one Bob writes.
    pub(crate) name: String,
    /// Canonical Obsidian spelling, `#` included.
    pub(crate) tag: String,
    /// One-line menu description.
    pub(crate) description: String,
    /// The letter this tag claims for instant expansion, if any.
    pub(crate) accelerator: Option<char>,
    pub(crate) origin: TaskTagOrigin,
    /// Conflict group; `None` for ungrouped tags, where only an exact
    /// duplicate conflicts.
    pub(crate) group: Option<TaskTagGroup>,
    /// Draft hue; `None` paints the muted tag ink.
    pub(crate) hue: Option<Hue>,
    /// Menu membership. Unlisted entries still parse but are never an
    /// expansion target.
    pub(crate) listed: bool,
}

impl TaskTagEntry {
    fn from_builtin(entry: &BuiltinTaskTag) -> Self {
        Self {
            name: entry.name.to_string(),
            tag: entry.tag.to_string(),
            description: entry.description.to_string(),
            accelerator: (entry.name == AGENT).then_some(AGENT_ACCELERATOR),
            origin: TaskTagOrigin::Builtin,
            group: Some(entry.group),
            hue: entry.hue,
            listed: true,
        }
    }
}

/// The ordered vocabulary capture resolves task-tag names against. Every
/// query is `O(|catalog|)` and does no I/O, so keystroke lanes can ask it
/// freely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTagCatalog {
    entries: Vec<TaskTagEntry>,
}

static BUILTIN_CATALOG: LazyLock<TaskTagCatalog> =
    LazyLock::new(TaskTagCatalog::builtin);

impl TaskTagCatalog {
    /// The key-absent default, in menu order: `agent` (accelerator `a`),
    /// `off`, `on`, `hide`. Every entry is listed with origin `builtin`.
    pub(crate) fn builtin() -> Self {
        let mut entries = BUILTIN_TASK_TAGS
            .iter()
            .map(TaskTagEntry::from_builtin)
            .collect::<Vec<_>>();
        entries.push(TaskTagEntry {
            name: HIDE.to_string(),
            tag: format!("#{HIDE}"),
            description:
                "Hide this task from Bob's walks, plan counts, and pull-in offers"
                    .to_string(),
            accelerator: None,
            origin: TaskTagOrigin::Builtin,
            group: None,
            hue: None,
            listed: true,
        });
        Self { entries }
    }

    /// The catalog a present `capture.tags` key yields. `listed` is
    /// authoritative for menu membership, order, descriptions, and
    /// accelerators: every entry is listed, in the given order, with only
    /// the accelerator it configures. A name Bob seeds (the reserved three
    /// and `hide`) keeps Bob's spelling, group, hue, and, unless the entry
    /// sets one, description, with origin `builtin`; any other name is a
    /// personal tag with origin `config`, its configured spelling, no group,
    /// and no hue. Each reserved built-in the list leaves out still parses:
    /// it follows the listed entries unlisted, so it competes for
    /// uniqueness but is never a menu row or an expansion target.
    ///
    /// Callers pass validated entries ([`valid_tag_name`], not Bob-owned,
    /// no case-insensitive duplicates); the `capture.tags` loader owns
    /// those warnings.
    pub(crate) fn configured(listed: Vec<ConfiguredTaskTag>) -> Self {
        let mut entries = Vec::with_capacity(listed.len() + 5);
        for configured in listed {
            let mut entry =
                if let Some(builtin) = reserved_builtin(&configured.name) {
                    TaskTagEntry::from_builtin(builtin)
                } else if configured.name.eq_ignore_ascii_case(HIDE) {
                    TaskTagCatalog::builtin_ref()
                        .lookup(HIDE)
                        .expect("built-in hide")
                        .clone()
                } else {
                    TaskTagEntry {
                        tag: format!("#{}", configured.name),
                        name: configured.name,
                        description: String::new(),
                        accelerator: None,
                        origin: TaskTagOrigin::Config,
                        group: None,
                        hue: None,
                        listed: true,
                    }
                };
            if let Some(description) = configured.description {
                entry.description = description;
            }
            entry.accelerator = configured.accelerator;
            entry.listed = true;
            entries.push(entry);
        }
        for builtin in &BUILTIN_TASK_TAGS {
            if entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(builtin.name))
            {
                continue;
            }
            let mut entry = TaskTagEntry::from_builtin(builtin);
            entry.accelerator = None;
            entry.listed = false;
            entries.push(entry);
        }
        Self { entries }
    }

    /// A catalog of exactly `entries`, in order, for unit tests that need
    /// a vocabulary without going through the `capture.tags` loader.
    #[cfg(test)]
    pub(crate) fn from_entries(entries: Vec<TaskTagEntry>) -> Self {
        Self { entries }
    }

    /// The shared built-in default, for options that leave the catalog
    /// unset.
    pub(crate) fn builtin_ref() -> &'static Self {
        &BUILTIN_CATALOG
    }

    /// Entries in catalog (menu) order.
    pub(crate) fn entries(&self) -> &[TaskTagEntry] {
        &self.entries
    }

    /// The entry named `raw` (no `#`), ignoring ASCII case. Callers write
    /// the entry's canonical `name` / `tag`, never `raw`.
    pub(crate) fn lookup(&self, raw: &str) -> Option<&TaskTagEntry> {
        self.entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(raw))
    }

    /// Up to `limit` catalog names within a small edit distance of `raw`
    /// (ignoring ASCII case), nearest first, then in catalog order. An
    /// exact match is not "near". Short inputs allow one edit; longer ones
    /// two, so `agnet` still finds `agent`.
    pub(crate) fn near_names(&self, raw: &str, limit: usize) -> Vec<&str> {
        let query = raw.to_ascii_lowercase();
        let bound = if query.len() <= SHORT_NEAR_NAME_LEN {
            1
        } else {
            2
        };
        let mut near = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                bounded_levenshtein(
                    &query,
                    &entry.name.to_ascii_lowercase(),
                    bound,
                )
                .filter(|distance| *distance > 0)
                .map(|distance| (distance, index, entry.name.as_str()))
            })
            .collect::<Vec<_>>();
        near.sort_unstable();
        near.into_iter()
            .take(limit)
            .map(|(_, _, name)| name)
            .collect()
    }

    /// The one catalog tag `query_lower` (ASCII-lowercased) proves, asked
    /// over the full catalog in order: a claimed accelerator letter wins
    /// outright, even when its tag is unlisted; else the one tag whose
    /// name starts with the query; else, when no name starts with it, the
    /// one tag with a `_`, `-`, or `/` segment that starts with it. Two
    /// name prefixes never fall through to a segment match, and substrings
    /// prove nothing.
    pub(crate) fn target(&self, query_lower: &str) -> Option<&TaskTagEntry> {
        proved_target(self.entries(), query_lower)
    }

    /// A listed tag's row accelerator: its claimed letter, else the
    /// shortest query that [`Self::target`] proves for it. Unlisted rows
    /// and tags only their whole name identifies carry none.
    pub(crate) fn accelerator(&self, entry: &TaskTagEntry) -> Option<String> {
        entry
            .listed
            .then(|| proving_query(self.entries(), entry))
            .flatten()
    }
}

/// A name the one-key capture menus can prove. TAGS and MACHINE rows share
/// one match order, one uniqueness rule, and one accelerator search.
pub(crate) trait KeyedName {
    /// The canonical name; matching ignores ASCII case.
    fn keyed_name(&self) -> &str;
    /// The letter this name claims outright, if any.
    fn claimed_letter(&self) -> Option<char>;
}

impl KeyedName for TaskTagEntry {
    fn keyed_name(&self) -> &str {
        &self.name
    }

    fn claimed_letter(&self) -> Option<char> {
        self.accelerator
    }
}

/// The one entry `query_lower` proves: a claimed letter outright, else the
/// one name that starts with it, else (when none does) the one name with a
/// segment that does. See [`TaskTagCatalog::target`].
pub(crate) fn proved_target<'a, T: KeyedName>(
    entries: &'a [T],
    query_lower: &str,
) -> Option<&'a T> {
    if query_lower.is_empty() {
        return None;
    }
    let matches = entries
        .iter()
        .filter_map(|entry| {
            tag_match(entry, query_lower).map(|tier| (tier, entry))
        })
        .collect::<Vec<_>>();
    if let Some((_, claimant)) = matches
        .iter()
        .find(|(tier, _)| *tier == TagMatch::Accelerator)
    {
        return Some(*claimant);
    }
    let unique = |tiers: &[TagMatch]| {
        let mut found = matches.iter().filter(|(tier, _)| tiers.contains(tier));
        let first = found.next().map(|(_, entry)| *entry);
        (first, found.next().is_none())
    };
    match unique(&[TagMatch::Exact, TagMatch::Prefix]) {
        (Some(entry), true) => Some(entry),
        (Some(_), false) => None,
        (None, _) => match unique(&[TagMatch::Segment]) {
            (Some(entry), true) => Some(entry),
            _ => None,
        },
    }
}

/// The query a menu underlines for `entry`: its claimed letter, else the
/// shortest query [`proved_target`] resolves to it. `None` when only the
/// whole name identifies it.
pub(crate) fn proving_query<T: KeyedName>(
    entries: &[T],
    entry: &T,
) -> Option<String> {
    let proves = |query: &str| {
        proved_target(entries, query)
            .is_some_and(|target| target.keyed_name() == entry.keyed_name())
    };
    if let Some(letter) = entry.claimed_letter() {
        let query = letter.to_string();
        return proves(&query.to_ascii_lowercase()).then_some(query);
    }
    let name_lower = entry.keyed_name().to_ascii_lowercase();
    let starts = std::iter::once(0)
        .chain(segment_starts(&name_lower))
        .collect::<Vec<_>>();
    (1..name_lower.len()).find_map(|length| {
        starts.iter().find_map(|start| {
            let query = name_lower.get(*start..*start + length)?;
            proves(query).then(|| query.to_string())
        })
    })
}

/// How a typed query matched one catalog entry, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TagMatch {
    /// The one-letter query is the tag's claimed accelerator.
    Accelerator,
    /// The query is the whole name.
    Exact,
    /// The name starts with the query.
    Prefix,
    /// A `_`, `-`, or `/` segment of the name starts with the query.
    Segment,
    /// The query occurs inside the name. Listed, never proof.
    Substring,
}

/// Match `query_lower` (already ASCII-lowercased, nonempty) against one
/// entry's name, ignoring ASCII case like catalog lookup.
pub(crate) fn tag_match<T: KeyedName>(
    entry: &T,
    query_lower: &str,
) -> Option<TagMatch> {
    let name = entry.keyed_name().to_ascii_lowercase();
    let mut letters = query_lower.chars();
    if let (Some(letter), None) = (letters.next(), letters.next())
        && entry
            .claimed_letter()
            .is_some_and(|claimed| claimed.eq_ignore_ascii_case(&letter))
    {
        return Some(TagMatch::Accelerator);
    }
    if name == query_lower {
        Some(TagMatch::Exact)
    } else if name.starts_with(query_lower) {
        Some(TagMatch::Prefix)
    } else if segment_starts(&name)
        .any(|start| name[start..].starts_with(query_lower))
    {
        Some(TagMatch::Segment)
    } else if name.contains(query_lower) {
        Some(TagMatch::Substring)
    } else {
        None
    }
}

/// Byte offsets where each `_`, `-`, or `/` segment after the first begins.
/// The name's own start is the prefix tier, not a segment.
pub(crate) fn segment_starts(
    name_lower: &str,
) -> impl Iterator<Item = usize> + '_ {
    name_lower
        .char_indices()
        .filter(|(_, ch)| matches!(ch, '_' | '-' | '/'))
        .map(|(index, ch)| index + ch.len_utf8())
        .filter(|start| *start < name_lower.len())
}

/// Inputs this long or shorter get one edit of slack in
/// [`TaskTagCatalog::near_names`]; longer inputs get two.
const SHORT_NEAR_NAME_LEN: usize = 3;

/// One validated `capture.tags` entry, before [`TaskTagCatalog::configured`]
/// applies Bob's built-in facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfiguredTaskTag {
    /// The configured spelling, without `#`.
    pub(crate) name: String,
    /// A configured one-line description; `None` keeps Bob's (built-ins)
    /// or leaves it empty (personal tags).
    pub(crate) description: Option<String>,
    /// The lowercase letter of `name` this tag claims, if any.
    pub(crate) accelerator: Option<char>,
}

/// A tag Bob writes itself, refused as a catalog entry and as a capture
/// task-tag name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BobOwnedTag {
    /// Canonical name, without `#`.
    pub(crate) name: &'static str,
    /// User-facing clause naming the writer that owns the tag.
    pub(crate) owner: &'static str,
    /// The catalog name to write instead, for deprecated spellings only.
    pub(crate) rewrite: Option<&'static str>,
}

/// Tags Bob's own writers own. Each `owner` names the writer the way a
/// user meets it; the deprecated clock spellings rewrite to `off`.
const BOB_OWNED_TAGS: [BobOwnedTag; 11] = [
    BobOwnedTag {
        name: "task",
        owner: "capture writes `#task` on every task",
        rewrite: None,
    },
    BobOwnedTag {
        name: "prj",
        owner: "Bob writes `#prj` on each project note's `^prj` task",
        rewrite: None,
    },
    BobOwnedTag {
        name: "prj_is_blocked",
        owner: "project dependencies write `#prj_is_blocked` on a blocked project's tasks",
        rewrite: None,
    },
    BobOwnedTag {
        name: "ref",
        owner: "Bob writes `#ref` on reference tasks",
        rewrite: None,
    },
    BobOwnedTag {
        name: "chapter",
        owner: "book projects write `#chapter` on chapter tasks",
        rewrite: None,
    },
    BobOwnedTag {
        name: "awaiting_reply",
        owner: "Gmail reply holds write `#awaiting_reply`",
        rewrite: None,
    },
    BobOwnedTag {
        name: "unacked",
        owner: "calendar sync writes `#unacked` on unacknowledged event tasks",
        rewrite: None,
    },
    BobOwnedTag {
        name: "now",
        owner: "Bob retired the `#now` weekly-bet tag for the Next lane",
        rewrite: None,
    },
    BobOwnedTag {
        name: "offclock",
        owner: "`#offclock` is a deprecated spelling of `#off`",
        rewrite: Some(OFF),
    },
    BobOwnedTag {
        name: "off-clock",
        owner: "`#off-clock` is a deprecated spelling of `#off`",
        rewrite: Some(OFF),
    },
    BobOwnedTag {
        name: "untracked",
        owner: "`#untracked` is a deprecated spelling of `#off`",
        rewrite: Some(OFF),
    },
];

/// The Bob-owned tag named `name` (no `#`), ignoring ASCII case.
pub(crate) fn bob_owned_tag(name: &str) -> Option<BobOwnedTag> {
    BOB_OWNED_TAGS
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(name))
        .copied()
}

/// Tags Bob's own writers own, including deprecated clock spellings.
pub(crate) fn bob_owned_tags() -> &'static [BobOwnedTag] {
    &BOB_OWNED_TAGS
}

/// The task-tag name rule: one or more `/`-separated nonempty segments of
/// ASCII letters, digits, `_`, and `-`, with at least one non-digit. So no
/// `#`, no whitespace, and no leading, trailing, or doubled `/`.
pub(crate) fn valid_tag_name(name: &str) -> bool {
    name.split('/').all(|segment| {
        !segment.is_empty()
            && segment.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
            })
    }) && name
        .bytes()
        .any(|byte| byte != b'/' && !byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{agent_tags, clock_tags, reserved_tags};

    #[test]
    fn active_catalog_names_match_the_vault_readers_spellings() {
        for entry in &BUILTIN_TASK_TAGS {
            assert_eq!(entry.tag, format!("#{}", entry.name));
            assert!(reserved_tags::is_reserved_type_name(entry.name));
            assert!(!entry.description.is_empty());
        }
        let agent_family = BUILTIN_TASK_TAGS
            .iter()
            .filter(|entry| entry.group == TaskTagGroup::Agent)
            .map(|entry| entry.tag)
            .collect::<Vec<_>>();
        assert_eq!(agent_family, [agent_tags::AGENT_TAG]);
        for retired in
            [agent_tags::AGENT_PLAN_TAG, agent_tags::AGENT_RESEARCH_TAG]
        {
            assert!(agent_tags::retired_request_tag(&retired[1..]).is_some());
        }
        let clock = BUILTIN_TASK_TAGS
            .iter()
            .filter(|entry| entry.group == TaskTagGroup::Clock)
            .map(|entry| entry.tag)
            .collect::<Vec<_>>();
        assert_eq!(clock, [clock_tags::OFF_TAG, clock_tags::ON_TAG]);
    }

    #[test]
    fn hues_follow_the_palette_mutes() {
        let hue = |name: &str| {
            TaskTagCatalog::builtin_ref()
                .lookup(name)
                .expect("built-in")
                .hue
        };
        assert_eq!(hue(OFF), None);
        assert_eq!(hue("hide"), None);
        assert_eq!(hue(ON), Some(Hue::Green));
        assert_eq!(hue(AGENT), Some(Hue::Violet));
        assert_eq!(TaskTagCatalog::builtin_ref().lookup("agent_plan"), None);
        assert_eq!(
            TaskTagCatalog::builtin_ref().lookup("agent_research"),
            None
        );
        assert_eq!(TaskTagGroup::Clock.as_str(), "clock");
        assert_eq!(TaskTagGroup::Agent.as_str(), "agent");
    }

    #[test]
    fn builtin_catalog_seeds_four_listed_tags_in_menu_order() {
        let catalog = TaskTagCatalog::builtin();
        let names = catalog
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["agent", "off", "on", "hide"]);
        let accelerators = catalog
            .entries()
            .iter()
            .filter_map(|entry| {
                entry
                    .accelerator
                    .map(|letter| (entry.name.as_str(), letter))
            })
            .collect::<Vec<_>>();
        assert_eq!(accelerators, [("agent", 'a')]);
        for entry in catalog.entries() {
            assert!(entry.listed, "{}", entry.name);
            assert_eq!(entry.origin, TaskTagOrigin::Builtin);
            assert_eq!(entry.tag, format!("#{}", entry.name));
            assert!(!entry.description.is_empty());
            assert!(valid_tag_name(&entry.name));
            assert!(bob_owned_tag(&entry.name).is_none());
        }
        for builtin_entry in &BUILTIN_TASK_TAGS {
            let entry = catalog.lookup(builtin_entry.name).expect("seeded");
            assert_eq!(entry.group, Some(builtin_entry.group));
            assert_eq!(entry.hue, builtin_entry.hue);
            assert_eq!(entry.description, builtin_entry.description);
        }
        let hide = catalog.lookup("hide").expect("hide");
        assert_eq!((hide.group, hide.hue), (None, None));
        assert_eq!(TaskTagCatalog::builtin_ref(), &catalog);
        assert_eq!(TaskTagOrigin::Builtin.as_str(), "builtin");
        assert_eq!(TaskTagOrigin::Config.as_str(), "config");
    }

    #[test]
    fn lookup_ignores_case_and_returns_the_canonical_entry() {
        let catalog = TaskTagCatalog::builtin_ref();
        let agent = catalog.lookup("AGENT").expect("case-insensitive");
        assert_eq!(
            (agent.name.as_str(), agent.tag.as_str()),
            ("agent", "#agent")
        );
        assert_eq!(catalog.lookup("Agent_Plan"), None);
        assert_eq!(catalog.lookup("agent_research"), None);
        assert_eq!(catalog.lookup("#agent"), None);
        assert_eq!(catalog.lookup("agen"), None);
        assert_eq!(catalog.lookup(""), None);
        assert_eq!(catalog.lookup("task"), None);
    }

    #[test]
    fn near_names_reuse_bounded_edit_distance() {
        let catalog = TaskTagCatalog::builtin_ref();
        assert!(catalog.near_names("agnet", 2).contains(&"agent"));
        assert_eq!(catalog.near_names("AGNET", 1), ["agent"]);
        assert_eq!(catalog.near_names("hid", 2), ["hide"]);
        assert_eq!(catalog.near_names("of", 2), ["off", "on"]);
        assert_eq!(catalog.near_names("agent", 2), Vec::<&str>::new());
        assert_eq!(catalog.near_names("zzzzzz", 2), Vec::<&str>::new());
        assert_eq!(catalog.near_names("of", 0), Vec::<&str>::new());
    }

    #[test]
    fn bob_owned_tags_name_their_owner_and_only_aliases_rewrite() {
        let names = [
            "task",
            "prj",
            "prj_is_blocked",
            "ref",
            "chapter",
            "awaiting_reply",
            "unacked",
            "now",
            "offclock",
            "off-clock",
            "untracked",
        ];
        assert_eq!(BOB_OWNED_TAGS.len(), names.len());
        for name in names {
            let owned = bob_owned_tag(name).expect(name);
            assert_eq!(owned.name, name);
            assert!(
                owned.owner.contains(&format!("`#{name}`")),
                "{name}: {}",
                owned.owner
            );
            assert!(!owned.owner.contains("Obsidian"), "{name}");
            let alias = clock_tags::DEPRECATED_OFF_TAGS
                .contains(&format!("#{name}").as_str());
            assert_eq!(owned.rewrite, alias.then_some(OFF), "{name}");
            assert!(valid_tag_name(name), "{name}");
            assert!(!is_reserved(name), "{name}");
        }
        assert_eq!(bob_owned_tag("REF").map(|owned| owned.name), Some("ref"));
        for allowed in ["gtd", "pre", "post", "hide", "agent", "off", "tasks"] {
            assert_eq!(bob_owned_tag(allowed), None, "{allowed}");
        }
    }

    #[test]
    fn tag_names_follow_the_segment_rule() {
        for valid in ["a/b-c_1", "agent", "x1", "1a", "a/2", "A-b", "_", "-"] {
            assert!(valid_tag_name(valid), "{valid}");
        }
        for invalid in [
            "123", "1/2", "a//b", "/a", "a/", "a b", "#a", "", "/", "é", "a.b",
        ] {
            assert!(!valid_tag_name(invalid), "{invalid}");
        }
    }

    #[test]
    fn builtins_and_retired_names_are_reserved_without_relisting_retired_tags()
    {
        let builtins = ["agent", "off", "on"];
        for name in builtins {
            assert!(is_reserved(name), "{name}");
        }
        assert!(is_reserved("AGENT"));
        for retired in ["agent_plan", "agent_research"] {
            assert!(is_reserved(retired), "{retired}");
            assert!(retired_agent_tag(retired).is_some());
            assert!(TaskTagCatalog::builtin_ref().lookup(retired).is_none());
        }
        for name in ["hide", "#agent", "agents", "offclock", "", "task"] {
            assert!(!is_reserved(name), "{name}");
        }
        assert_eq!(
            TaskTagCatalog::builtin_ref()
                .entries()
                .iter()
                .filter(|entry| is_reserved(&entry.name))
                .count(),
            builtins.len()
        );
    }

    #[test]
    fn listed_accelerators_are_the_claimed_letter_or_shortest_proving_query() {
        let catalog = TaskTagCatalog::builtin_ref();
        let accelerators = catalog
            .entries()
            .iter()
            .map(|entry| (entry.name.as_str(), catalog.accelerator(entry)))
            .collect::<Vec<_>>();
        assert_eq!(
            accelerators,
            [
                ("agent", Some("a".into())),
                ("off", Some("of".into())),
                ("on", None),
                ("hide", Some("h".into())),
            ]
        );
        let empty = TaskTagCatalog::configured(Vec::new());
        for entry in empty.entries() {
            assert!(!entry.listed, "{}", entry.name);
            assert_eq!(empty.accelerator(entry), None, "{}", entry.name);
        }
    }
}
