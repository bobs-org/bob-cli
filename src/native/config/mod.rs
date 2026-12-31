use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::UNIX_EPOCH,
};

use serde::Deserialize;

use super::env as bob_env;

pub(crate) mod agent;
pub(crate) mod agents;
pub(crate) mod archive;
pub(crate) mod capture;
pub(crate) mod day_timezone;
pub(crate) mod dependencies;
pub(crate) mod freshness;
// Grammar phase (bob-cli-t2.1): no production reader consumes the gaps
// config yet; tests are the only caller until the join phase lands.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod gaps;
pub(crate) mod gcal;
pub(crate) mod gmail;
pub(crate) mod meetings;
pub(crate) mod notes;
pub(crate) mod plan;
pub(crate) mod plugins;
pub(crate) mod questions;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod recur;
pub(crate) mod relations;
pub(crate) mod snooze;
pub(crate) mod stats;
pub(crate) mod stats_numbers;
pub(crate) mod task_templates;
pub(crate) mod themes;
pub(crate) mod vault;

#[allow(unused_imports)]
pub(crate) use agent::{is_valid_env_name, load_agent_config, AgentConfig};
#[allow(unused_imports)]
pub(crate) use agents::{
    load_agents_block, load_agents_config, parse_agents_config, AgentMachine,
    AgentsConfig, MachinesPin, WriterPin, DEFAULT_AGENTS_FOLDER,
};
#[allow(unused_imports)]
pub(crate) use archive::{
    load_archive_config, parse_archive_config, ArchiveConfig,
};
pub(crate) use capture::{
    load_capture_config, load_clipboard_history_config,
    load_copy_template_config, load_route_scopes_and_task_tags,
    load_route_scopes_config, load_task_tags_config,
    load_type_accelerators_config, load_type_capture_configs,
    load_type_leads_config, ClipboardHistorySetting, CopyTemplateConfig,
    TaskTagsConfig, TypeAcceleratorsConfig, DEFAULT_MAX_SAVED_TEMPLATES,
};
pub(crate) use day_timezone::load_day_timezone;
pub(crate) use dependencies::load_dependencies_config;
pub(crate) use freshness::{load_freshness_config, FreshnessConfig};
pub(crate) use gcal::{
    color_id_for_key, color_name_for_id, load_gcal_config, GcalAckMode,
    GcalCalendarSettings, GcalDescriptionMode, GcalSettings, GcalTentative,
};
pub(crate) use gmail::{
    load_gmail_config, GmailBodyMode, GmailSettings, GmailSignature,
};
#[cfg(test)]
pub(crate) use gmail::{GmailPullSettings, GmailSyncSettings};
#[allow(unused_imports)]
pub(crate) use meetings::{
    load_meetings_config, parse_meetings_config, MeetingsConfig,
};
pub(crate) use notes::{load_notes_config, NotesConfig};
pub(crate) use plan::{
    load_plan_config, parse_lane_settings, parse_plan_config, PlanConfig,
    SplitLaneSections,
};
#[allow(unused_imports)]
pub(crate) use plugins::{
    load_plugins_config, parse_plugins_config, PluginsConfig,
};
// The question commands read the album; type protection only needs
// `PlanConfig::question_type`.
#[allow(unused_imports)]
pub(crate) use questions::{load_questions_config, QuestionsConfig};
pub(crate) use recur::AutoLink;
// Relation-successor authoring consumers use `LabelEffect`; this phase
// publishes the policy type before those consumers land.
pub(crate) use gaps::{load_gaps_config, NotePrompt};
#[allow(unused_imports)]
pub(crate) use relations::{
    load_relations_config, DependentsPolicy, LabelEffect, RelationsConfig,
};
// Offer bounds and the typed config struct land with the writer/recall
// phases; keep them re-exported so those callers do not grow a second path.
#[allow(unused_imports)]
pub(crate) use gaps::{
    GapsConfig, DEFAULT_NOTE_PROMPT_MINUTES, MAX_NOTE_PROMPT_MINUTES,
    MIN_NOTE_PROMPT_MINUTES,
};
pub(crate) use snooze::{load_snooze_config, NotifyMode};
#[allow(unused_imports)]
pub(crate) use stats::{load_stats_config, parse_stats_config, StatsConfig};
pub(crate) use task_templates::{load_task_templates_config, TaskTemplate};
pub(crate) use themes::{
    display_config_path, load_theme_sources, load_theme_sources_from,
    ConfiguredTheme, ThemesConfig,
};
#[cfg(not(test))]
pub(crate) use vault::load_vault_root_file;

const CONFIG_RELATIVE_PATH: &str = "bob/config.yml";

pub(crate) fn config_path() -> PathBuf {
    resolve_config_path(
        bob_env::var_os("BOB_CONFIG_FILE"),
        bob_env::var_os("XDG_CONFIG_HOME"),
        bob_env::home_dir(),
    )
}

fn resolve_config_path(
    config_file: Option<OsString>,
    xdg_config_home: Option<OsString>,
    home: PathBuf,
) -> PathBuf {
    if let Some(config_file) = non_empty_os_string(config_file) {
        return expand_tilde_with_home(&PathBuf::from(config_file), &home);
    }
    if let Some(xdg_config_home) = non_empty_os_string(xdg_config_home) {
        return expand_tilde_with_home(&PathBuf::from(xdg_config_home), &home)
            .join(CONFIG_RELATIVE_PATH);
    }
    home.join(".config").join(CONFIG_RELATIVE_PATH)
}

fn non_empty_os_string(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| {
        value
            .to_str()
            .map_or(!value.is_empty(), |text| !text.trim().is_empty())
    })
}

/// Shared startup settings (`timezone` and `vault.root_file`), parsed once per
/// config file fingerprint so startup validation, clock reads, and vault-root
/// resolution never re-read or re-parse `config.yml`.
#[derive(Debug, Clone)]
pub(crate) struct StartupConfig {
    pub(crate) timezone: Result<Option<chrono_tz::Tz>, ConfigError>,
    pub(crate) vault_root_file: Result<Option<String>, ConfigError>,
}

#[derive(Debug, Deserialize)]
struct RawStartupConfig {
    #[serde(default)]
    timezone: Option<serde_yaml::Value>,
    #[serde(default)]
    vault: Option<serde_yaml::Value>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum StartupConfigFingerprint {
    Missing,
    Present { len: u64, mtime_ns: u128 },
}

struct CachedStartupConfig {
    path: PathBuf,
    fingerprint: StartupConfigFingerprint,
    config: StartupConfig,
}

fn startup_config_fingerprint(path: &Path) -> Option<StartupConfigFingerprint> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return None;
            }
            let mtime_ns = metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some(StartupConfigFingerprint::Present {
                len: metadata.len(),
                mtime_ns,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some(StartupConfigFingerprint::Missing)
        }
        Err(_) => None,
    }
}

pub(crate) fn load_startup_config(path: &Path) -> StartupConfig {
    let fingerprint = startup_config_fingerprint(path);
    static CACHE: OnceLock<Mutex<Option<CachedStartupConfig>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let (Some(fingerprint), Some(entry)) =
        (fingerprint.as_ref(), cache.as_ref())
        && entry.path == path
        && entry.fingerprint == *fingerprint
    {
        return entry.config.clone();
    }

    let config = read_startup_config(path);
    if let Some(fingerprint) = fingerprint {
        *cache = Some(CachedStartupConfig {
            path: path.to_path_buf(),
            fingerprint,
            config: config.clone(),
        });
    }
    config
}

fn read_startup_config(path: &Path) -> StartupConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return StartupConfig {
                timezone: Ok(None),
                vault_root_file: Ok(None),
            };
        }
        Err(error) => {
            let err =
                ConfigError::Read(format!("read {}: {error}", path.display()));
            return StartupConfig {
                timezone: Err(err.clone()),
                vault_root_file: Err(err),
            };
        }
    };
    // Both `timezone` and `vault.root_file` are shared optional startup
    // settings, while several commands intentionally tolerate unrelated broken
    // config sections. If the document cannot be parsed at all, treat both as
    // unset so those command-specific config behaviors stay intact.
    match serde_yaml::from_str::<RawStartupConfig>(&text) {
        Ok(raw) => StartupConfig {
            timezone: day_timezone::parse_day_timezone_value(
                raw.timezone,
                path,
            ),
            vault_root_file: vault::parse_vault_root_file_value(
                raw.vault, path,
            ),
        },
        Err(_) => StartupConfig {
            timezone: Ok(None),
            vault_root_file: Ok(None),
        },
    }
}

/// Parse an optional gog executable path. Unlike ordinary optional strings,
/// an explicitly empty or non-string value is a configuration error.
pub(crate) fn parse_gog_path(
    value: Option<serde_yaml::Value>,
    key: &str,
    config_path: &Path,
) -> Result<Option<PathBuf>, ConfigError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let serde_yaml::Value::String(text) = value else {
        return Err(ConfigError::Invalid(format!(
            "{key} in {} must be a non-empty absolute path string; got {}",
            config_path.display(),
            value.as_str().map_or_else(
                || format!("{value:?}"),
                |text| format!("{text:?}")
            )
        )));
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(ConfigError::Invalid(format!(
            "{key} in {} must be a non-empty absolute path string",
            config_path.display()
        )));
    }
    let expanded = bob_env::expand_tilde(Path::new(text));
    if !expanded.is_absolute() {
        return Err(ConfigError::Invalid(format!(
            "{key} in {} must be absolute after expanding ~/; got {text:?}",
            config_path.display()
        )));
    }
    Ok(Some(expanded))
}

/// Expand a leading `~` against `home` without touching process env, so
/// `resolve_config_path` stays pure and unit-testable.
fn expand_tilde_with_home(path: &Path, home: &Path) -> PathBuf {
    let Some(path_text) = path.to_str() else {
        return path.to_path_buf();
    };

    if path_text == "~" {
        return home.to_path_buf();
    }

    if let Some(suffix) = path_text.strip_prefix("~/") {
        return home.join(suffix);
    }

    path.to_path_buf()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PriorityProperty {
    name: String,
    levels: Vec<PriorityLevel>,
}

/// Default `highlights.table_layout`: prose tables print as records.
pub(crate) const DEFAULT_TABLE_LAYOUT: &str = "auto";

/// Default `highlights.table_prose_words`: the auto prose threshold.
pub(crate) const DEFAULT_TABLE_PROSE_WORDS: u32 = 12;

/// `highlights.podcasts.enrich`: whether a podcast episode capture looks
/// up the show's public publisher feed (iTunes Search, then the RSS feed)
/// for show notes, chapters, and a transcript.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PodcastEnrich {
    /// Look the feed up and attach only a proven match (the default).
    #[default]
    Auto,
    /// Make no iTunes or feed request at all.
    Off,
}

/// `highlights.youtube.enrich`: whether zero-config video metadata is
/// enriched by the YouTube metadata ladder (the default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum YoutubeEnrich {
    #[default]
    Auto,
    Off,
}

/// `highlights.audible.chapters`: whether an Audible book capture
/// fetches the book's first-party chapter metadata (the default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AudibleChapters {
    /// Fetch chapters; any failure files the dossier without them.
    #[default]
    Auto,
    /// Make no chapter metadata request at all.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HighlightsConfig {
    pre_scan_hook: Option<String>,
    audio_link_template: Option<String>,
    audio_library: Option<String>,
    listen_command: Option<String>,
    url_routing_capture: Option<bool>,
    url_routing_gkeep: Option<bool>,
    url_routing_exclude_hosts: Option<Vec<String>>,
    ingest_on_create: Option<bool>,
    coordinate_pdf_writes: bool,
    table_layout: String,
    table_prose_words: u32,
    annotation_task_relation: Option<String>,
    report_task_relation: Option<serde_yaml::Value>,
    podcast_enrich: PodcastEnrich,
    youtube_enrich: YoutubeEnrich,
    youtube_api_key: Option<String>,
    audible_chapters: AudibleChapters,
}

impl Default for HighlightsConfig {
    fn default() -> Self {
        Self {
            pre_scan_hook: None,
            audio_link_template: None,
            audio_library: None,
            listen_command: None,
            url_routing_capture: None,
            url_routing_gkeep: None,
            url_routing_exclude_hosts: None,
            ingest_on_create: None,
            coordinate_pdf_writes: false,
            table_layout: DEFAULT_TABLE_LAYOUT.to_string(),
            table_prose_words: DEFAULT_TABLE_PROSE_WORDS,
            annotation_task_relation: None,
            report_task_relation: None,
            podcast_enrich: PodcastEnrich::Auto,
            youtube_enrich: YoutubeEnrich::Auto,
            youtube_api_key: None,
            audible_chapters: AudibleChapters::Auto,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GkeepSettings {
    pub(crate) email: Option<String>,
    pub(crate) token_command: Option<String>,
    pub(crate) token_store_command: Option<String>,
    pub(crate) device_id: Option<String>,
    pub(crate) target: Option<String>,
    pub(crate) timeout_secs: Option<u64>,
    /// `gkeep.check_interval` as written (`30m`, `2h`, `off`); YAML
    /// `false` is normalized to `off`. Validated when resolved.
    pub(crate) check_interval: Option<String>,
    /// `gkeep.sync`: whether `bob gkeep sync` hands tagged notes to agents.
    pub(crate) sync: Option<bool>,
    /// `gkeep.marks`: whether `sync` shows on a Keep title how far its note
    /// has got.
    pub(crate) marks: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PriorityLevel {
    label: String,
    value: String,
    min_days: u64,
    max_days: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfigError {
    Read(String),
    Invalid(String),
}

impl ConfigError {
    #[cfg(test)]
    fn message(&self) -> &str {
        match self {
            Self::Read(message) | Self::Invalid(message) => message,
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(message) | Self::Invalid(message) => {
                write!(f, "{message}")
            }
        }
    }
}

impl PriorityProperty {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn level(&self, number: u64) -> Option<&PriorityLevel> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        self.levels.get(index)
    }

    pub(crate) fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Capture's shared out-of-range teaching copy for a `%p<N>` token.
    pub(crate) fn level_error(&self, number: u64) -> String {
        format!(
            "%p{number} is not a configured priority level; use %p or %p1 through %p{} ({})",
            self.level_count(),
            self.labels()
        )
    }

    pub(crate) fn labels(&self) -> String {
        self.levels
            .iter()
            .map(|level| level.label.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn levels(&self) -> &[PriorityLevel] {
        &self.levels
    }

    /// Exact match after trimming, against the configured level `value`
    /// (what lands in notes).
    pub(crate) fn level_for_value(
        &self,
        value: &str,
    ) -> Option<&PriorityLevel> {
        let value = value.trim();
        self.levels.iter().find(|level| level.value == value)
    }

    /// ASCII case-insensitive match after trimming, against the configured
    /// level label (what `--level` accepts).
    pub(crate) fn level_by_label(&self, label: &str) -> Option<&PriorityLevel> {
        let label = label.trim();
        self.levels
            .iter()
            .find(|level| level.label.eq_ignore_ascii_case(label))
    }
}

impl HighlightsConfig {
    pub(crate) fn pre_scan_hook(&self) -> Option<&str> {
        self.pre_scan_hook.as_deref()
    }

    pub(crate) fn audio_link_template(&self) -> Option<&str> {
        self.audio_link_template.as_deref()
    }

    pub(crate) fn audio_library(&self) -> Option<&str> {
        self.audio_library.as_deref()
    }

    pub(crate) fn listen_command(&self) -> Option<&str> {
        self.listen_command.as_deref()
    }

    pub(crate) fn url_routing_capture(&self) -> Option<bool> {
        self.url_routing_capture
    }

    pub(crate) fn url_routing_gkeep(&self) -> Option<bool> {
        self.url_routing_gkeep
    }

    pub(crate) fn url_routing_exclude_hosts(&self) -> Option<&[String]> {
        self.url_routing_exclude_hosts.as_deref()
    }

    pub(crate) fn ingest_on_create(&self) -> Option<bool> {
        self.ingest_on_create
    }

    pub(crate) fn coordinate_pdf_writes(&self) -> bool {
        self.coordinate_pdf_writes
    }

    /// Global table default: `auto`, `records`, or `grid`.
    pub(crate) fn table_layout(&self) -> &str {
        &self.table_layout
    }

    /// Word threshold for the auto prose rule (1 to 200).
    pub(crate) fn table_prose_words(&self) -> u32 {
        self.table_prose_words
    }

    /// Raw trimmed `highlights.annotation_task_relation` label, if set.
    /// Empty after trimming counts as unset. Validation happens where the
    /// label is used, never in `parse_highlights_config`.
    pub(crate) fn annotation_task_relation(&self) -> Option<&str> {
        self.annotation_task_relation.as_deref()
    }

    /// Only a report that would use the label should warn about a bad
    /// setting. Even a non-string value must let Highlights file the PDF.
    pub(crate) fn report_task_relation(
        &self,
    ) -> Result<Option<&str>, &'static str> {
        let Some(value) = &self.report_task_relation else {
            return Ok(None);
        };
        let label = value.as_str().ok_or("expected a label string")?.trim();
        Ok((!label.is_empty()).then_some(label))
    }

    /// `highlights.podcasts.enrich` (default `auto`).
    pub(crate) fn podcast_enrich(&self) -> PodcastEnrich {
        self.podcast_enrich
    }

    /// `highlights.youtube.enrich` (default `auto`).
    pub(crate) fn youtube_enrich(&self) -> YoutubeEnrich {
        self.youtube_enrich
    }

    /// The environment variable overrides config at the point the metadata
    /// tier is selected.
    pub(crate) fn youtube_api_key(&self) -> Option<String> {
        std::env::var("BOB_YOUTUBE_API_KEY")
            .ok()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
            .or_else(|| self.youtube_api_key.clone())
    }

    /// `highlights.audible.chapters` (default `auto`). The audiobook
    /// route consumes it; the allow goes away with that route.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn audible_chapters(&self) -> AudibleChapters {
        self.audible_chapters
    }
}

impl PriorityLevel {
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    pub(crate) fn min_days(&self) -> u64 {
        self.min_days
    }

    pub(crate) fn max_days(&self) -> u64 {
        self.max_days
    }

    /// Roll a day offset inclusively within `[min_days, max_days]` from `seed`.
    pub(crate) fn roll_offset(&self, seed: u64) -> u64 {
        let span = self.max_days - self.min_days + 1;
        self.min_days + mix64(seed) % span
    }
}

/// The splitmix64 finalizer, used only to spread a seed across a small span;
/// not intended to be cryptographically secure.
pub(crate) fn mix64(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E3779B97F4A7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

/// Mix a base seed with stable per-task identity parts. The parts are
/// hashed with FNV-1a over bytes (never `std::hash::DefaultHasher`, whose
/// output is randomized per process), joined with a NUL separator so
/// `("ab", "c")` and `("a", "bc")` cannot collide. The base seed is
/// combined with xor so a zero base still spreads across the hash.
pub(crate) fn derive_seed(base: u64, parts: &[&str]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            hash = fnv_feed(hash, 0);
        }
        for byte in part.as_bytes() {
            hash = fnv_feed(hash, *byte);
        }
    }
    base ^ hash
}

fn fnv_feed(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
}

pub(crate) fn roll_seed() -> u64 {
    if let Some(seed) = bob_env::var("BOB_PRIORITY_ROLL_SEED")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return seed;
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ mix64(u64::from(std::process::id()))
}

/// Configured priority-level count for capture `$` retirement.
/// `None` when the file is missing or invalid, so extraction refuses
/// every digits-only `$` conservatively.
pub(crate) fn loaded_priority_level_count() -> Option<u32> {
    load_priority_property(&config_path())
        .ok()
        .map(|property| property.level_count() as u32)
}

pub(crate) fn load_priority_property(
    path: &Path,
) -> Result<PriorityProperty, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ConfigError::Read(format!(
                "priority levels need {}; run 'chezmoi apply ~/.config/bob/config.yml'",
                path.display()
            ))
        } else {
            ConfigError::Read(format!("read {}: {error}", path.display()))
        }
    })?;
    parse_priority_property(&text, path)
}

/// The deployed four-level property, for unit tests that need a
/// `PriorityProperty` without touching the filesystem.
#[cfg(test)]
pub(crate) fn test_property() -> PriorityProperty {
    parse_test_property(
        r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7
      - label: P2
        value: medium
        min_days: 8
        max_days: 30
      - label: P3
        value: low
        min_days: 31
        max_days: 90
      - label: P4
        value: lowest
        min_days: 91
        max_days: 365
"#,
    )
}

/// Parse a `PriorityProperty` from YAML text, for unit tests that need a
/// non-deployed window (a zero-width window, fixed offsets) without
/// touching the filesystem.
#[cfg(test)]
pub(crate) fn parse_test_property(text: &str) -> PriorityProperty {
    parse_priority_property(text, Path::new("test-config.yml"))
        .expect("test property parses")
}

pub(crate) fn load_highlights_config(
    path: &Path,
) -> Result<HighlightsConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HighlightsConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_highlights_config(&text, path)
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawConfig {
    #[serde(default)]
    properties: Vec<RawProperty>,
    #[serde(default)]
    highlights: Option<RawHighlights>,
    #[serde(default)]
    pub(crate) meetings: Option<serde_yaml::Value>,
    #[serde(default)]
    gkeep: Option<RawGkeep>,
    #[serde(default)]
    pub(crate) gcal: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) gmail: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) snooze: Option<serde_yaml::Value>,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) gaps: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) tick: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) capture: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) plan: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) archive: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) dependencies: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) freshness: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) relations: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) recur: Option<serde_yaml::Value>,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) stats: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) plugins: Option<serde_yaml::Value>,
    #[serde(default)]
    pub(crate) questions: Option<serde_yaml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawProperty {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    values: Option<serde_yaml::Value>,
    #[serde(default)]
    schedules: Option<String>,
    #[serde(default)]
    levels: Option<Vec<RawLevel>>,
}

#[derive(Debug, Deserialize)]
struct RawLevel {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    value: Option<serde_yaml::Value>,
    #[serde(default)]
    min_days: Option<i64>,
    #[serde(default)]
    max_days: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RawHighlights {
    #[serde(default)]
    pre_scan_hook: Option<String>,
    #[serde(default)]
    pre_scan_command: Option<serde_yaml::Value>,
    #[serde(default)]
    audio_link_template: Option<String>,
    #[serde(default)]
    audio_library: Option<String>,
    #[serde(default)]
    listen_command: Option<String>,
    #[serde(default)]
    ingest_on_create: Option<bool>,
    #[serde(default)]
    coordinate_pdf_writes: Option<bool>,
    #[serde(default)]
    table_layout: Option<String>,
    #[serde(default)]
    table_prose_words: Option<serde_yaml::Value>,
    #[serde(default)]
    url_routing: Option<RawUrlRouting>,
    #[serde(default)]
    annotation_task_relation: Option<String>,
    #[serde(default)]
    report_task_relation: Option<serde_yaml::Value>,
    #[serde(default)]
    podcasts: Option<RawPodcasts>,
    #[serde(default)]
    youtube: Option<RawYoutube>,
    #[serde(default)]
    audible: Option<RawAudible>,
}

#[derive(Debug, Deserialize)]
struct RawPodcasts {
    #[serde(default)]
    enrich: Option<serde_yaml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawYoutube {
    #[serde(default)]
    enrich: Option<serde_yaml::Value>,
    #[serde(default)]
    api_key: Option<serde_yaml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawAudible {
    #[serde(default)]
    chapters: Option<serde_yaml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawUrlRouting {
    #[serde(default)]
    capture: Option<bool>,
    #[serde(default)]
    gkeep: Option<bool>,
    #[serde(default)]
    exclude_hosts: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct RawGkeep {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    token_command: Option<String>,
    #[serde(default)]
    token_store_command: Option<String>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    check_interval: Option<serde_yaml::Value>,
    #[serde(default)]
    sync: Option<serde_yaml::Value>,
    #[serde(default)]
    marks: Option<serde_yaml::Value>,
}

pub(crate) fn parse_priority_property(
    text: &str,
    path: &Path,
) -> Result<PriorityProperty, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;

    let path_display = path.display();
    let raw_property = config
        .properties
        .into_iter()
        .find(|property| {
            property.values.as_ref().and_then(|values| values.as_str())
                == Some("priority")
        })
        .ok_or_else(|| {
            ConfigError::Invalid(format!(
                "no priority property is configured in {path_display}"
            ))
        })?;

    let name = raw_property.name.unwrap_or_default();

    match raw_property.schedules.as_deref() {
        Some("scheduled") => {}
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "priority property \"{name}\" in {path_display} must schedule \"scheduled\"; it schedules \"{other}\""
            )));
        }
        None => {
            return Err(ConfigError::Invalid(format!(
                "priority property \"{name}\" in {path_display} must schedule \"scheduled\""
            )));
        }
    }

    let raw_levels = raw_property.levels.unwrap_or_default();
    if raw_levels.is_empty() {
        return Err(ConfigError::Invalid(format!(
            "priority property \"{name}\" in {path_display} configures no levels"
        )));
    }

    let levels = raw_levels
        .into_iter()
        .enumerate()
        .map(|(index, level)| {
            parse_priority_level(level, index, &name, &path_display.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut seen_values = std::collections::HashSet::new();
    for level in &levels {
        if !seen_values.insert(level.value.clone()) {
            return Err(ConfigError::Invalid(format!(
                "priority property \"{name}\" in {path_display} configures duplicate value {:?}",
                level.value
            )));
        }
    }
    let mut seen_labels = std::collections::HashSet::new();
    for level in &levels {
        if !seen_labels.insert(level.label.to_ascii_lowercase()) {
            return Err(ConfigError::Invalid(format!(
                "priority property \"{name}\" in {path_display} configures duplicate label {:?}",
                level.label
            )));
        }
    }

    Ok(PriorityProperty { name, levels })
}

pub(crate) fn load_gkeep_config(
    path: &Path,
) -> Result<GkeepSettings, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(GkeepSettings::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_gkeep_config(&text, path)
}

pub(crate) fn parse_gkeep_config(
    text: &str,
    path: &Path,
) -> Result<GkeepSettings, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;

    let Some(raw) = config.gkeep else {
        return Ok(GkeepSettings::default());
    };
    let check_interval = match raw.check_interval {
        None | Some(serde_yaml::Value::Null) => None,
        Some(serde_yaml::Value::String(text)) => Some(text),
        Some(serde_yaml::Value::Bool(false)) => Some("off".to_string()),
        Some(other) => {
            return Err(ConfigError::Invalid(format!(
                "gkeep.check_interval in {} must be a duration such as \
                 30m or 2h, or off (got {})",
                path.display(),
                serde_yaml::to_string(&other).unwrap_or_default().trim()
            )));
        }
    };
    Ok(GkeepSettings {
        email: raw.email,
        token_command: raw.token_command,
        token_store_command: raw.token_store_command,
        device_id: raw.device_id,
        target: raw.target,
        timeout_secs: raw.timeout_secs,
        check_interval,
        sync: gmail::parse_off_on("gkeep.sync", raw.sync, path)?,
        marks: gmail::parse_off_on("gkeep.marks", raw.marks, path)?,
    })
}

/// Parse `highlights.table_layout` (`auto | records | grid`, default
/// `auto`). Matching is trimmed and ASCII case-insensitive; anything else
/// is `ConfigError::Invalid`, naming the key, the config path, and the
/// allowed values.
fn parse_table_layout(
    raw: Option<&String>,
    path: &Path,
) -> Result<String, ConfigError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_TABLE_LAYOUT.to_string());
    };
    let folded = raw.trim().to_ascii_lowercase();
    if ["auto", "records", "grid"].contains(&folded.as_str()) {
        return Ok(folded);
    }
    Err(ConfigError::Invalid(format!(
        "highlights.table_layout in {} must be one of auto, records, grid (got '{raw}')",
        path.display()
    )))
}

/// Parse `highlights.table_prose_words` (an integer from 1 to 200,
/// default 12). Out-of-range or non-integer values are
/// `ConfigError::Invalid`.
fn parse_table_prose_words(
    raw: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<u32, ConfigError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_TABLE_PROSE_WORDS);
    };
    let invalid = || {
        ConfigError::Invalid(format!(
            "highlights.table_prose_words in {} must be an integer from 1 to 200",
            path.display()
        ))
    };
    let value: i64 = match raw {
        serde_yaml::Value::Number(number) => {
            number.as_i64().ok_or_else(invalid)?
        }
        serde_yaml::Value::String(text) => {
            text.trim().parse::<i64>().map_err(|_| invalid())?
        }
        _ => return Err(invalid()),
    };
    if (1..=200).contains(&value) {
        Ok(value as u32)
    } else {
        Err(invalid())
    }
}

/// Parse `highlights.audible.chapters` (`auto | off`, default `auto`).
/// Matching is trimmed and ASCII case-insensitive; anything else is
/// `ConfigError::Invalid`, naming the key, the config path, and the
/// allowed values.
fn parse_audible_chapters(
    raw: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<AudibleChapters, ConfigError> {
    let Some(raw) = raw else {
        return Ok(AudibleChapters::Auto);
    };
    let folded = match raw {
        serde_yaml::Value::String(text) => text.trim().to_ascii_lowercase(),
        _ => String::new(),
    };
    match folded.as_str() {
        "auto" => Ok(AudibleChapters::Auto),
        "off" => Ok(AudibleChapters::Off),
        _ => {
            let shown = serde_yaml::to_string(raw)
                .map(|text| text.trim().to_string())
                .unwrap_or_default();
            Err(ConfigError::Invalid(format!(
                "highlights.audible.chapters in {} must be one of auto, off (got '{shown}')",
                path.display()
            )))
        }
    }
}

/// Parse `highlights.podcasts.enrich` (`auto | off`, default `auto`).
/// Matching is trimmed and ASCII case-insensitive; anything else is
/// `ConfigError::Invalid`, naming the key, the config path, and the
/// allowed values.
fn parse_podcast_enrich(
    raw: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<PodcastEnrich, ConfigError> {
    let Some(raw) = raw else {
        return Ok(PodcastEnrich::Auto);
    };
    let folded = match raw {
        serde_yaml::Value::String(text) => text.trim().to_ascii_lowercase(),
        _ => String::new(),
    };
    match folded.as_str() {
        "auto" => Ok(PodcastEnrich::Auto),
        "off" => Ok(PodcastEnrich::Off),
        _ => {
            let shown = serde_yaml::to_string(raw)
                .map(|text| text.trim().to_string())
                .unwrap_or_default();
            Err(ConfigError::Invalid(format!(
                "highlights.podcasts.enrich in {} must be one of auto, off (got '{shown}')",
                path.display()
            )))
        }
    }
}

fn parse_youtube_enrich(
    raw: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<YoutubeEnrich, ConfigError> {
    let Some(raw) = raw else {
        return Ok(YoutubeEnrich::Auto);
    };
    let folded = match raw {
        serde_yaml::Value::String(text) => text.trim().to_ascii_lowercase(),
        _ => String::new(),
    };
    match folded.as_str() {
        "auto" => Ok(YoutubeEnrich::Auto),
        "off" => Ok(YoutubeEnrich::Off),
        _ => {
            let shown = serde_yaml::to_string(raw)
                .map(|text| text.trim().to_string())
                .unwrap_or_default();
            Err(ConfigError::Invalid(format!(
                "highlights.youtube.enrich in {} must be one of auto, off (got '{shown}')",
                path.display()
            )))
        }
    }
}

fn parse_youtube_api_key(
    raw: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<Option<String>, ConfigError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let Some(key) = raw.as_str().map(str::trim).filter(|key| !key.is_empty())
    else {
        return Err(ConfigError::Invalid(format!(
            "highlights.youtube.api_key in {} must be a non-empty string",
            path.display()
        )));
    };
    Ok(Some(key.to_string()))
}

pub(crate) fn parse_highlights_config(
    text: &str,
    path: &Path,
) -> Result<HighlightsConfig, ConfigError> {
    let config: RawConfig = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;

    if config
        .highlights
        .as_ref()
        .is_some_and(|highlights| highlights.pre_scan_command.is_some())
    {
        return Err(ConfigError::Invalid(format!(
            "highlights.pre_scan_command in {} was renamed; use highlights.pre_scan_hook",
            path.display()
        )));
    }

    let pre_scan_hook = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.pre_scan_hook.as_ref())
        .cloned()
        .map(|command| command.trim().to_string())
        .filter(|command| !command.is_empty());
    let audio_link_template = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.audio_link_template.clone());
    let audio_library = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.audio_library.as_ref())
        .map(|library| library.trim().to_string())
        .filter(|library| !library.is_empty());
    let listen_command = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.listen_command.as_ref())
        .map(|command| command.trim().to_string())
        .filter(|command| !command.is_empty());
    let url_routing = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.url_routing.as_ref());
    let url_routing_capture = url_routing.and_then(|routing| routing.capture);
    let url_routing_gkeep = url_routing.and_then(|routing| routing.gkeep);
    let url_routing_exclude_hosts = url_routing
        .and_then(|routing| routing.exclude_hosts.as_ref())
        .map(|hosts| {
            hosts
                .iter()
                .filter_map(|host| {
                    crate::native::url_routing::normalize_exclude_host(host)
                })
                .collect::<Vec<_>>()
        });

    let table_layout = parse_table_layout(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.table_layout.as_ref()),
        path,
    )?;
    let table_prose_words = parse_table_prose_words(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.table_prose_words.as_ref()),
        path,
    )?;

    let annotation_task_relation = config
        .highlights
        .as_ref()
        .and_then(|highlights| highlights.annotation_task_relation.as_ref())
        .map(|label| label.trim().to_string())
        .filter(|label| !label.is_empty());
    let podcast_enrich = parse_podcast_enrich(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.podcasts.as_ref())
            .and_then(|podcasts| podcasts.enrich.as_ref()),
        path,
    )?;
    let audible_chapters = parse_audible_chapters(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.audible.as_ref())
            .and_then(|audible| audible.chapters.as_ref()),
        path,
    )?;
    let youtube_enrich = parse_youtube_enrich(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.youtube.as_ref())
            .and_then(|youtube| youtube.enrich.as_ref()),
        path,
    )?;
    let youtube_api_key = parse_youtube_api_key(
        config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.youtube.as_ref())
            .and_then(|youtube| youtube.api_key.as_ref()),
        path,
    )?;

    Ok(HighlightsConfig {
        pre_scan_hook,
        audio_link_template,
        audio_library,
        listen_command,
        url_routing_capture,
        url_routing_gkeep,
        url_routing_exclude_hosts,
        ingest_on_create: config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.ingest_on_create),
        coordinate_pdf_writes: config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.coordinate_pdf_writes)
            .unwrap_or(false),
        table_layout,
        table_prose_words,
        annotation_task_relation,
        report_task_relation: config
            .highlights
            .as_ref()
            .and_then(|highlights| highlights.report_task_relation.clone()),
        podcast_enrich,
        youtube_enrich,
        youtube_api_key,
        audible_chapters,
    })
}

fn parse_priority_level(
    level: RawLevel,
    index: usize,
    property_name: &str,
    path_display: &str,
) -> Result<PriorityLevel, ConfigError> {
    let ordinal = index + 1;
    let label = level
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .ok_or_else(|| {
            ConfigError::Invalid(format!(
                "priority property \"{property_name}\" in {path_display} level #{ordinal} must define a non-empty label"
            ))
        })?
        .to_string();

    let level_ref = format!("\"{label}\"");

    let missing_value_error = || {
        ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} must define a non-empty value"
        ))
    };
    let raw_value = level
        .value
        .as_ref()
        .and_then(scalar_to_string)
        .ok_or_else(missing_value_error)?;
    let value = raw_value.trim();
    if value.is_empty() {
        return Err(missing_value_error());
    }
    if value.contains('[')
        || value.contains(']')
        || value.contains("::")
        || value.contains('\n')
    {
        return Err(ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} value cannot contain \"[\", \"]\", \"::\", or a newline"
        )));
    }
    let value = value.to_string();

    let min_days = level.min_days.ok_or_else(|| {
        ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} must define a non-negative min_days"
        ))
    })?;
    if min_days < 0 {
        return Err(ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} min_days must be non-negative"
        )));
    }
    let max_days = level.max_days.ok_or_else(|| {
        ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} must define a non-negative max_days"
        ))
    })?;
    if max_days < 0 {
        return Err(ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} max_days must be non-negative"
        )));
    }
    if min_days > max_days {
        return Err(ConfigError::Invalid(format!(
            "priority property \"{property_name}\" in {path_display} level {level_ref} min_days cannot exceed max_days"
        )));
    }

    Ok(PriorityLevel {
        label,
        value,
        min_days: min_days as u64,
        max_days: max_days as u64,
    })
}

fn scalar_to_string(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(value) => Some(value.clone()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        serde_yaml::Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPLOYED_CONFIG: &str = r#"
properties:
  - name: scheduled
    values: date
  - name: dependsOn
    values: local_task_id
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7
      - label: P2
        value: medium
        min_days: 8
        max_days: 30
      - label: P3
        value: low
        min_days: 31
        max_days: 90
      - label: P4
        value: lowest
        min_days: 91
        max_days: 365
"#;

    #[test]
    fn parses_deployed_config() {
        let property =
            parse_priority_property(DEPLOYED_CONFIG, Path::new("/config.yml"))
                .expect("valid config");
        assert_eq!(property.name(), "priority");
        assert_eq!(property.level_count(), 4);
        assert_eq!(property.labels(), "P1, P2, P3, P4");

        let expected = [
            ("P1", "high", 2, 7),
            ("P2", "medium", 8, 30),
            ("P3", "low", 31, 90),
            ("P4", "lowest", 91, 365),
        ];
        for (number, (label, value, min_days, max_days)) in
            (1u64..).zip(expected)
        {
            let level = property.level(number).expect("configured level");
            assert_eq!(level.label(), label);
            assert_eq!(level.value(), value);
            assert_eq!(level.min_days, min_days);
            assert_eq!(level.max_days, max_days);
        }
        assert!(property.level(5).is_none());
        assert!(property.level(0).is_none());
    }

    #[test]
    fn ignores_decay_and_rolls_keys() {
        fn levels_of(text: &str) -> Vec<(String, String, u64, u64)> {
            parse_priority_property(text, Path::new("/config.yml"))
                .expect("decay keys stay parseable")
                .levels()
                .iter()
                .map(|level| {
                    (
                        level.label().to_string(),
                        level.value().to_string(),
                        level.min_days,
                        level.max_days,
                    )
                })
                .collect()
        }

        let expected = levels_of(DEPLOYED_CONFIG);
        assert_eq!(expected.len(), 4);

        let with_decay_rolls = DEPLOYED_CONFIG.replacen(
            "    schedules: scheduled\n",
            "    schedules: scheduled\n    decay:\n      rolls: 2\n",
            1,
        );
        assert_eq!(levels_of(&with_decay_rolls), expected);

        let with_decay_false = DEPLOYED_CONFIG.replacen(
            "    schedules: scheduled\n",
            "    schedules: scheduled\n    decay: false\n",
            1,
        );
        assert_eq!(levels_of(&with_decay_false), expected);

        let with_level_rolls = DEPLOYED_CONFIG.replacen(
            "        max_days: 7\n",
            "        max_days: 7\n        rolls: 3\n",
            1,
        );
        assert_eq!(levels_of(&with_level_rolls), expected);
    }

    #[test]
    fn parses_highlights_pre_scan_hook() {
        let config = parse_highlights_config(
            r#"
unused_top_level: ignored
properties:
  - name: priority
    values: priority
highlights:
  pre_scan_hook: " my_custom_pre_scan "
"#,
            Path::new("/config.yml"),
        )
        .expect("valid highlights config");

        assert_eq!(config.pre_scan_hook(), Some("my_custom_pre_scan"));
    }

    #[test]
    fn parses_highlights_ingest_on_create_switch() {
        let enabled = parse_highlights_config(
            "highlights:\n  ingest_on_create: true\n",
            Path::new("/config.yml"),
        )
        .expect("valid enabled config");
        let disabled = parse_highlights_config(
            "highlights:\n  ingest_on_create: false\n",
            Path::new("/config.yml"),
        )
        .expect("valid disabled config");

        assert_eq!(enabled.ingest_on_create(), Some(true));
        assert_eq!(disabled.ingest_on_create(), Some(false));

        let absent = parse_highlights_config(
            "highlights:\n  pre_scan_hook: none\n",
            Path::new("/config.yml"),
        )
        .expect("valid config without ingest_on_create");
        assert_eq!(
            absent.ingest_on_create(),
            None,
            "omitting ingest_on_create leaves the default (on)"
        );
    }

    #[test]
    fn parses_highlights_coordinate_pdf_writes_switch() {
        let enabled = parse_highlights_config(
            "highlights:\n  coordinate_pdf_writes: true\n",
            Path::new("/config.yml"),
        )
        .expect("valid enabled config");
        let disabled = parse_highlights_config(
            "highlights:\n  coordinate_pdf_writes: false\n",
            Path::new("/config.yml"),
        )
        .expect("valid disabled config");
        let absent = parse_highlights_config(
            "highlights:\n  future_key: ignored\n",
            Path::new("/config.yml"),
        )
        .expect("valid config without switch");

        assert!(enabled.coordinate_pdf_writes());
        assert!(!disabled.coordinate_pdf_writes());
        assert!(!absent.coordinate_pdf_writes());
    }

    #[test]
    fn parses_highlights_podcasts_enrich() {
        let path = Path::new("/config.yml");
        let parse = |text: &str| parse_highlights_config(text, path);

        assert_eq!(
            parse("highlights:\n  podcasts:\n    enrich: auto\n")
                .expect("auto")
                .podcast_enrich(),
            PodcastEnrich::Auto
        );
        assert_eq!(
            parse("highlights:\n  podcasts:\n    enrich: ' OFF '\n")
                .expect("off")
                .podcast_enrich(),
            PodcastEnrich::Off
        );
        // Absent key, absent block, and no highlights at all are auto.
        for text in [
            "highlights:\n  podcasts: {}\n",
            "highlights:\n  table_layout: auto\n",
            "timezone: America/New_York\n",
        ] {
            assert_eq!(
                parse(text).expect("default").podcast_enrich(),
                PodcastEnrich::Auto,
                "{text}"
            );
        }
        assert_eq!(
            HighlightsConfig::default().podcast_enrich(),
            PodcastEnrich::Auto
        );

        for (text, shown) in [
            (
                "highlights:\n  podcasts:\n    enrich: sometimes\n",
                "sometimes",
            ),
            ("highlights:\n  podcasts:\n    enrich: false\n", "false"),
        ] {
            let error = parse(text).expect_err("unknown mode is invalid");
            assert_eq!(
                error.message(),
                format!(
                    "highlights.podcasts.enrich in /config.yml must be one of auto, off (got '{shown}')"
                )
            );
        }
    }

    #[test]
    fn parses_highlights_youtube_settings() {
        let path = Path::new("/config.yml");
        let parse = |text: &str| parse_highlights_config(text, path);
        assert_eq!(
            parse("highlights:\n  youtube: {}\n")
                .expect("default")
                .youtube_enrich(),
            YoutubeEnrich::Auto
        );
        let configured = parse(
            "highlights:\n  youtube:\n    enrich: ' OFF '\n    api_key: ' key-123 '\n",
        )
        .expect("valid YouTube configuration");
        assert_eq!(configured.youtube_enrich(), YoutubeEnrich::Off);
        assert_eq!(configured.youtube_api_key.as_deref(), Some("key-123"));
        for text in [
            "highlights:\n  youtube:\n    enrich: sometimes\n",
            "highlights:\n  youtube:\n    api_key: '   '\n",
            "highlights:\n  youtube:\n    api_key: false\n",
        ] {
            assert!(
                parse(text).is_err(),
                "invalid YouTube configuration should fail: {text}"
            );
        }
    }

    #[test]
    fn parses_highlights_audible_chapters() {
        let path = Path::new("/config.yml");
        let parse = |text: &str| parse_highlights_config(text, path);

        assert_eq!(
            parse("highlights:\n  audible:\n    chapters: auto\n")
                .expect("auto")
                .audible_chapters(),
            AudibleChapters::Auto
        );
        assert_eq!(
            parse("highlights:\n  audible:\n    chapters: ' OFF '\n")
                .expect("off")
                .audible_chapters(),
            AudibleChapters::Off
        );
        // Absent key, absent block, and no highlights at all are auto.
        for text in [
            "highlights:\n  audible: {}\n",
            "highlights:\n  table_layout: auto\n",
            "timezone: America/New_York\n",
        ] {
            assert_eq!(
                parse(text).expect("default").audible_chapters(),
                AudibleChapters::Auto,
                "{text}"
            );
        }
        assert_eq!(
            HighlightsConfig::default().audible_chapters(),
            AudibleChapters::Auto
        );

        for (text, shown) in [
            (
                "highlights:\n  audible:\n    chapters: sometimes\n",
                "sometimes",
            ),
            ("highlights:\n  audible:\n    chapters: false\n", "false"),
        ] {
            let error = parse(text).expect_err("unknown mode is invalid");
            assert_eq!(
                error.message(),
                format!(
                    "highlights.audible.chapters in /config.yml must be one of auto, off (got '{shown}')"
                )
            );
        }
    }

    #[test]
    fn parses_highlights_table_layout() {
        let path = Path::new("/config.yml");
        let auto = parse_highlights_config(
            "highlights:\n  table_layout: auto\n",
            path,
        )
        .expect("valid auto layout");
        let records = parse_highlights_config(
            "highlights:\n  table_layout: RECORDS\n",
            path,
        )
        .expect("valid records layout");
        let grid = parse_highlights_config(
            "highlights:\n  table_layout: ' grid '\n",
            path,
        )
        .expect("valid grid layout");
        let absent = parse_highlights_config(
            "highlights:\n  coordinate_pdf_writes: false\n",
            path,
        )
        .expect("valid config without layout");

        assert_eq!(auto.table_layout(), "auto");
        assert_eq!(records.table_layout(), "records");
        assert_eq!(grid.table_layout(), "grid");
        assert_eq!(absent.table_layout(), "auto");

        let error = parse_highlights_config(
            "highlights:\n  table_layout: rows\n",
            path,
        )
        .expect_err("unknown layout is invalid");
        assert!(
            error
                .message()
                .contains("highlights.table_layout in /config.yml"),
            "names the key and path: {}",
            error.message()
        );
        assert!(
            error.message().contains("auto, records, grid"),
            "names the allowed values: {}",
            error.message()
        );
    }

    #[test]
    fn parses_highlights_table_prose_words() {
        let path = Path::new("/config.yml");
        let set = parse_highlights_config(
            "highlights:\n  table_prose_words: 20\n",
            path,
        )
        .expect("valid prose words");
        let absent = parse_highlights_config(
            "highlights:\n  coordinate_pdf_writes: false\n",
            path,
        )
        .expect("valid config without prose words");

        assert_eq!(set.table_prose_words(), 20);
        assert_eq!(absent.table_prose_words(), 12);

        for text in [
            "highlights:\n  table_prose_words: 0\n",
            "highlights:\n  table_prose_words: 201\n",
            "highlights:\n  table_prose_words: many\n",
            "highlights:\n  table_prose_words: 1.5\n",
            "highlights:\n  table_prose_words: true\n",
        ] {
            let error = parse_highlights_config(text, path)
                .expect_err("out-of-range or non-integer is invalid");
            assert!(
                error.message().contains(
                    "highlights.table_prose_words in /config.yml must be an integer from 1 to 200"
                ),
                "names the key, path, and range: {}",
                error.message()
            );
        }
    }

    #[test]
    fn parses_highlights_audio_link_template() {
        let config = parse_highlights_config(
            "highlights:\n  audio_link_template: 'obsidian://open?vault={vault}&file={path}'\n",
            Path::new("/config.yml"),
        )
        .expect("valid highlights config");

        assert_eq!(
            config.audio_link_template(),
            Some("obsidian://open?vault={vault}&file={path}")
        );
    }

    #[test]
    fn parses_absent_highlights_config_as_none() {
        let config = parse_highlights_config(
            r#"
properties:
  - name: priority
    values: priority
"#,
            Path::new("/config.yml"),
        )
        .expect("valid config without highlights block");

        assert_eq!(config.pre_scan_hook(), None);
    }

    #[test]
    fn missing_gkeep_file_loads_defaults() {
        let settings =
            load_gkeep_config(Path::new("/definitely/missing/config.yml"))
                .expect("missing file gives defaults");
        assert_eq!(settings, GkeepSettings::default());
    }

    #[test]
    fn parses_full_gkeep_section_and_ignores_unknown_keys() {
        let settings = parse_gkeep_config(
            r#"
unknown_top_level: ignored
gkeep:
  email: bryanbugyi34@gmail.com
  token_command: "pass show gkeep/master_token"
  token_store_command: "pass insert -m -f gkeep/master_token"
  device_id: 3f9c0a1b2c3d4e5f
  target: gkeep_inbox.md
  timeout_secs: 300
  check_interval: 30m
  sync: on
  marks: off
  future_key: ignored
"#,
            Path::new("/config.yml"),
        )
        .expect("valid gkeep config");

        assert_eq!(
            settings,
            GkeepSettings {
                email: Some("bryanbugyi34@gmail.com".to_string()),
                token_command: Some("pass show gkeep/master_token".to_string()),
                token_store_command: Some(
                    "pass insert -m -f gkeep/master_token".to_string()
                ),
                device_id: Some("3f9c0a1b2c3d4e5f".to_string()),
                target: Some("gkeep_inbox.md".to_string()),
                timeout_secs: Some(300),
                check_interval: Some("30m".to_string()),
                sync: Some(true),
                marks: Some(false),
            }
        );
    }

    #[test]
    fn gkeep_switches_are_off_or_on() {
        for (text, expected) in
            [("on", Some(true)), ("\"off\"", Some(false)), ("~", None)]
        {
            let settings = parse_gkeep_config(
                &format!("gkeep:\n  sync: {text}\n  marks: {text}\n"),
                Path::new("/config.yml"),
            )
            .expect("valid switches");
            assert_eq!(settings.sync, expected, "{text}");
            assert_eq!(settings.marks, expected, "{text}");
        }
        for key in ["sync", "marks"] {
            for text in ["true", "yes", "1", "ON"] {
                let error = parse_gkeep_config(
                    &format!("gkeep:\n  {key}: {text}\n"),
                    Path::new("/config.yml"),
                )
                .expect_err("anything else fails");
                let expected =
                    format!("gkeep.{key} in /config.yml must be 'off' or 'on'");
                assert!(
                    error.message().contains(&expected),
                    "{key}: {text}: {}",
                    error.message()
                );
            }
        }
    }

    #[test]
    fn gkeep_check_interval_accepts_strings_and_false() {
        for (text, expected) in [
            ("check_interval: 2h", Some("2h")),
            ("check_interval: \"off\"", Some("off")),
            ("check_interval: false", Some("off")),
            ("check_interval: ~", None),
            ("email: a@b.c", None),
        ] {
            let settings = parse_gkeep_config(
                &format!("gkeep:\n  {text}\n"),
                Path::new("/config.yml"),
            )
            .expect("valid check_interval");
            assert_eq!(settings.check_interval.as_deref(), expected, "{text}");
        }
        for text in ["check_interval: true", "check_interval: 30"] {
            let error = parse_gkeep_config(
                &format!("gkeep:\n  {text}\n"),
                Path::new("/config.yml"),
            )
            .expect_err("non-duration check_interval fails");
            assert!(
                matches!(&error, ConfigError::Invalid(message)
                    if message.contains("gkeep.check_interval")),
                "{text}: {error:?}"
            );
        }
    }

    #[test]
    fn parses_absent_gkeep_section_as_defaults() {
        let settings = parse_gkeep_config(
            r#"
properties:
  - name: priority
    values: priority
"#,
            Path::new("/config.yml"),
        )
        .expect("valid config without gkeep block");

        assert_eq!(settings, GkeepSettings::default());
    }

    #[test]
    fn rejects_invalid_gkeep_yaml() {
        let error = parse_gkeep_config(
            "gkeep:\n\ttimeout_secs: [unclosed",
            Path::new("/config.yml"),
        )
        .expect_err("invalid YAML must be rejected");

        assert!(
            error.message().contains("parse /config.yml"),
            "invalid YAML must name the file: {}",
            error.message()
        );
    }

    #[test]
    fn rejects_non_numeric_gkeep_timeout() {
        let error = parse_gkeep_config(
            "gkeep:\n  timeout_secs: soon\n",
            Path::new("/config.yml"),
        )
        .expect_err("non-numeric timeout must be rejected");

        assert!(
            error.message().contains("parse /config.yml"),
            "bad value must name the file: {}",
            error.message()
        );
    }

    #[test]
    fn parses_highlights_listen_command_trimmed() {
        let config = parse_highlights_config(
            "highlights:\n  listen_command: '  sase-listen render {target} -e full -o {audio}  '\n",
            Path::new("/config.yml"),
        )
        .expect("valid highlights config");

        assert_eq!(
            config.listen_command(),
            Some("sase-listen render {target} -e full -o {audio}")
        );
    }

    #[test]
    fn blank_and_absent_listen_command_parse_as_none() {
        let blank = parse_highlights_config(
            "highlights:\n  listen_command: '   '\n",
            Path::new("/config.yml"),
        )
        .expect("valid blank highlights config");
        assert_eq!(blank.listen_command(), None);

        let absent = parse_highlights_config(
            "properties:\n  - name: priority\n    values: priority\n",
            Path::new("/config.yml"),
        )
        .expect("valid config without highlights block");
        assert_eq!(absent.listen_command(), None);
    }

    #[test]
    fn unrelated_highlights_keys_still_parse_with_listen_command() {
        let config = parse_highlights_config(
            "highlights:\n  future_key: ignored\n  listen_command: 'sase-listen render {target} -e full -o {audio}'\n",
            Path::new("/config.yml"),
        )
        .expect("unknown highlights keys stay parseable");

        assert_eq!(
            config.listen_command(),
            Some("sase-listen render {target} -e full -o {audio}")
        );
    }

    #[test]
    fn blank_highlights_pre_scan_hook_disables_file_hook() {
        let config = parse_highlights_config(
            r#"
highlights:
  pre_scan_hook: "   "
"#,
            Path::new("/config.yml"),
        )
        .expect("valid blank highlights config");

        assert_eq!(config.pre_scan_hook(), None);
    }

    #[test]
    fn rejects_legacy_highlights_pre_scan_command() {
        let error = parse_highlights_config(
            r#"
highlights:
  pre_scan_command: "my_custom_pre_scan"
"#,
            Path::new("/config.yml"),
        )
        .expect_err("legacy pre_scan_command must be rejected");

        assert!(
            error.message().contains("pre_scan_hook"),
            "legacy rejection must name the new spelling: {}",
            error.message()
        );
    }

    #[test]
    fn parses_highlights_annotation_task_relation() {
        let path = Path::new("/config.yml");
        let absent = parse_highlights_config(
            "highlights:\n  coordinate_pdf_writes: false\n",
            path,
        )
        .expect("absent key is off");
        assert_eq!(absent.annotation_task_relation(), None);

        let null = parse_highlights_config(
            "highlights:\n  annotation_task_relation:\n",
            path,
        )
        .expect("null key is off");
        assert_eq!(null.annotation_task_relation(), None);

        for text in [
            "highlights:\n  annotation_task_relation: ''\n",
            "highlights:\n  annotation_task_relation: '   '\n",
        ] {
            let off =
                parse_highlights_config(text, path).expect("empty key is off");
            assert_eq!(off.annotation_task_relation(), None);
        }

        let valid = parse_highlights_config(
            "highlights:\n  annotation_task_relation: '  inspired by  '\n",
            path,
        )
        .expect("valid label parses");
        assert_eq!(valid.annotation_task_relation(), Some("inspired by"));

        // The lenient parse never errors on a bad label; use-time
        // validation reports it instead.
        for text in [
            "highlights:\n  annotation_task_relation: 'bad | label'\n",
            "highlights:\n  annotation_task_relation: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'\n",
            "highlights:\n  annotation_task_relation: '💬 mention'\n",
        ] {
            let kept = parse_highlights_config(text, path)
                .expect("bad label stays parseable");
            assert!(
                kept.annotation_task_relation().is_some(),
                "bad label is kept raw for use-time validation"
            );
        }
    }

    fn parse(text: &str) -> Result<PriorityProperty, ConfigError> {
        parse_priority_property(text, Path::new("/config.yml"))
    }

    #[test]
    fn rejects_missing_priority_property() {
        let error = parse(
            r#"
properties:
  - name: scheduled
    values: date
"#,
        )
        .expect_err("no priority property");
        assert_eq!(
            error,
            ConfigError::Invalid(
                "no priority property is configured in /config.yml".to_string()
            )
        );
    }

    #[test]
    fn rejects_wrong_schedules_target() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: due
    levels:
      - label: P1
        value: high
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("wrong schedules");
        assert_eq!(
            error,
            ConfigError::Invalid(
                "priority property \"priority\" in /config.yml must schedule \"scheduled\"; it schedules \"due\"".to_string()
            )
        );
    }

    #[test]
    fn rejects_missing_schedules() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    levels:
      - label: P1
        value: high
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("missing schedules");
        assert_eq!(
            error,
            ConfigError::Invalid(
                "priority property \"priority\" in /config.yml must schedule \"scheduled\"".to_string()
            )
        );
    }

    #[test]
    fn rejects_empty_levels() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels: []
"#,
        )
        .expect_err("empty levels");
        assert_eq!(
            error,
            ConfigError::Invalid(
                "priority property \"priority\" in /config.yml configures no levels".to_string()
            )
        );
    }

    #[test]
    fn rejects_blank_label() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: "  "
        value: high
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("blank label");
        assert!(error.message().contains("must define a non-empty label"));
    }

    #[test]
    fn rejects_missing_value() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("missing value");
        assert!(error.message().contains("must define a non-empty value"));
    }

    #[test]
    fn rejects_blank_value() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: "  "
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("blank value");
        assert!(error.message().contains("must define a non-empty value"));
    }

    #[test]
    fn rejects_value_containing_field_syntax() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: "high::extra"
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("value with field syntax");
        assert!(error
            .message()
            .contains("cannot contain \"[\", \"]\", \"::\""));
    }

    #[test]
    fn rejects_negative_min_days() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: -1
        max_days: 1
"#,
        )
        .expect_err("negative min_days");
        assert!(error.message().contains("min_days must be non-negative"));
    }

    #[test]
    fn rejects_min_greater_than_max() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 5
        max_days: 1
"#,
        )
        .expect_err("min greater than max");
        assert!(error.message().contains("min_days cannot exceed max_days"));
    }

    #[test]
    fn rejects_non_integer_min_days() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: "soon"
        max_days: 1
"#,
        )
        .expect_err("non-integer min_days");
        assert!(matches!(error, ConfigError::Invalid(_)));
    }

    #[test]
    fn tolerates_unusual_sibling_properties() {
        let property = parse(
            r#"
properties:
  - name: tags
    values:
      - work
      - home
  - values: date
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 1
        max_days: 1
"#,
        )
        .expect("resolves priority property despite unusual siblings");
        assert_eq!(property.name(), "priority");
    }

    #[test]
    fn resolve_config_path_prefers_bob_config_file() {
        let path = resolve_config_path(
            Some(OsString::from("/explicit/config.yml")),
            Some(OsString::from("/xdg")),
            PathBuf::from("/home/user"),
        );
        assert_eq!(path, PathBuf::from("/explicit/config.yml"));
    }

    #[test]
    fn resolve_config_path_falls_back_to_xdg_config_home() {
        let path = resolve_config_path(
            None,
            Some(OsString::from("/xdg")),
            PathBuf::from("/home/user"),
        );
        assert_eq!(path, PathBuf::from("/xdg/bob/config.yml"));
    }

    #[test]
    fn resolve_config_path_expands_tilde_in_xdg_config_home() {
        let path = resolve_config_path(
            None,
            Some(OsString::from("~/xdg")),
            PathBuf::from("/home/user"),
        );
        assert_eq!(path, PathBuf::from("/home/user/xdg/bob/config.yml"));
    }

    #[test]
    fn resolve_config_path_falls_back_to_home_dot_config() {
        let path = resolve_config_path(None, None, PathBuf::from("/home/user"));
        assert_eq!(path, PathBuf::from("/home/user/.config/bob/config.yml"));
    }

    #[test]
    fn resolve_config_path_ignores_empty_env_values() {
        let path = resolve_config_path(
            Some(OsString::new()),
            Some(OsString::new()),
            PathBuf::from("/home/user"),
        );
        assert_eq!(path, PathBuf::from("/home/user/.config/bob/config.yml"));
    }

    #[test]
    fn roll_offset_stays_within_bounds_for_many_seeds() {
        let levels = [(2u64, 7u64), (8, 30), (31, 90), (91, 365)];
        for (min_days, max_days) in levels {
            let level = PriorityLevel {
                label: "P".to_string(),
                value: "v".to_string(),
                min_days,
                max_days,
            };
            let mut seen = std::collections::HashSet::new();
            for seed in 0..10_000u64 {
                let offset = level.roll_offset(seed);
                assert!(
                    offset >= min_days && offset <= max_days,
                    "offset {offset} out of [{min_days}, {max_days}] for seed {seed}"
                );
                seen.insert(offset);
            }
            if max_days - min_days < 6 {
                assert_eq!(
                    seen.len() as u64,
                    max_days - min_days + 1,
                    "expected every offset in a small span to appear"
                );
            } else {
                assert!(seen.contains(&min_days) || seen.contains(&max_days));
            }
        }
    }

    #[test]
    fn roll_offset_returns_fixed_value_when_min_equals_max() {
        let level = PriorityLevel {
            label: "P".to_string(),
            value: "v".to_string(),
            min_days: 42,
            max_days: 42,
        };
        for seed in 0..1000u64 {
            assert_eq!(level.roll_offset(seed), 42);
        }
    }

    #[test]
    fn roll_offset_p4_window_hits_both_extremes() {
        let level = PriorityLevel {
            label: "P4".to_string(),
            value: "lowest".to_string(),
            min_days: 91,
            max_days: 365,
        };
        let mut hit_min = false;
        let mut hit_max = false;
        for seed in 0..50_000u64 {
            let offset = level.roll_offset(seed);
            if offset == 91 {
                hit_min = true;
            }
            if offset == 365 {
                hit_max = true;
            }
            if hit_min && hit_max {
                break;
            }
        }
        assert!(hit_min, "never rolled the minimum offset");
        assert!(hit_max, "never rolled the maximum offset");
    }

    fn deployed_property() -> PriorityProperty {
        parse(DEPLOYED_CONFIG).expect("deployed config parses")
    }

    #[test]
    fn level_for_value_matches_exact_value_after_trim() {
        let property = deployed_property();
        assert_eq!(
            property
                .level_for_value("medium")
                .map(|level| level.label()),
            Some("P2")
        );
        assert_eq!(
            property
                .level_for_value("  medium  ")
                .map(|level| level.label()),
            Some("P2")
        );
        assert_eq!(property.level_for_value("Medium"), None);
        assert_eq!(property.level_for_value("highest"), None);
        assert_eq!(property.level_for_value(""), None);
    }

    #[test]
    fn level_by_label_matches_ascii_case_insensitively() {
        let property = deployed_property();
        assert_eq!(
            property.level_by_label("p2").map(|level| level.value()),
            Some("medium")
        );
        assert_eq!(
            property.level_by_label("P2").map(|level| level.value()),
            Some("medium")
        );
        assert_eq!(
            property.level_by_label("  p3 ").map(|level| level.value()),
            Some("low")
        );
        assert_eq!(property.level_by_label("P5"), None);
    }

    #[test]
    fn levels_exposes_every_configured_level() {
        let property = deployed_property();
        assert_eq!(
            property
                .levels()
                .iter()
                .map(|level| level.label())
                .collect::<Vec<_>>(),
            vec!["P1", "P2", "P3", "P4"]
        );
    }

    #[test]
    fn rejects_duplicate_level_values() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7
      - label: P1b
        value: high
        min_days: 2
        max_days: 7
"#,
        )
        .expect_err("duplicate values");
        assert!(error.message().contains("duplicate value"));
        assert!(error.message().contains("high"));
    }

    #[test]
    fn rejects_duplicate_level_labels() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7
      - label: P1
        value: urgent
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("duplicate labels");
        assert!(error.message().contains("duplicate label"));
    }

    #[test]
    fn rejects_labels_that_differ_only_by_case() {
        let error = parse(
            r#"
properties:
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7
      - label: p1
        value: urgent
        min_days: 1
        max_days: 1
"#,
        )
        .expect_err("case-only label difference");
        assert!(error.message().contains("duplicate label"));
    }

    #[test]
    fn missing_file_message_is_command_neutral() {
        let error = load_priority_property(Path::new("/does/not/exist.yml"))
            .expect_err("missing file");
        assert_eq!(
            error,
            ConfigError::Read(
                "priority levels need /does/not/exist.yml; run 'chezmoi apply ~/.config/bob/config.yml'".to_string()
            )
        );
        assert!(
            !error.message().contains("p:<N>")
                && !error.message().contains("$<N>"),
            "message must not name a single command: {}",
            error.message()
        );
    }

    #[test]
    fn derive_seed_is_deterministic_and_sensitive_to_every_part() {
        let first = derive_seed(42, &["notes/sase.md", "1a2b3c4d", "0"]);
        assert_eq!(first, derive_seed(42, &["notes/sase.md", "1a2b3c4d", "0"]));
        assert_ne!(first, derive_seed(43, &["notes/sase.md", "1a2b3c4d", "0"]));
        assert_ne!(
            first,
            derive_seed(42, &["notes/other.md", "1a2b3c4d", "0"])
        );
        assert_ne!(first, derive_seed(42, &["notes/sase.md", "9f8e7d6c", "0"]));
        assert_ne!(first, derive_seed(42, &["notes/sase.md", "1a2b3c4d", "1"]));
    }

    #[test]
    fn derive_seed_separator_prevents_part_boundary_collisions() {
        assert_ne!(derive_seed(7, &["ab", "c"]), derive_seed(7, &["a", "bc"]));
    }

    #[test]
    fn mix64_spreads_sequential_inputs() {
        let mut seen = std::collections::HashSet::new();
        for value in 0..1000u64 {
            seen.insert(mix64(value));
        }
        assert_eq!(seen.len(), 1000);
    }

    #[test]
    fn mistyped_plan_block_leaves_priority_loader_working() {
        let text = "properties:\n  - name: priority\n    values: priority\n    schedules: scheduled\n    levels:\n      - label: P1\n        value: high\n        min_days: 1\n        max_days: 1\nplan:\n  max_links: many\n";
        parse_priority_property(text, Path::new("/config.yml"))
            .expect("priority loader must ignore a mistyped plan block");
    }

    #[test]
    fn mistyped_plan_block_leaves_highlights_loader_working() {
        let text =
            "highlights:\n  pre_scan_hook: hook\nplan:\n  link_unblocked: \"yes\"\n";
        let config = parse_highlights_config(text, Path::new("/config.yml"))
            .expect("highlights loader must ignore a mistyped plan block");
        assert_eq!(config.pre_scan_hook(), Some("hook"));
    }

    #[test]
    fn mistyped_plan_block_leaves_gkeep_loader_working() {
        let text = "gkeep:\n  email: a@b.c\nplan:\n  exempt: GTD\n";
        let settings = parse_gkeep_config(text, Path::new("/config.yml"))
            .expect("gkeep loader must ignore a mistyped plan block");
        assert_eq!(settings.email.as_deref(), Some("a@b.c"));
    }

    #[test]
    fn mistyped_gcal_block_leaves_other_loaders_working() {
        let text = "gkeep:\n  email: a@b.c\nplan:\n  max_links: 3\nhighlights:\n  pre_scan_hook: hook\ngcal:\n  timeout_secs: soon\n";
        let settings = parse_gkeep_config(text, Path::new("/config.yml"))
            .expect("gkeep loader must ignore a mistyped gcal block");
        assert_eq!(settings.email.as_deref(), Some("a@b.c"));
        let plan = parse_plan_config(text, Path::new("/config.yml"))
            .expect("plan loader must ignore a mistyped gcal block");
        assert_eq!(plan.max_links(), 3);
        let highlights =
            parse_highlights_config(text, Path::new("/config.yml"))
                .expect("highlights loader must ignore a mistyped gcal block");
        assert_eq!(highlights.pre_scan_hook(), Some("hook"));
    }
}
