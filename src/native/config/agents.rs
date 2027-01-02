//! `agents:` config block: where agent-run notes live and which host may
//! write for dispatch.
//!
//! `agents.folder` names the vault folder that holds
//! `<folder>/<YYYY>/<stem>.md` agent notes (default `agents`).
//! `agents.writer` names the one host whose dispatch-origin writes
//! (`bob agents anchor`, and later dispatch binds, updates, and refusals)
//! are allowed; unset refuses every dispatch write (fail closed). Manual
//! binds never read it. The block is unrelated to the `agent:` signature
//! block, which names the environment variables whose values sign record
//! notes.

use std::path::{Component, Path};

use serde::Deserialize;

use super::ConfigError;
use crate::native::{pomodoro_homes::Hue, sase_opener, writer_pin::host_slug};

/// Vault folder for agent notes when `agents.folder` is unset.
pub(crate) const DEFAULT_AGENTS_FOLDER: &str = "agents";
pub(crate) const DEFAULT_EVIDENCE_LINK_HOSTS: &[&str] = &["github.com"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentsConfig {
    /// Vault-relative folder, validated: nonempty, relative, and made only
    /// of ordinary path segments.
    pub(crate) folder: String,
    /// Exact HTTPS hosts accepted for renderer-owned evidence links.
    pub(crate) evidence_link_hosts: Vec<String>,
    /// `agents.writer`: the host allowed to make dispatch-origin writes.
    pub(crate) writer: WriterPin,
    /// `agents.machines`: configured launch targets, or a malformed list
    /// that listing and manual binds ignore.
    pub(crate) machines: MachinesPin,
    /// Only automatic picks depend on this setting.
    pub(crate) capacity_pacing: CapacityPacing,
    /// `agents.capacity_pacing_waits`: whether a capture leaves `@auto` on an
    /// agent that cannot start yet. Only matters while pacing is on.
    pub(crate) capacity_pacing_waits: bool,
    /// `agents.run_log`: whether `bob agents drop --log` may file runs in
    /// Agent Logs. Off when missing.
    pub(crate) run_log: bool,
}

/// A bad switch must not disable manual routing or other agent commands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum CapacityPacing {
    #[default]
    Off,
    On,
    Invalid(String),
}

/// The `agents.writer` value. Only dispatch-origin writes read it, so a
/// malformed value refuses those writes without breaking `list`, `show`,
/// or manual binds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum WriterPin {
    /// Absent or null: every dispatch write refuses (fail closed).
    #[default]
    Unset,
    /// A trimmed, nonempty host label.
    Host(String),
    /// Not a nonempty string; the message names the key and the file.
    Invalid(String),
}

impl WriterPin {
    /// The configured host, when one is set and valid.
    pub(crate) fn host(&self) -> Option<&str> {
        match self {
            Self::Host(host) => Some(host),
            Self::Unset | Self::Invalid(_) => None,
        }
    }
}

/// One row of `agents.machines`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Ownership, plugins, and grammar read these rows next.
pub(crate) struct AgentMachine {
    pub(crate) name: String,
    /// The hostnames and old names this machine goes by besides its name, as
    /// slugs.
    pub(crate) hosts: Vec<String>,
    pub(crate) label: String,
    pub(crate) color: Hue,
    pub(crate) key: Option<char>,
    pub(crate) gateway_url: Option<String>,
    /// Whether automatic picks may use this machine. Defaults to true.
    pub(crate) capacity_pacing: bool,
    /// Its absence is normal, so a recorded day without it can be complete.
    pub(crate) sleeps: bool,
}

impl AgentMachine {
    /// Whether this slug of a hostname is this machine's.
    fn is(&self, host: &str) -> bool {
        self.name == host || self.hosts.iter().any(|item| item == host)
    }

    /// The row a person means by `written`: its name, or a name in its
    /// `hosts`, in any ASCII case. Text that is no machine slug never matches,
    /// even when a hostname would: only [`MachinesPin::name_of`] normalizes.
    pub(crate) fn written_as<'a>(
        machines: &'a [Self],
        written: &str,
    ) -> Option<&'a Self> {
        let slug = sase_opener::machine_slug(written)
            .filter(|slug| slug.len() == written.len())?;
        machines.iter().find(|machine| machine.is(&slug))
    }
}

/// The `agents.machines` value. A malformed list never breaks `list`,
/// `show`, or manual binds; dispatch writes and named-machine routing
/// refuse with `config_invalid`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum MachinesPin {
    /// Absent or null: machine addressing is off.
    #[default]
    Unset,
    /// Ordered, unique, valid rows. `agents.writer` is a member when set.
    Configured(Vec<AgentMachine>),
    /// Not a valid list; the message names the key and the file.
    Invalid(String),
}

impl MachinesPin {
    #[allow(dead_code)] // Ownership looks up configured rows by name.
    pub(crate) fn configured(&self) -> Option<&[AgentMachine]> {
        match self {
            Self::Configured(machines) => Some(machines),
            Self::Unset | Self::Invalid(_) => None,
        }
    }

    /// The rows capture offers a choice between. One machine is no choice,
    /// so a menu needs at least two.
    pub(crate) fn choices(&self) -> Option<&[AgentMachine]> {
        self.configured().filter(|machines| machines.len() >= 2)
    }

    /// The name of the machine with this hostname, or the hostname itself
    /// when no row has it.
    pub(crate) fn name_of<'a>(&'a self, hostname: &'a str) -> &'a str {
        let slug = host_slug(hostname);
        self.configured()
            .unwrap_or_default()
            .iter()
            .find(|machine| machine.is(&slug))
            .map_or(hostname, |machine| &machine.name)
    }

    /// See [`AgentMachine::written_as`]. An absent or malformed list has no
    /// rows to mean.
    pub(crate) fn written_as(&self, written: &str) -> Option<&AgentMachine> {
        AgentMachine::written_as(self.configured()?, written)
    }

    pub(crate) fn invalid_message(&self) -> Option<&str> {
        match self {
            Self::Invalid(message) => Some(message),
            Self::Unset | Self::Configured(_) => None,
        }
    }
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            folder: DEFAULT_AGENTS_FOLDER.to_owned(),
            evidence_link_hosts: DEFAULT_EVIDENCE_LINK_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            writer: WriterPin::Unset,
            machines: MachinesPin::Unset,
            capacity_pacing: CapacityPacing::Off,
            capacity_pacing_waits: false,
            run_log: false,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawAgentsRoot {
    #[serde(default)]
    agents: Option<serde_yaml::Value>,
}

/// Load the `agents:` block. A missing file uses the defaults; a document
/// that does not parse or a malformed `agents:` block is a configuration
/// error naming the key. Only the `agents:` block is read, so unrelated
/// blocks never break agent-note commands.
pub(crate) fn load_agents_config(
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    match read_config_text(path)? {
        Some(text) => parse_agents_config(&text, path),
        None => Ok(AgentsConfig::default()),
    }
}

/// [`load_agents_config`] for readers that run on every keystroke. It parses
/// only the lines of the `agents:` block when it can, because the rest of
/// the file takes most of a millisecond, so it does not notice an error
/// elsewhere in the file.
pub(crate) fn load_agents_block(
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    let Some(text) = read_config_text(path)? else {
        return Ok(AgentsConfig::default());
    };
    agents_block(&text)
        .and_then(|block| parse_agents_config(block, path).ok())
        .map_or_else(|| parse_agents_config(&text, path), Ok)
}

/// The top-level `agents:` line and the indented, blank, and comment lines
/// under it.
fn agents_block(text: &str) -> Option<&str> {
    let start = if text.starts_with("agents:") {
        0
    } else {
        text.find("\nagents:")? + 1
    };
    let mut end = start;
    for (index, line) in text[start..].split_inclusive('\n').enumerate() {
        if index > 0 && !line.starts_with([' ', '\t', '#', '\r', '\n']) {
            break;
        }
        end += line.len();
    }
    Some(&text[start..end])
}

/// The config file's text, or `None` when there is no file.
fn read_config_text(path: &Path) -> Result<Option<String>, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ConfigError::Read(format!(
            "read {}: {error}",
            path.display()
        ))),
    }
}

pub(crate) fn parse_agents_config(
    text: &str,
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    let root: RawAgentsRoot = serde_yaml::from_str(text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    agents_config(root.agents, path)
}

/// The `agents` block of a config that is already parsed.
pub(super) fn agents_config(
    agents: Option<serde_yaml::Value>,
    path: &Path,
) -> Result<AgentsConfig, ConfigError> {
    let Some(agents) = agents else {
        return Ok(AgentsConfig::default());
    };
    if agents.is_null() {
        return Ok(AgentsConfig::default());
    }
    let serde_yaml::Value::Mapping(mapping) = agents else {
        return Err(ConfigError::Invalid(format!(
            "agents in {} must be a mapping",
            path.display()
        )));
    };
    let writer = parse_writer(&mapping, path);
    let machines = parse_machines(&mapping, path, &writer);
    let (capacity_pacing, capacity_pacing_waits) =
        parse_capacity_pacing(&mapping, path);
    let evidence_link_hosts = parse_evidence_link_hosts(&mapping, path)?;
    let run_log = parse_run_log(&mapping, path)?;
    let key = serde_yaml::Value::String("folder".to_owned());
    let folder = match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => {
            return Ok(AgentsConfig {
                writer,
                machines,
                capacity_pacing,
                capacity_pacing_waits,
                evidence_link_hosts,
                run_log,
                ..AgentsConfig::default()
            });
        }
        Some(serde_yaml::Value::String(folder)) => folder.trim().to_owned(),
        Some(_) => {
            return Err(ConfigError::Invalid(format!(
                "agents.folder in {} must be a string",
                path.display()
            )));
        }
    };
    if folder.is_empty() {
        return Err(ConfigError::Invalid(format!(
            "agents.folder in {} must not be empty",
            path.display()
        )));
    }
    if !is_plain_relative_folder(&folder) {
        return Err(ConfigError::Invalid(format!(
            "agents.folder in {} must be a relative path without parent \
             segments",
            path.display()
        )));
    }
    Ok(AgentsConfig {
        folder: folder.trim_end_matches('/').to_owned(),
        evidence_link_hosts,
        writer,
        machines,
        capacity_pacing,
        capacity_pacing_waits,
        run_log,
    })
}

/// `agents.capacity_pacing` and `agents.capacity_pacing_waits`. While pacing
/// is off, nothing reads the second one, mistake or not.
fn parse_capacity_pacing(
    mapping: &serde_yaml::Mapping,
    path: &Path,
) -> (CapacityPacing, bool) {
    let switch = |key: &str| match mapping.get(key) {
        None => Ok(false),
        Some(serde_yaml::Value::Bool(is_on)) => Ok(*is_on),
        Some(_) => Err(CapacityPacing::Invalid(format!(
            "agents.{key} in {} must be true or false",
            path.display()
        ))),
    };
    match (switch("capacity_pacing"), switch("capacity_pacing_waits")) {
        (Ok(false), _) => (CapacityPacing::Off, false),
        (Ok(true), Ok(waits)) => (CapacityPacing::On, waits),
        (Err(invalid), _) | (_, Err(invalid)) => (invalid, false),
    }
}

/// `agents.run_log`: a plain boolean, off when absent or null.
fn parse_run_log(
    mapping: &serde_yaml::Mapping,
    path: &Path,
) -> Result<bool, ConfigError> {
    match mapping.get("run_log") {
        None | Some(serde_yaml::Value::Null) => Ok(false),
        Some(serde_yaml::Value::Bool(is_on)) => Ok(*is_on),
        Some(_) => Err(ConfigError::Invalid(format!(
            "agents.run_log in {} must be true or false",
            path.display()
        ))),
    }
}

/// `agents.evidence_link_hosts`: exact host names, defaulting to GitHub.
fn parse_evidence_link_hosts(
    mapping: &serde_yaml::Mapping,
    path: &Path,
) -> Result<Vec<String>, ConfigError> {
    let key = serde_yaml::Value::String("evidence_link_hosts".to_owned());
    let Some(value) = mapping.get(&key) else {
        return Ok(DEFAULT_EVIDENCE_LINK_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect());
    };
    if value.is_null() {
        return Ok(DEFAULT_EVIDENCE_LINK_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect());
    }
    let serde_yaml::Value::Sequence(hosts) = value else {
        return Err(ConfigError::Invalid(format!(
            "agents.evidence_link_hosts in {} must be a sequence of host names",
            path.display()
        )));
    };
    let mut normalized = Vec::with_capacity(hosts.len());
    for host in hosts {
        let serde_yaml::Value::String(host) = host else {
            return Err(ConfigError::Invalid(format!(
                "agents.evidence_link_hosts in {} must contain only host names",
                path.display()
            )));
        };
        let host = host.trim().to_ascii_lowercase();
        let valid = !host.is_empty()
            && host.len() <= 253
            && host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.as_bytes()[0].is_ascii_alphanumeric()
                    && label
                        .as_bytes()
                        .last()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && label.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || byte == b'-'
                    })
            });
        if !valid {
            return Err(ConfigError::Invalid(format!(
                "agents.evidence_link_hosts in {} contains invalid host {host:?}",
                path.display()
            )));
        }
        if !normalized.contains(&host) {
            normalized.push(host);
        }
    }
    Ok(normalized)
}

/// `agents.machines`: an ordered list of launch targets. Any malformed
/// value is [`MachinesPin::Invalid`], never a load error.
fn parse_machines(
    mapping: &serde_yaml::Mapping,
    path: &Path,
    writer: &WriterPin,
) -> MachinesPin {
    let key = serde_yaml::Value::String("machines".to_owned());
    match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => MachinesPin::Unset,
        Some(serde_yaml::Value::Sequence(items)) => {
            match parse_machine_rows(items, path) {
                Ok(machines) => require_writer_member(machines, writer, path),
                Err(message) => MachinesPin::Invalid(message),
            }
        }
        Some(_) => MachinesPin::Invalid(format!(
            "agents.machines in {} must be a sequence of machine mappings",
            path.display()
        )),
    }
}

fn parse_machine_rows(
    items: &[serde_yaml::Value],
    path: &Path,
) -> Result<Vec<AgentMachine>, String> {
    let path_display = path.display().to_string();
    let mut machines = Vec::with_capacity(items.len());
    let mut names = Vec::new();
    let mut keys = Vec::new();
    for item in items {
        let serde_yaml::Value::Mapping(row) = item else {
            return Err(format!(
                "agents.machines in {path_display} must contain only mappings"
            ));
        };
        let name = required_string(row, "name", &path_display)?;
        if name.eq_ignore_ascii_case("auto") {
            return Err(format!(
                "agents.machines[].name in {path_display} cannot be auto because it is reserved for %sase:auto"
            ));
        }
        let Some(slug) = sase_opener::machine_slug(&name) else {
            return Err(format!(
                "agents.machines[].name in {path_display} must be a lowercase slug; got {name:?}"
            ));
        };
        if slug != name.trim() {
            return Err(format!(
                "agents.machines[].name in {path_display} must be a lowercase slug; got {name:?}"
            ));
        }
        if names.iter().any(|seen: &String| seen == &slug) {
            return Err(format!(
                "agents.machines in {path_display} repeats the name {slug}"
            ));
        }
        let hosts = parse_machine_hosts(row, &path_display)?;
        let label = required_string(row, "label", &path_display)?;
        if label.is_empty() {
            return Err(format!(
                "agents.machines[].label in {path_display} must not be empty"
            ));
        }
        let color = parse_machine_color(row, &path_display)?;
        let key = parse_machine_key(row, &slug, &path_display)?;
        if let Some(letter) = key {
            if keys.contains(&letter) {
                return Err(format!(
                    "agents.machines in {path_display} repeats the key {letter}"
                ));
            }
            keys.push(letter);
        }
        let gateway_url = optional_string(row, "gateway_url", &path_display)?;
        let capacity_pacing = match row.get("capacity_pacing") {
            None => true,
            Some(serde_yaml::Value::Bool(allowed)) => *allowed,
            Some(_) => {
                return Err(format!(
                    "agents.machines[].capacity_pacing in {path_display} must be true or false"
                ));
            }
        };
        let sleeps = parse_machine_sleeps(row, &path_display)?;
        names.push(slug.clone());
        machines.push(AgentMachine {
            name: slug,
            hosts,
            label,
            color,
            key,
            gateway_url,
            capacity_pacing,
            sleeps,
        });
    }
    require_one_machine_per_host(&machines, &path_display)?;
    Ok(machines)
}

/// `agents.machines[].sleeps`: `true` or `false`, and `false` when unset.
fn parse_machine_sleeps(
    row: &serde_yaml::Mapping,
    path_display: &str,
) -> Result<bool, String> {
    match row.get("sleeps") {
        None | Some(serde_yaml::Value::Null) => Ok(false),
        Some(serde_yaml::Value::Bool(sleeps)) => Ok(*sleeps),
        Some(_) => Err(format!(
            "agents.machines[].sleeps in {path_display} must be true or false"
        )),
    }
}

/// `agents.machines[].hosts`: hostnames, compared as slugs like every other
/// host label.
fn parse_machine_hosts(
    row: &serde_yaml::Mapping,
    path_display: &str,
) -> Result<Vec<String>, String> {
    let entries = match row.get("hosts") {
        None | Some(serde_yaml::Value::Null) => return Ok(Vec::new()),
        Some(serde_yaml::Value::Sequence(entries)) => entries,
        Some(_) => {
            return Err(format!(
                "agents.machines[].hosts in {path_display} must be a list of hostnames"
            ));
        }
    };
    entries
        .iter()
        .map(|entry| entry.as_str().map(host_slug).unwrap_or_default())
        .map(|slug| {
            if slug.is_empty() {
                Err(format!(
                    "agents.machines[].hosts in {path_display} must hold only nonempty hostnames"
                ))
            } else if slug == "auto" {
                Err(format!(
                    "agents.machines[].hosts in {path_display} cannot include auto because it is reserved for %sase:auto"
                ))
            } else {
                Ok(slug)
            }
        })
        .collect()
}

/// A hostname has to say which machine it is.
fn require_one_machine_per_host(
    machines: &[AgentMachine],
    path_display: &str,
) -> Result<(), String> {
    for machine in machines {
        for host in &machine.hosts {
            let other = machines
                .iter()
                .find(|other| other.name != machine.name && other.is(host));
            if let Some(other) = other {
                return Err(format!(
                    "agents.machines[].hosts in {path_display} gives {host} to both {} and {}",
                    machine.name, other.name
                ));
            }
        }
    }
    Ok(())
}

fn require_writer_member(
    machines: Vec<AgentMachine>,
    writer: &WriterPin,
    path: &Path,
) -> MachinesPin {
    match writer {
        WriterPin::Host(host) => {
            let slug = host_slug(host);
            if machines.iter().any(|machine| machine.name == slug) {
                MachinesPin::Configured(machines)
            } else {
                MachinesPin::Invalid(format!(
                    "agents.writer in {} must name a configured agents.machines entry; {host} is not a member",
                    path.display()
                ))
            }
        }
        WriterPin::Unset | WriterPin::Invalid(_) => {
            MachinesPin::Configured(machines)
        }
    }
}

fn required_string(
    row: &serde_yaml::Mapping,
    field: &str,
    path_display: &str,
) -> Result<String, String> {
    let key = serde_yaml::Value::String(field.to_owned());
    match row.get(&key) {
        Some(serde_yaml::Value::String(value)) => Ok(value.trim().to_owned()),
        Some(_) => Err(format!(
            "agents.machines[].{field} in {path_display} must be a string"
        )),
        None => Err(format!(
            "agents.machines[].{field} in {path_display} is required"
        )),
    }
}

fn optional_string(
    row: &serde_yaml::Mapping,
    field: &str,
    path_display: &str,
) -> Result<Option<String>, String> {
    let key = serde_yaml::Value::String(field.to_owned());
    match row.get(&key) {
        None | Some(serde_yaml::Value::Null) => Ok(None),
        Some(serde_yaml::Value::String(value)) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }
        Some(_) => Err(format!(
            "agents.machines[].{field} in {path_display} must be a string"
        )),
    }
}

fn parse_machine_color(
    row: &serde_yaml::Mapping,
    path_display: &str,
) -> Result<Hue, String> {
    let raw = required_string(row, "color", path_display)?;
    Hue::parse(&raw).ok_or_else(|| {
        format!(
            "agents.machines[].color in {path_display} must be blue, orange, aqua, yellow, magenta, green, violet, or red; got {raw:?}"
        )
    })
}

fn parse_machine_key(
    row: &serde_yaml::Mapping,
    name: &str,
    path_display: &str,
) -> Result<Option<char>, String> {
    let Some(raw) = optional_string(row, "key", path_display)? else {
        return Ok(None);
    };
    let mut chars = raw.chars();
    let Some(letter) = chars.next() else {
        return Ok(None);
    };
    if chars.next().is_some() || !letter.is_ascii_alphabetic() {
        return Err(format!(
            "agents.machines[].key in {path_display} must be one letter of the name {name}; got {raw:?}"
        ));
    }
    let letter = letter.to_ascii_lowercase();
    if !name.contains(letter) {
        return Err(format!(
            "agents.machines[].key in {path_display} must be one letter of the name {name}; got {raw:?}"
        ));
    }
    Ok(Some(letter))
}

/// `agents.writer`: a nonempty host label, or unset (null or absent).
/// Any other value is [`WriterPin::Invalid`], never a load error.
fn parse_writer(mapping: &serde_yaml::Mapping, path: &Path) -> WriterPin {
    let key = serde_yaml::Value::String("writer".to_owned());
    match mapping.get(&key) {
        None | Some(serde_yaml::Value::Null) => WriterPin::Unset,
        Some(serde_yaml::Value::String(writer))
            if !writer.trim().is_empty() =>
        {
            WriterPin::Host(writer.trim().to_owned())
        }
        Some(_) => WriterPin::Invalid(format!(
            "agents.writer in {} must be a nonempty host label",
            path.display()
        )),
    }
}

/// A relative path made only of ordinary segments: no root, no `.`/`..`,
/// and no hidden (dot-prefixed) segment that note walkers would skip.
fn is_plain_relative_folder(folder: &str) -> bool {
    let path = Path::new(folder);
    let mut any = false;
    for component in path.components() {
        let Component::Normal(segment) = component else {
            return false;
        };
        if segment.to_str().is_none_or(|text| text.starts_with('.')) {
            return false;
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_loader_agrees_with_the_whole_config() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("config.yml");
        assert_eq!(
            load_agents_block(&path).expect("no file"),
            AgentsConfig::default()
        );
        for (text, folder) in [
            ("vault: ~/bob\n", DEFAULT_AGENTS_FOLDER),
            ("agents:\n  folder: runs\n", "runs"),
            (
                "vault: ~/bob\nagents: # where runs live\n  # a note\n\n# another\n  \
                 folder: runs/bots\ngcal:\n  folder: other\n",
                "runs/bots",
            ),
            ("agents: {folder: runs}\ngcal: {}\n", "runs"),
            ("\"agents\":\n  folder: runs\n", "runs"),
            ("base: &base runs\nagents:\n  folder: *base\n", "runs"),
            ("agents:\ngcal:\n  folder: other\n", DEFAULT_AGENTS_FOLDER),
            (
                "agents:\n  writer: athena\n  machines:\n    - name: athena\n\
                 vault: ~/bob\n",
                DEFAULT_AGENTS_FOLDER,
            ),
        ] {
            std::fs::write(&path, text).expect("config");
            let block = load_agents_block(&path).expect(text);
            assert_eq!(block.folder, folder, "{text}");
            assert_eq!(block, load_agents_config(&path).expect(text), "{text}");
        }
        std::fs::write(&path, "agents:\n  folder: ../up\n").expect("config");
        assert!(load_agents_block(&path).is_err());
        assert!(load_agents_config(&path).is_err());
    }
    use crate::native::pomodoro_homes::Hue;

    fn parse(text: &str) -> Result<AgentsConfig, ConfigError> {
        parse_agents_config(text, Path::new("/config.yml"))
    }

    #[test]
    fn absent_and_null_blocks_use_the_default_folder() {
        for text in [
            "plan: {}\n",
            "agents: null\n",
            "agents: {}\n",
            "agents:\n  folder: null\n",
        ] {
            assert_eq!(parse(text).expect(text), AgentsConfig::default());
        }
        assert_eq!(AgentsConfig::default().folder, "agents");
    }

    #[test]
    fn folder_override_is_trimmed_and_kept_relative() {
        let config = parse("agents:\n  folder: ' runs/agents/ '\n")
            .expect("valid folder");
        assert_eq!(config.folder, "runs/agents");
    }

    #[test]
    fn evidence_link_hosts_default_to_github_and_accept_exact_hosts() {
        let defaults = parse("agents: {}\n").expect("defaults");
        assert_eq!(defaults.evidence_link_hosts, vec!["github.com"]);
        let configured = parse(
            "agents:\n  evidence_link_hosts: [GitHub.com, docs.example.test]\n",
        )
        .expect("configured hosts");
        assert_eq!(
            configured.evidence_link_hosts,
            vec!["github.com", "docs.example.test"]
        );
        assert!(parse("agents:\n  evidence_link_hosts: []\n")
            .expect("empty allowlist")
            .evidence_link_hosts
            .is_empty());
    }

    #[test]
    fn evidence_link_hosts_reject_urls_and_malformed_values() {
        for text in [
            "agents:\n  evidence_link_hosts: https://github.com\n",
            "agents:\n  evidence_link_hosts: [github.com:443]\n",
            "agents:\n  evidence_link_hosts: [bad host]\n",
            "agents:\n  evidence_link_hosts: [github.com, 3]\n",
        ] {
            let error = parse(text).expect_err(text);
            assert!(
                error.to_string().contains("evidence_link_hosts"),
                "{error}"
            );
        }
    }

    #[test]
    fn run_log_is_a_boolean_that_is_off_when_missing() {
        for text in [
            "",
            "agents:\n",
            "agents:\n  folder: bots\n",
            "agents:\n  run_log:\n",
        ] {
            assert!(!parse(text).expect(text).run_log, "{text}");
        }
        for (word, is_on) in [("true", true), ("false", false)] {
            for folder in ["", "  folder: bots\n"] {
                let text = format!("agents:\n  run_log: {word}\n{folder}");
                assert_eq!(parse(&text).expect(&text).run_log, is_on, "{text}");
            }
        }
        for word in ["\"true\"", "1", "[true]"] {
            let error = parse(&format!("agents:\n  run_log: {word}\n"))
                .expect_err(word);
            assert!(error.to_string().contains("agents.run_log"), "{error}");
        }
    }

    #[test]
    fn writer_is_an_optional_trimmed_host_label() {
        assert_eq!(
            parse("agents: {}\n").expect("empty").writer,
            WriterPin::Unset
        );
        assert_eq!(
            parse("agents:\n  writer: null\n").expect("null").writer,
            WriterPin::Unset
        );
        let config = parse("agents:\n  writer: ' athena '\n").expect("writer");
        assert_eq!(config.writer.host(), Some("athena"));
        assert_eq!(config.folder, DEFAULT_AGENTS_FOLDER);
        let config = parse("agents:\n  folder: bots\n  writer: athena\n")
            .expect("both keys");
        assert_eq!(config.folder, "bots");
        assert_eq!(config.writer.host(), Some("athena"));
    }

    #[test]
    fn a_malformed_writer_never_breaks_the_folder() {
        for text in [
            "agents:\n  writer: ''\n",
            "agents:\n  writer: 3\n",
            "agents:\n  folder: bots\n  writer: [athena]\n",
        ] {
            let config = parse(text).expect(text);
            let WriterPin::Invalid(message) = &config.writer else {
                panic!("{text}: {:?}", config.writer);
            };
            assert!(message.contains("agents.writer"), "{text}: {message}");
            assert_eq!(config.writer.host(), None);
        }
    }

    #[test]
    fn unknown_sub_keys_are_ignored() {
        let config = parse("agents:\n  folder: bots\n  future: 1\n")
            .expect("valid block");
        assert_eq!(config.folder, "bots");
    }

    #[test]
    fn malformed_values_are_errors_naming_the_key() {
        for text in [
            "agents: [1]\n",
            "agents:\n  folder: 3\n",
            "agents:\n  folder: ''\n",
            "agents:\n  folder: /abs\n",
            "agents:\n  folder: ../out\n",
            "agents:\n  folder: a/../b\n",
            "agents:\n  folder: .hidden\n",
        ] {
            let error = parse(text).expect_err(text);
            assert!(error.message().contains("agents"), "{text}: {error}");
        }
    }

    #[test]
    fn the_signature_block_is_a_different_key() {
        let config = parse("agent:\n  name_env: [SASE_AGENT_NAME]\n")
            .expect("agent block is ignored here");
        assert_eq!(config, AgentsConfig::default());
    }

    fn two_machines() -> &'static str {
        "\
agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
      key: t
      gateway_url: https://athena.example/gateway
    - name: apollo
      label: rendezvous server
      color: orange
      key: p
      sleeps: true
"
    }

    #[test]
    fn both_config_readers_see_pacing_and_machine_exclusions() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("config.yml");
        let text = two_machines().replace(
            "  writer:",
            "  folder: bots\n  capacity_pacing: true\n  writer:",
        ) + "      capacity_pacing: false\ngcal: {}\n";
        std::fs::write(&path, text).expect("write config");
        let config = load_agents_block(&path).expect("block");
        assert_eq!(config, load_agents_config(&path).expect("full config"));
        assert_eq!(config.capacity_pacing, CapacityPacing::On);
        let rows = config.machines.configured().expect("rows");
        assert!(rows[0].capacity_pacing);
        assert!(!rows[1].capacity_pacing);
        assert_eq!(config.machines.written_as("apollo"), Some(&rows[1]));
        assert_eq!(
            parse(two_machines()).unwrap().capacity_pacing,
            CapacityPacing::Off
        );
    }

    #[test]
    fn waiting_agents_are_a_second_switch_behind_pacing() {
        let read = |keys: &str| {
            let text = two_machines()
                .replace("  writer:", &format!("{keys}  writer:"));
            let config = parse(&text).expect("config");
            (config.capacity_pacing, config.capacity_pacing_waits)
        };
        let on = "  capacity_pacing: true\n";
        let waits = "  capacity_pacing_waits: true\n";
        assert_eq!(read(on), (CapacityPacing::On, false));
        assert_eq!(read(&format!("{on}{waits}")), (CapacityPacing::On, true));
        assert_eq!(read(waits), (CapacityPacing::Off, false));
        let bad = "  capacity_pacing_waits: soon\n";
        assert_eq!(read(bad), (CapacityPacing::Off, false));
        let invalid = CapacityPacing::Invalid(
            "agents.capacity_pacing_waits in /config.yml must be true or false"
                .to_owned(),
        );
        assert_eq!(read(&format!("{on}{bad}")), (invalid, false));
    }

    #[test]
    fn malformed_pacing_only_invalidates_the_affected_setting() {
        for bad in ["on", "'true'", "1", "[false]"] {
            let key = format!("capacity_pacing: {bad}");
            let top =
                parse(&format!("{}  {key}\n", two_machines())).expect(bad);
            assert!(top.machines.configured().is_some());
            assert_eq!(top.writer.host(), Some("athena"));
            assert_eq!(top.capacity_pacing, CapacityPacing::Invalid(
                "agents.capacity_pacing in /config.yml must be true or false".to_owned()
            ));

            let row =
                parse(&format!("{}      {key}\n", two_machines())).expect(bad);
            assert_eq!(row.machines.invalid_message(), Some(
                "agents.machines[].capacity_pacing in /config.yml must be true or false"
            ));
        }
    }

    #[test]
    fn auto_is_reserved_even_when_pacing_is_off() {
        for name in ["auto", "AuTO", "AUTO"] {
            let text = two_machines()
                .replace("name: apollo", &format!("name: {name}"));
            for machines in [
                parse(&text).expect(name).machines,
                with_mac(&format!("[{name}]")),
            ] {
                let message = machines.invalid_message().expect(name);
                assert!(
                    message.contains("reserved") && message.contains("auto"),
                    "{message}"
                );
            }
        }
    }

    #[test]
    fn machines_are_ordered_and_keep_optional_fields() {
        let config = parse(two_machines()).expect("valid machines");
        let MachinesPin::Configured(machines) = config.machines else {
            panic!("{:?}", config.machines);
        };
        assert_eq!(machines.len(), 2);
        assert_eq!(machines[0].name, "athena");
        assert_eq!(machines[0].label, "home server");
        assert_eq!(machines[0].color, Hue::Blue);
        assert_eq!(machines[0].key, Some('t'));
        assert_eq!(
            machines[0].gateway_url.as_deref(),
            Some("https://athena.example/gateway")
        );
        assert_eq!(machines[1].name, "apollo");
        assert_eq!(machines[1].color, Hue::Orange);
        assert_eq!(machines[1].key, Some('p'));
        assert_eq!(machines[1].gateway_url, None);
        assert!(!machines[0].sleeps);
        assert!(machines[1].sleeps);
        assert_eq!(config.writer.host(), Some("athena"));
    }

    #[test]
    fn a_malformed_machines_list_never_breaks_the_folder() {
        for text in [
            "agents:\n  folder: bots\n  machines: athena\n",
            "agents:\n  folder: bots\n  machines:\n    - athena\n",
            "agents:\n  writer: athena\n  machines:\n    - name: athena\n      label: home\n      color: teal\n",
            "agents:\n  writer: athena\n  machines:\n    - name: Athena\n      label: home\n      color: blue\n",
            "agents:\n  writer: athena\n  machines:\n    - name: athena\n      label: home\n      color: blue\n    - name: athena\n      label: other\n      color: orange\n",
            "agents:\n  writer: athena\n  machines:\n    - name: athena\n      label: home\n      color: blue\n      key: x\n",
            "agents:\n  writer: athena\n  machines:\n    - name: athena\n      label: home\n      color: blue\n      key: t\n    - name: apollo\n      label: other\n      color: orange\n      key: t\n",
            "agents:\n  writer: athena\n  machines: []\n",
            "agents:\n  writer: athena\n  machines:\n    - name: apollo\n      label: other\n      color: orange\n",
            "agents:\n  folder: bots\n  machines:\n    - name: athena\n      label: home\n      color: blue\n      gateway_url: 3\n",
            "agents:\n  folder: bots\n  machines:\n    - name: athena\n      hosts: server\n      label: home\n      color: blue\n",
            "agents:\n  folder: bots\n  machines:\n    - name: athena\n      label: home\n      color: blue\n      sleeps: often\n",
        ] {
            let config = parse(text).expect(text);
            let MachinesPin::Invalid(message) = &config.machines else {
                panic!("{text}: {:?}", config.machines);
            };
            assert!(
                message.contains("agents.machines")
                    || message.contains("agents.writer"),
                "{text}: {message}"
            );
            assert_eq!(config.machines.configured(), None);
            if text.contains("folder: bots") {
                assert_eq!(config.folder, "bots");
            } else {
                assert_eq!(config.folder, DEFAULT_AGENTS_FOLDER);
            }
        }
    }

    /// `athena`, and a `mac` with these `hosts`.
    fn with_mac(hosts: &str) -> MachinesPin {
        let text = format!(
            "agents:\n  machines:\n    - {{name: athena, hosts: [server], label: home, color: blue}}\n    - {{name: mac, hosts: {hosts}, label: MacBook, color: green}}\n"
        );
        parse(&text).expect(&text).machines
    }

    #[test]
    fn a_machine_is_known_by_its_name_and_its_hosts() {
        let machines =
            with_mac("[Kellys-MacBook-Pro.local, kellys-mbp, mac, kellys-mbp]");
        for host in [
            "mac",
            "Mac",
            "kellys-macbook-pro-local",
            "Kellys-MacBook-Pro.local",
            "kellys-mbp",
        ] {
            assert_eq!(machines.name_of(host), "mac", "{host}");
        }
        assert_eq!(machines.name_of("server"), "athena");
        // One label of a hostname is another hostname.
        for host in ["kellys-macbook-pro", "Studio.local", ""] {
            assert_eq!(machines.name_of(host), host);
        }
    }

    #[test]
    fn a_written_name_means_the_row_that_has_it() {
        let machines = with_mac("[Kellys-MacBook-Pro.local, old-mac, 2nd-mac]");
        for (written, name) in [
            ("mac", "mac"),
            ("MAC", "mac"),
            ("Old-Mac", "mac"),
            ("kellys-macbook-pro-local", "mac"),
            ("server", "athena"),
        ] {
            let machine = machines.written_as(written).expect(written);
            assert_eq!(machine.name, name, "{written}");
        }
        // Each of these is a hostname of the Mac, and none is a slug that a
        // person can write for a machine.
        for written in ["Kellys-MacBook-Pro.local", "2nd-mac", "old-mac."] {
            assert_eq!(machines.name_of(written), "mac", "{written}");
            assert_eq!(machines.written_as(written), None, "{written}");
        }
        for written in ["", " mac", "@mac", "old", "old_mac", "zeus"] {
            assert_eq!(machines.written_as(written), None, "{written:?}");
        }
        for off in [MachinesPin::Unset, with_mac("[server]")] {
            assert_eq!(off.written_as("mac"), None);
        }
    }

    #[test]
    fn the_writer_is_a_row_name_and_not_an_old_one() {
        let text = "agents:\n  writer: mac\n  machines:\n    - {name: hypnos, hosts: [mac], label: MacBook, color: green}\n";
        let machines = parse(text).expect(text).machines;
        let message = machines.invalid_message().expect("no such row");
        assert!(message.contains("mac is not a member"), "{message}");
    }

    #[test]
    fn a_machine_without_hosts_is_known_by_its_name() {
        for hosts in ["null", "[]"] {
            let machines = with_mac(hosts);
            assert_eq!(machines.name_of("mac"), "mac");
            assert_eq!(machines.name_of("kellys-mbp"), "kellys-mbp");
        }
        let off = [MachinesPin::Unset, MachinesPin::Invalid(String::new())];
        for machines in off {
            assert_eq!(machines.name_of("Kellys-MBP"), "Kellys-MBP");
        }
    }

    #[test]
    fn hosts_that_name_no_machine_or_two_are_invalid() {
        for (hosts, reason) in [
            ("kellys-mbp", "must be a list of hostnames"),
            ("[kellys-mbp, '']", "must hold only nonempty hostnames"),
            ("['...']", "must hold only nonempty hostnames"),
            ("[3]", "must hold only nonempty hostnames"),
            ("[Athena]", "gives athena to both mac and athena"),
            (
                "[kellys-mbp, server]",
                "gives server to both athena and mac",
            ),
        ] {
            let machines = with_mac(hosts);
            let message = machines.invalid_message().expect(hosts);
            assert_eq!(
                message,
                format!("agents.machines[].hosts in /config.yml {reason}")
            );
        }
    }

    #[test]
    fn absent_machines_leave_the_feature_off() {
        let config = parse("agents:\n  writer: athena\n").expect("no machines");
        assert_eq!(config.machines, MachinesPin::Unset);
        assert_eq!(config.writer.host(), Some("athena"));
    }
}
