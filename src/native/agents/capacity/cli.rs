//! `bob agents capacity`: CLI command definition and execution.

use std::ffi::OsString;

use clap::{Arg, ArgAction, Command as ClapCommand};

use crate::native::{
    agents::{
        cli::{
            format_arg, help_arg, output_format, parse,
            report_error_with_schema, OutputFormat,
        },
        store::AgentsError,
    },
    config::{self, agents::CapacityPacing},
    style::Styler,
};

use super::{
    collect_capacity, fetch::ENV_CURL_OVERRIDE, model::CAPACITY_SCHEMA_VERSION,
    pick::pick_machine, project_report, render::render_text,
};

pub(crate) const COMMAND_CAPACITY: &str = "bob agents capacity";

/// Build the `bob agents capacity` command.
pub(crate) fn capacity_command() -> ClapCommand {
    ClapCommand::new(COMMAND_CAPACITY)
        .about("Show free agent room on every configured machine")
        .long_about(
            "Ask every configured machine in agents.machines how many more \
             default-weight agents it can start now, querying each machine's \
             gateway_url (GET /api/v1/capacity) in parallel. Needs no vault. \
             A host-local cache younger than 20 seconds is served without \
             contacting any gateway; --refresh ignores the 20 seconds while \
             still sharing an in-flight fetch. A machine that does not answer \
             is reported as a row, never as an error; a cached reading stays \
             live for three minutes before turning stale. See \
             docs/agents.md#capacity.",
        )
        .after_help(format!(
            "Examples:\n  \
             bob agents capacity\n  \
             bob agents capacity -r\n  \
             bob agents capacity -f json\n\n\
             Environment:\n  \
             {ENV_CURL_OVERRIDE}  Replace curl for gateway requests \
             (default: curl on PATH)\n  \
             BOB_CONFIG_FILE  Config file; agents.machines lists machines \
             and gateway URLs\n  \
             BOB_NOW          UTC or local datetime override for cache and \
             staleness checks\n  \
             NO_COLOR         Disable colored output\n  \
             XDG_STATE_HOME   Cache directory base (default ~/.local/state)\n\n\
             Exit codes:\n  \
             0  reported (including no configured machines, or machines that \
             did not answer)\n  \
             2  usage error, or a malformed agents.machines configuration\n\n\
             See docs/agents.md#capacity."
        ))
        .disable_help_flag(true)
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("refresh")
                .long("refresh")
                .short('r')
                .action(ArgAction::SetTrue)
                .help("Ignore the 20-second cache and fetch live readings"),
        )
}

/// Run `bob agents capacity`.
pub(crate) fn run_capacity(args: Vec<OsString>) -> i32 {
    let matches = match parse(capacity_command(), COMMAND_CAPACITY, args) {
        Ok(matches) => matches,
        Err(code) => return code,
    };
    let format = output_format(&matches);
    let refresh = matches.get_flag("refresh");

    let settings = match load_settings() {
        Ok(settings) => settings,
        Err(error) => {
            return report_error_with_schema(
                COMMAND_CAPACITY,
                format,
                CAPACITY_SCHEMA_VERSION,
                None,
                &error,
            );
        }
    };

    let machines = settings.machines.configured().unwrap_or_default();
    let snapshot = collect_capacity(machines, refresh);
    let auto = pick_machine(
        &settings,
        &snapshot.doc,
        snapshot.now,
        &Default::default(),
    )
    .ok();
    let report = project_report(&snapshot, machines, auto);
    if format == OutputFormat::Json {
        let json = serde_json::to_string(&report)
            .expect("capacity report serializes to JSON");
        println!("{json}");
    } else {
        let pacing = if settings.capacity_pacing == CapacityPacing::On {
            machines
        } else {
            &[]
        };
        print!("{}", render_text(&report, pacing, &Styler::detect()));
    }
    0
}

fn load_settings() -> Result<config::AgentsConfig, AgentsError> {
    let settings = config::load_agents_config(&config::config_path()).map_err(
        |error| AgentsError::refused("config_invalid", error.to_string()),
    )?;
    if let Some(message) = settings.machines.invalid_message() {
        return Err(AgentsError::refused("config_invalid", message.to_owned()));
    }
    Ok(settings)
}
