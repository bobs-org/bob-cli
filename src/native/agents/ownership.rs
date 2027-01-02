//! Request and dispatch-note ownership across configured machines.

use serde::Serialize;

use crate::native::{
    config::{
        self, agents::AgentMachine, agents::AgentsConfig, agents::MachinesPin,
        agents::WriterPin,
    },
    note_tasks::sase_blocks::SaseBlock,
    sase_opener::AUTO_MACHINE,
    vault_sync::hostname_slug,
    writer_pin,
};

use super::store::AgentsError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MachineOwnership {
    /// The named target, or the default writer when the block is unaddressed.
    /// A configured machine has its row's name here, however it was written.
    pub(crate) name: Option<String>,
    pub(crate) source: &'static str,
    /// Whether `name` is a valid configured target (or the implicit legacy
    /// writer when `agents.machines` is unset).
    pub(crate) known: bool,
    /// The block says `@auto`: Bob picks the machine once nothing holds the
    /// agent. `known` stays false, so a reader without this key refuses the
    /// task instead of launching it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) auto: bool,
    /// The machine that owns this request. Unknown names and `@auto` fall back
    /// to the default, so only that machine can write the refusal row or pick.
    pub(crate) owner: Option<String>,
    pub(crate) owned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MachinesRecord {
    /// This machine's name, or its hostname when no row has that.
    pub(crate) current_host: String,
    pub(crate) default: Option<String>,
    pub(crate) configured: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MachineRouting {
    pub(crate) record: MachinesRecord,
    machines: MachinesPin,
    writer_is_set: bool,
    machines_are_set: bool,
    config_error: Option<String>,
}

impl Default for MachineRouting {
    fn default() -> Self {
        Self::from_config(&AgentsConfig::default(), hostname_slug())
    }
}

impl MachineRouting {
    pub(crate) fn load() -> Result<Self, AgentsError> {
        let config = config::load_agents_config(&config::config_path())
            .map_err(|error| {
                AgentsError::refused("config_invalid", error.to_string())
            })?;
        Ok(Self::from_config(&config, hostname_slug()))
    }

    pub(crate) fn from_config(config: &AgentsConfig, hostname: String) -> Self {
        let current_host = config.machines.name_of(&hostname).to_owned();
        let default = config
            .writer
            .host()
            .map(writer_pin::host_slug)
            .filter(|host| !host.is_empty());
        let (configured, machines_are_set, config_error) =
            match &config.machines {
                MachinesPin::Unset => (Vec::new(), false, None),
                MachinesPin::Configured(machines) => (
                    machines
                        .iter()
                        .map(|machine| machine.name.clone())
                        .collect(),
                    true,
                    None,
                ),
                MachinesPin::Invalid(message) => {
                    (Vec::new(), true, Some(message.clone()))
                }
            };
        let config_error = config_error
            .or_else(|| config.machines.invalid_message().map(str::to_owned))
            .or_else(|| match &config.writer {
                WriterPin::Invalid(message) => Some(message.clone()),
                WriterPin::Unset | WriterPin::Host(_) => None,
            });
        Self {
            record: MachinesRecord {
                current_host,
                default,
                configured,
            },
            machines: config.machines.clone(),
            writer_is_set: matches!(&config.writer, WriterPin::Host(_)),
            machines_are_set,
            config_error,
        }
    }

    /// The rows a surface can name a machine from. `None` when machine
    /// addressing is off or its settings are broken: a broken list must not
    /// mark every run as unknown.
    pub(crate) fn nameable(&self) -> Option<&[AgentMachine]> {
        match self.config_error {
            Some(_) => None,
            None => self
                .machines
                .configured()
                .filter(|machines| !machines.is_empty()),
        }
    }

    /// See [`MachinesPin::name_of`].
    pub(crate) fn name_of<'a>(&'a self, hostname: &'a str) -> &'a str {
        self.machines.name_of(hostname)
    }

    pub(crate) fn for_block(&self, block: &SaseBlock) -> MachineOwnership {
        let written = block.machine();
        let row = written.and_then(|name| self.machines.written_as(name));
        // An old name reports the row it means; an unknown one stays as it is.
        let named = row
            .map(|row| row.name.as_str())
            .or(written)
            .map(str::to_owned);
        let source = if named.is_some() { "block" } else { "default" };
        let name = named.clone().or_else(|| self.record.default.clone());
        let known = match named {
            Some(_) => row.is_some(),
            None => self.record.default.as_ref().is_some_and(|default| {
                !self.machines_are_set
                    || self.record.configured.iter().any(|item| item == default)
            }),
        };
        let owner = match named {
            Some(name) if known => Some(name),
            Some(_) | None => self.record.default.clone(),
        };
        MachineOwnership {
            name,
            source,
            known,
            auto: written == Some(AUTO_MACHINE),
            owned: owner.as_deref() == Some(&self.record.current_host),
            owner,
        }
    }

    /// The machine a request belongs to, or why this one cannot tell.
    pub(crate) fn owner_of(&self, block: &SaseBlock) -> Result<String, String> {
        if let Some(message) = &self.config_error {
            return Err(message.clone());
        }
        self.for_block(block).owner.ok_or_else(|| {
            format!(
                "agents.writer is not set on {}, so Bob cannot tell whose request it is",
                self.record.current_host
            )
        })
    }

    pub(crate) fn require_current_machine(&self) -> Result<(), AgentsError> {
        if let Some(message) = &self.config_error {
            return Err(AgentsError::refused(
                "config_invalid",
                message.clone(),
            ));
        }
        if !self.writer_is_set {
            return Err(AgentsError::refused(
                "not_writer",
                format!(
                    "agents.writer is unset, so this host ({}) cannot write dispatch state",
                    self.record.current_host
                ),
            ));
        }
        if !self.machines_are_set {
            return writer_pin::check_writer_on(
                "agents.writer",
                self.record.default.as_deref(),
                &self.record.current_host,
            )
            .map_err(|refusal| {
                AgentsError::refused("not_writer", refusal.message())
            });
        }
        let allowed = self
            .record
            .configured
            .iter()
            .any(|machine| machine == &self.record.current_host);
        if !allowed {
            let configured = if self.record.configured.is_empty() {
                "none".to_owned()
            } else {
                self.record.configured.join(", ")
            };
            return Err(AgentsError::refused(
                "not_writer",
                format!(
                    "this host ({0}) is not configured in agents.machines ({configured}); if it is one of them, add {0} to the hosts of its row",
                    self.record.current_host
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn require_owner(
        &self,
        owner: Option<&str>,
    ) -> Result<(), AgentsError> {
        self.require_current_machine()?;
        if owner == Some(self.record.current_host.as_str()) {
            return Ok(());
        }
        Err(AgentsError::refused(
            "wrong_machine",
            format!(
                "this request belongs to {}; run the dispatch write there",
                owner.unwrap_or("the configured default machine")
            ),
        ))
    }

    pub(crate) fn require_block_owner(
        &self,
        block: &SaseBlock,
    ) -> Result<(), AgentsError> {
        let assignment = self.for_block(block);
        self.require_owner(assignment.owner.as_deref())
    }

    /// Configuration error on `agents.writer` or `agents.machines`, if any.
    pub(crate) fn config_error(&self) -> Option<&str> {
        self.config_error.as_deref()
    }

    /// Whether routing is valid and at least two machines are configured.
    pub(crate) fn has_multiple_machines(&self) -> bool {
        self.config_error.is_none() && self.record.configured.len() >= 2
    }

    /// The machine that owns the run of a note with this `dispatch_host`:
    /// that one while it is configured, else the default one, or `None` when
    /// routing is invalid or no machine applies.
    pub(crate) fn note_owner(
        &self,
        dispatch_host: Option<&str>,
    ) -> Option<String> {
        if self.config_error.is_some() {
            return None;
        }
        dispatch_host
            .map(|host| self.name_of(host).to_owned())
            .filter(|name| {
                self.record.configured.iter().any(|item| item == name)
            })
            .or_else(|| self.record.default.clone())
    }

    /// Whether this host may write dispatch updates for a note with this
    /// `dispatch_host`: `Some(true)` on success, `Some(false)` for
    /// `not_writer` or `wrong_machine`, and `None` for invalid routing.
    pub(crate) fn note_owned(
        &self,
        dispatch_host: Option<&str>,
    ) -> Option<bool> {
        match self.require_note_owner(dispatch_host) {
            Ok(()) => Some(true),
            Err(error)
                if matches!(error.code, "not_writer" | "wrong_machine") =>
            {
                Some(false)
            }
            Err(_) => None,
        }
    }

    pub(crate) fn require_note_owner(
        &self,
        dispatch_host: Option<&str>,
    ) -> Result<(), AgentsError> {
        self.require_owner(self.note_owner(dispatch_host).as_deref())
    }
}

/// Resolve routing for the direct SASE block on one task line in the bytes
/// already read under the vault lock.
pub(crate) fn require_task_owner(
    routing: &MachineRouting,
    contents: &str,
    line: usize,
    settings: &crate::native::note_tasks::NoteTaskSettings,
) -> Result<(), AgentsError> {
    let scan = crate::native::note_tasks::scan(contents, settings);
    let task = scan.task_at(line.saturating_sub(1)).ok_or_else(|| {
        AgentsError::refused(
            "task_not_found",
            "the guarded task is no longer present".to_owned(),
        )
    })?;
    routing.require_block_owner(scan.sase_block(task.line_index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{config::agents::AgentMachine, pomodoro_homes::Hue};

    fn config(writer: WriterPin) -> AgentsConfig {
        AgentsConfig {
            folder: "agents".to_owned(),
            evidence_link_hosts: Vec::new(),
            run_log: false,
            capacity_pacing: Default::default(),
            capacity_pacing_waits: false,
            writer,
            machines: MachinesPin::Configured(vec![
                AgentMachine {
                    name: "athena".to_owned(),
                    hosts: Vec::new(),
                    label: "Athena".to_owned(),
                    color: Hue::Blue,
                    key: None,
                    gateway_url: None,
                    capacity_pacing: true,
                    sleeps: false,
                },
                AgentMachine {
                    name: "apollo".to_owned(),
                    hosts: vec!["rendezvous-local".to_owned()],
                    label: "Apollo".to_owned(),
                    color: Hue::Orange,
                    key: None,
                    gateway_url: None,
                    capacity_pacing: true,
                    sleeps: false,
                },
            ]),
        }
    }

    fn named(name: &str) -> SaseBlock {
        SaseBlock::Present {
            line: 2,
            text: "#plan".to_owned(),
            revision: "sha256:test".to_owned(),
            machine: Some(name.to_owned()),
        }
    }

    #[test]
    fn default_named_and_unknown_requests_have_one_owner() {
        let athena = MachineRouting::from_config(
            &config(WriterPin::Host("athena".to_owned())),
            "athena".to_owned(),
        );
        let default = athena.for_block(&SaseBlock::Absent);
        assert_eq!(default.name.as_deref(), Some("athena"));
        assert_eq!(default.source, "default");
        assert!(default.known);
        assert_eq!(default.owner.as_deref(), Some("athena"));
        assert!(default.owned);

        let apollo = MachineRouting::from_config(
            &config(WriterPin::Host("athena".to_owned())),
            "apollo".to_owned(),
        );
        let named_apollo = apollo.for_block(&named("apollo"));
        assert_eq!(named_apollo.source, "block");
        assert!(named_apollo.known);
        assert_eq!(named_apollo.owner.as_deref(), Some("apollo"));
        assert!(named_apollo.owned);

        let foreign_apollo = athena.for_block(&named("apollo"));
        assert_eq!(foreign_apollo.owner.as_deref(), Some("apollo"));
        assert!(!foreign_apollo.owned);
        let foreign_athena = apollo.for_block(&named("athena"));
        assert_eq!(foreign_athena.owner.as_deref(), Some("athena"));
        assert!(!foreign_athena.owned);

        let unknown = athena.for_block(&named("zeus"));
        assert_eq!(unknown.name.as_deref(), Some("zeus"));
        assert_eq!(unknown.source, "block");
        assert!(!unknown.known);
        assert_eq!(unknown.owner.as_deref(), Some("athena"));
        assert!(unknown.owned);
        for other in [&default, &named_apollo, &unknown] {
            assert!(!other.auto);
            let record = serde_json::to_value(other).unwrap();
            assert!(record.get("auto").is_none(), "{record}");
        }
    }

    /// The default machine owns the request of a task whose machine is not
    /// picked yet, and an older reader sees a name that nobody configured.
    #[test]
    fn auto_belongs_to_the_default_machine() {
        let on = |host: &str| {
            MachineRouting::from_config(
                &config(WriterPin::Host("athena".to_owned())),
                host.to_owned(),
            )
        };
        let auto = named("auto");
        for (host, owned) in [("athena", true), ("apollo", false)] {
            assert_eq!(
                serde_json::to_value(on(host).for_block(&auto)).unwrap(),
                serde_json::json!({
                    "name": "auto",
                    "source": "block",
                    "known": false,
                    "auto": true,
                    "owner": "athena",
                    "owned": owned,
                })
            );
        }
        assert_eq!(
            on("apollo").require_block_owner(&auto).unwrap_err().code,
            "wrong_machine"
        );
    }

    #[test]
    fn a_hostname_in_hosts_is_its_machine() {
        let routing = MachineRouting::from_config(
            &config(WriterPin::Host("athena".to_owned())),
            "rendezvous-local".to_owned(),
        );
        assert_eq!(routing.record.current_host, "apollo");
        assert!(routing.for_block(&named("apollo")).owned);
        assert!(!routing.for_block(&SaseBlock::Absent).owned);
        // A claim made before the row had hosts has the hostname.
        for host in ["apollo", "Rendezvous.local"] {
            routing.require_note_owner(Some(host)).expect(host);
        }
        for host in [Some("athena"), Some("zeus"), None] {
            let error = routing.require_note_owner(host).unwrap_err();
            assert_eq!(error.code, "wrong_machine", "{host:?}");
        }
    }

    #[test]
    fn an_old_name_in_a_fence_is_its_machine() {
        let on = |host: &str| {
            MachineRouting::from_config(
                &config(WriterPin::Host("athena".to_owned())),
                host.to_owned(),
            )
        };
        let (athena, apollo) = (on("athena"), on("apollo"));
        let old = named("rendezvous-local");
        for routing in [&athena, &apollo] {
            assert_eq!(
                routing.for_block(&old),
                routing.for_block(&named("apollo"))
            );
            assert_eq!(routing.owner_of(&old).as_deref(), Ok("apollo"));
        }
        let assignment = apollo.for_block(&old);
        assert_eq!(assignment.name.as_deref(), Some("apollo"));
        assert_eq!(assignment.source, "block");
        assert!(assignment.known && assignment.owned);
        apollo.require_block_owner(&old).expect("its own request");
        assert_eq!(
            athena.require_block_owner(&old).unwrap_err().code,
            "wrong_machine"
        );
        // Only the default machine may refuse a name that no row has.
        let unknown = named("rendezvous");
        assert!(!athena.for_block(&unknown).known);
        athena.require_block_owner(&unknown).expect("may refuse it");
        assert_eq!(
            apollo.require_block_owner(&unknown).unwrap_err().code,
            "wrong_machine"
        );
    }

    #[test]
    fn a_foreign_owner_refuses_and_an_unconfigured_host_is_not_writer() {
        let apollo = MachineRouting::from_config(
            &config(WriterPin::Host("athena".to_owned())),
            "apollo".to_owned(),
        );
        let error = apollo.require_owner(Some("athena")).unwrap_err();
        assert_eq!(error.code, "wrong_machine");
        assert!(error.message.contains("athena"));

        let outsider = MachineRouting::from_config(
            &config(WriterPin::Host("athena".to_owned())),
            "zeus".to_owned(),
        );
        let error = outsider.require_owner(Some("athena")).unwrap_err();
        assert_eq!(error.code, "not_writer");
        assert_eq!(
            error.message,
            "this host (zeus) is not configured in agents.machines (athena, apollo); if it is one of them, add zeus to the hosts of its row"
        );

        let unset = MachineRouting::from_config(
            &config(WriterPin::Unset),
            "athena".to_owned(),
        );
        assert_eq!(
            unset.require_owner(Some("athena")).unwrap_err().code,
            "not_writer"
        );
    }

    #[test]
    fn note_owner_and_owned_follow_routing_and_go_null_when_invalid() {
        let valid = config(WriterPin::Host("athena".to_owned()));
        let athena = MachineRouting::from_config(&valid, "athena".to_owned());
        let apollo =
            MachineRouting::from_config(&valid, "rendezvous-local".to_owned());
        let outsider = MachineRouting::from_config(&valid, "zeus".to_owned());

        assert!(athena.has_multiple_machines());
        assert_eq!(athena.config_error(), None);
        assert_eq!(
            athena.note_owner(Some("athena")).as_deref(),
            Some("athena")
        );
        assert_eq!(athena.note_owned(Some("athena")), Some(true));
        assert_eq!(
            athena.note_owner(Some("apollo")).as_deref(),
            Some("apollo")
        );
        assert_eq!(athena.note_owned(Some("apollo")), Some(false));
        assert_eq!(
            apollo.note_owner(Some("Rendezvous.local")).as_deref(),
            Some("apollo")
        );
        assert_eq!(apollo.note_owned(Some("Rendezvous.local")), Some(true));
        assert_eq!(athena.note_owner(Some("zeus")).as_deref(), Some("athena"));
        assert_eq!(athena.note_owned(Some("zeus")), Some(true));
        assert_eq!(apollo.note_owned(Some("zeus")), Some(false));
        assert_eq!(athena.note_owner(None).as_deref(), Some("athena"));
        assert_eq!(athena.note_owned(None), Some(true));
        assert_eq!(
            outsider.note_owner(Some("athena")).as_deref(),
            Some("athena")
        );
        assert_eq!(outsider.note_owned(Some("athena")), Some(false));

        // Legacy writer-only config (no machines list).
        let writer_only = AgentsConfig {
            writer: WriterPin::Host("athena".to_owned()),
            machines: MachinesPin::Unset,
            ..AgentsConfig::default()
        };
        let on_writer =
            MachineRouting::from_config(&writer_only, "athena".to_owned());
        let off_writer =
            MachineRouting::from_config(&writer_only, "apollo".to_owned());
        assert!(!on_writer.has_multiple_machines());
        assert_eq!(on_writer.note_owner(None).as_deref(), Some("athena"));
        assert_eq!(on_writer.note_owned(None), Some(true));
        assert_eq!(off_writer.note_owner(None).as_deref(), Some("athena"));
        assert_eq!(off_writer.note_owned(None), Some(false));

        // Unset writer: owned is false (not_writer), never null.
        let unset_with_machines = MachineRouting::from_config(
            &config(WriterPin::Unset),
            "athena".to_owned(),
        );
        assert_eq!(
            unset_with_machines.note_owner(Some("athena")).as_deref(),
            Some("athena")
        );
        assert_eq!(unset_with_machines.note_owned(Some("athena")), Some(false));
        assert_eq!(unset_with_machines.note_owner(None), None);
        assert_eq!(unset_with_machines.note_owned(None), Some(false));

        // Invalid machines or invalid writer: both owner and owned are null.
        let invalid_machines = MachineRouting::from_config(
            &AgentsConfig {
                writer: WriterPin::Host("athena".to_owned()),
                machines: MachinesPin::Invalid("bad machines".to_owned()),
                ..AgentsConfig::default()
            },
            "athena".to_owned(),
        );
        assert!(!invalid_machines.has_multiple_machines());
        assert_eq!(invalid_machines.config_error(), Some("bad machines"));
        assert_eq!(invalid_machines.note_owner(Some("athena")), None);
        assert_eq!(invalid_machines.note_owned(Some("athena")), None);

        let invalid_writer = MachineRouting::from_config(
            &config(WriterPin::Invalid("bad writer".to_owned())),
            "athena".to_owned(),
        );
        assert!(!invalid_writer.has_multiple_machines());
        assert_eq!(invalid_writer.config_error(), Some("bad writer"));
        assert_eq!(invalid_writer.note_owner(Some("athena")), None);
        assert_eq!(invalid_writer.note_owned(Some("athena")), None);
    }
}
