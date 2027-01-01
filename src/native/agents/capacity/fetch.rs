//! Parallel `curl` fetcher for `GET /api/v1/capacity` and
//! `GET /api/v1/capacity/days` through `subprocess_runner`.
//!
//! Each configured machine with a valid `gateway_url` gets its own `curl`
//! child running in parallel with a 2-second timeout, no redirects, a 64 KiB
//! body cap, and `--write-out` for the HTTP status code. Only `https://` URLs
//! and loopback `http://` URLs are accepted.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use url::{Host, Url};

use crate::native::{
    config::AgentMachine,
    env as bob_env,
    subprocess_runner::{self, RawRunSpec},
};

use super::model::{parse_contract_a, FailureReason, GatewayReading};

/// Environment override replacing the `curl` executable (test seam, like
/// `BOB_HIGHLIGHTS_CURL`).
pub(crate) const ENV_CURL_OVERRIDE: &str = "BOB_AGENTS_CURL";

const CAPACITY_PATH: &str = "/api/v1/capacity";
const CAPACITY_DAYS_PATH: &str = "/api/v1/capacity/days";

const FETCH_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BODY_BYTES: usize = 64 * 1024;
/// Extra headroom for the `\n%{http_code}\n` trailer appended by `--write-out`.
const STDOUT_CAP: usize = MAX_BODY_BYTES + 32;
const STDERR_CAP: usize = 4 * 1024;

/// Result of attempting to query one machine's gateway.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FetchOutcome {
    Reading(GatewayReading),
    Failed(FailureReason),
}

/// Validate `gateway_url` and append `/api/v1/capacity`.
#[cfg(test)]
pub(crate) fn capacity_endpoint(gateway_url: &str) -> Option<String> {
    gateway_endpoint(gateway_url, CAPACITY_PATH)
}

/// Validate `gateway_url` and append `path`.
///
/// Only `https://` URLs and loopback `http://` URLs (`localhost`, `127.0.0.0/8`,
/// `::1`) without userinfo, query, or fragment are accepted.
fn gateway_endpoint(gateway_url: &str, path: &str) -> Option<String> {
    let trimmed = gateway_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    let allowed = match parsed.scheme() {
        "https" => parsed.host().is_some(),
        "http" => is_loopback_host(parsed.host()),
        _ => false,
    };
    if !allowed {
        return None;
    }
    let mut endpoint = parsed;
    let prefix = endpoint.path().trim_end_matches('/').to_owned();
    endpoint.set_path(&format!("{prefix}{path}"));
    Some(endpoint.to_string())
}

fn is_loopback_host(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Read every configured machine's current capacity, preserving config order.
pub(crate) fn fetch_all(machines: &[AgentMachine]) -> Vec<FetchOutcome> {
    fetch_bodies(machines, CAPACITY_PATH)
        .into_iter()
        .map(|reply| match reply {
            Ok(body) => match parse_contract_a(&body) {
                Some(reading) => FetchOutcome::Reading(reading),
                None => FetchOutcome::Failed(FailureReason::Unreachable),
            },
            Err(reason) => FetchOutcome::Failed(reason),
        })
        .collect()
}

/// Read every configured machine's recorded days, preserving config order.
/// Each body is for the caller to validate.
pub(crate) fn fetch_day_bodies(
    machines: &[AgentMachine],
) -> Vec<Result<Vec<u8>, FailureReason>> {
    fetch_bodies(machines, CAPACITY_DAYS_PATH)
}

/// Ask every configured machine for `path` in parallel. `Ok` holds the body of
/// an HTTP 200 reply.
fn fetch_bodies(
    machines: &[AgentMachine],
    path: &str,
) -> Vec<Result<Vec<u8>, FailureReason>> {
    let targets: Vec<Result<String, FailureReason>> = machines
        .iter()
        .map(|machine| match machine.gateway_url.as_deref() {
            None => Err(FailureReason::NoGatewayUrl),
            Some(url) => gateway_endpoint(url, path)
                .ok_or(FailureReason::InvalidGatewayUrl),
        })
        .collect();

    let fetchable_count =
        targets.iter().filter(|target| target.is_ok()).count();
    let program = curl_program();
    let (env, env_remove) = test_child_env();

    if fetchable_count <= 1 {
        return targets
            .into_iter()
            .map(|target| {
                target.and_then(|endpoint| {
                    fetch_one(&program, &endpoint, &env, &env_remove)
                })
            })
            .collect();
    }

    thread::scope(|scope| {
        let handles: Vec<_> = targets
            .into_iter()
            .map(|target| {
                target.map(|endpoint| {
                    let program = &program;
                    let env = &env;
                    let env_remove = &env_remove;
                    scope.spawn(move || {
                        fetch_one(program, &endpoint, env, env_remove)
                    })
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|item| {
                item.and_then(|handle| {
                    handle.join().unwrap_or(Err(FailureReason::Unreachable))
                })
            })
            .collect()
    })
}

fn fetch_one(
    program: &Path,
    endpoint: &str,
    env: &[(OsString, OsString)],
    env_remove: &[OsString],
) -> Result<Vec<u8>, FailureReason> {
    let spec = RawRunSpec {
        program: program.to_path_buf(),
        args: vec![
            OsString::from("-q"),
            OsString::from("-sS"),
            OsString::from("--proto"),
            OsString::from("=http,https"),
            OsString::from("--connect-timeout"),
            OsString::from("2"),
            OsString::from("--max-time"),
            OsString::from("2"),
            OsString::from("--max-filesize"),
            OsString::from(MAX_BODY_BYTES.to_string()),
            OsString::from("--write-out"),
            OsString::from("\n%{http_code}\n"),
            OsString::from("--"),
            OsString::from(endpoint),
        ],
        env: env.to_vec(),
        env_remove: env_remove.to_vec(),
        timeout: FETCH_TIMEOUT,
        term_grace: None,
        interrupt: None,
        stdout_cap: STDOUT_CAP,
        stderr_cap: STDERR_CAP,
    };

    let Ok(output) = subprocess_runner::run_raw(&spec) else {
        return Err(FailureReason::Unreachable);
    };
    if output.timed_out
        || output.interrupted
        || output.stdout_truncated
        || output.output_incomplete
        || output.status != Some(0)
    {
        return Err(FailureReason::Unreachable);
    }

    let Some((body, status)) = split_curl_output(&output.stdout) else {
        return Err(FailureReason::Unreachable);
    };
    if body.len() > MAX_BODY_BYTES {
        return Err(FailureReason::Unreachable);
    }

    match status {
        200 => Ok(body.to_vec()),
        401 => Err(FailureReason::Http401),
        404 => Err(FailureReason::Http404),
        503 => Err(FailureReason::Http503),
        _ => Err(FailureReason::Unreachable),
    }
}

/// Split `<body>\n<status>\n` written by `curl --write-out '\n%{http_code}\n'`.
pub(crate) fn split_curl_output(stdout: &[u8]) -> Option<(&[u8], u16)> {
    let trimmed = stdout.strip_suffix(b"\n").unwrap_or(stdout);
    let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
    let split_at = trimmed.iter().rposition(|&byte| byte == b'\n')?;
    let body = &trimmed[..split_at];
    let code_text = std::str::from_utf8(&trimmed[split_at + 1..]).ok()?.trim();
    if code_text.len() != 3 || !code_text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let status: u16 = code_text.parse().ok()?;
    (100..600).contains(&status).then_some((body, status))
}

fn curl_program() -> PathBuf {
    bob_env::var_os(ENV_CURL_OVERRIDE)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("curl"))
}

#[cfg(test)]
fn test_child_env() -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    let mut env = Vec::new();
    let mut env_remove = Vec::new();
    for (key, value) in bob_env::snapshot_overrides() {
        match value {
            Some(val) => env.push((OsString::from(key), val)),
            None => env_remove.push(OsString::from(key)),
        }
    }
    (env, env_remove)
}

#[cfg(not(test))]
fn test_child_env() -> (Vec<(OsString, OsString)>, Vec<OsString>) {
    (Vec::new(), Vec::new())
}
