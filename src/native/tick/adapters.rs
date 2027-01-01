//! Per-step JSON adapters: parse each child's fresh stdout JSON.
use super::{catalog::Adapted, receipt::Outcome};
use crate::native::{idea_notes, subprocess_runner::RawRunOutput};
use serde_json::Value;

fn stdout_value(output: &RawRunOutput) -> Option<Value> {
    let text = String::from_utf8_lossy(&output.stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

fn child_message(value: &Value) -> Option<String> {
    if let Some(s) = value.get("message").and_then(Value::as_str)
        && !s.trim().is_empty()
    {
        return Some(s.trim().to_string());
    }
    if let Some(err) = value.get("error")
        && let Some(msg) = err.get("message").and_then(Value::as_str)
        && !msg.trim().is_empty()
    {
        return Some(msg.trim().to_string());
    }
    None
}

fn child_hint(value: &Value) -> Option<String> {
    if let Some(s) = value.get("hint").and_then(Value::as_str)
        && !s.trim().is_empty()
    {
        return Some(s.trim().to_string());
    }
    if let Some(err) = value.get("error")
        && let Some(hint) = err.get("hint").and_then(Value::as_str)
        && !hint.trim().is_empty()
    {
        return Some(hint.trim().to_string());
    }
    if let Some(waiting) = value.get("waiting")
        && let Some(detail) = waiting.get("detail").and_then(Value::as_str)
    {
        return Some(detail.to_string());
    }
    None
}

/// Combined message + hint detail for failed steps: the child's message on
/// the first line, followed by its hint on the second line when they differ.
/// For Gmail's `ok: false` document (no `error`, no top-level message), uses
/// the first `failure_kinds` entry plus the first warnings line. `run.rs`
/// already shows the first two detail lines under `│`.
fn child_detail(value: &Value) -> String {
    if let Some(message) = child_message(value)
        && let Some(hint) = child_hint(value)
        && hint != message
        && !hint.is_empty()
    {
        return format!("{message}\n{hint}");
    }
    if let Some(message) = child_message(value) {
        return message;
    }
    if let Some(hint) = child_hint(value) {
        return hint;
    }
    // Gmail's `ok: false` shape: no `error`, no top-level message/hint.
    let kind = value
        .get("failure_kinds")
        .and_then(Value::as_array)
        .and_then(|kinds| kinds.first())
        .and_then(Value::as_str)
        .unwrap_or_default();
    let warning = value
        .get("warnings")
        .and_then(Value::as_array)
        .and_then(|warnings| warnings.first())
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (kind.is_empty(), warning.is_empty()) {
        (true, true) => String::new(),
        (false, true) => kind.to_string(),
        (true, false) => warning.to_string(),
        (false, false) => format!("{kind}\n{warning}"),
    }
}

/// Additive reconcile lock summary. Older child JSON without `lock`
/// leaves the existing detail unchanged.
fn lock_detail(value: &Value) -> Option<String> {
    let lock = value.get("lock")?;
    let waited = lock.get("waited_ms")?.as_u64()?;
    let attempts = lock.get("attempts")?.as_u64()?;
    let held = lock.get("held_ms")?.as_u64()?;
    Some(format!(
        "lock wait {waited}ms · {attempts} probes · held {held}ms"
    ))
}

fn append_lock_detail(mut adapted: Adapted, value: Option<&Value>) -> Adapted {
    let Some(value) = value else {
        return adapted;
    };
    let Some(summary) = lock_detail(value) else {
        return adapted;
    };
    if adapted.detail.is_empty() {
        adapted.detail = summary;
    } else {
        adapted.detail = format!("{}\n{summary}", adapted.detail);
    }
    adapted
}

fn append_lock_from_output(adapted: Adapted, output: &RawRunOutput) -> Adapted {
    append_lock_detail(adapted, stdout_value(output).as_ref())
}

fn child_code(value: &Value) -> Option<String> {
    if let Some(code) = value.get("code").and_then(Value::as_str) {
        return Some(code.to_string());
    }
    if let Some(err) = value.get("error")
        && let Some(code) = err.get("code").and_then(Value::as_str)
    {
        return Some(code.to_string());
    }
    if let Some(waiting) = value.get("waiting")
        && let Some(reason) = waiting.get("reason").and_then(Value::as_str)
    {
        return Some(reason.to_string());
    }
    None
}

/// All machine-readable failure kinds on a child document: `error.kind`,
/// top-level `kind`, and every `failure_kinds` entry.
fn transient_kinds(value: &Value) -> std::collections::BTreeSet<String> {
    let mut kinds = std::collections::BTreeSet::new();
    if let Some(kind) = value.get("kind").and_then(Value::as_str)
        && !kind.trim().is_empty()
    {
        kinds.insert(kind.trim().to_string());
    }
    if let Some(err) = value.get("error")
        && let Some(kind) = err.get("kind").and_then(Value::as_str)
        && !kind.trim().is_empty()
    {
        kinds.insert(kind.trim().to_string());
    }
    if let Some(list) = value.get("failure_kinds").and_then(Value::as_array) {
        for kind in list.iter().filter_map(Value::as_str) {
            if !kind.trim().is_empty() {
                kinds.insert(kind.trim().to_string());
            }
        }
    }
    kinds
}

/// Transient network kinds that map to an `offline` wait.
const TRANSIENT_KINDS: &[&str] =
    &["network", "timeout", "rate_limited", "transient"];

/// Shared contention mapping every adapter's nonzero path consults before
/// falling back to `Failed`: vault/scan lock timeouts report `vault_busy`
/// without consuming the interval, and a refs `inputs_changed` reports a
/// wait that consumes the refs interval (bounding CPU by one refs cadence).
/// Interrupts and timeouts are never contention and still fail.
fn contention_wait(output: &RawRunOutput) -> Option<Adapted> {
    if output.interrupted || output.timed_out {
        return None;
    }
    if output.status == Some(0) {
        return None;
    }
    let value = stdout_value(output)?;
    let code = child_code(&value)?;
    match code.as_str() {
        "lock_busy" | "scan_busy" => Some(Adapted {
            outcome: Outcome::Waiting,
            reason: "vault_busy".into(),
            summary: "vault busy · retrying next tick".into(),
            detail: "vault busy · retrying next tick".into(),
            consumes_interval: false,
        }),
        "inputs_changed" => Some(Adapted {
            outcome: Outcome::Waiting,
            reason: "inputs_changed".into(),
            summary: "notes changed during scan · retrying".into(),
            detail: "notes changed during scan · retrying".into(),
            consumes_interval: true,
        }),
        _ => None,
    }
}

/// Shared offline mapping every adapter's nonzero path consults after
/// `contention_wait`: when the child's typed kinds are non-empty and every
/// member is transient (`network`, `timeout`, `rate_limited`, `transient`),
/// the step waits as `offline` without consuming its interval (the
/// `offline_retry = next_tick` branch). `lock_busy` keeps precedence via
/// `contention_wait`; interrupts, tick's own child timeouts, and any
/// non-transient member still fail.
fn offline_wait(output: &RawRunOutput) -> Option<Adapted> {
    if output.interrupted || output.timed_out {
        return None;
    }
    if output.status == Some(0) {
        return None;
    }
    let value = stdout_value(output)?;
    let kinds = transient_kinds(&value);
    if kinds.is_empty() {
        return None;
    }
    if kinds
        .iter()
        .all(|kind| TRANSIENT_KINDS.contains(&kind.as_str()))
    {
        return Some(Adapted {
            outcome: Outcome::Waiting,
            reason: "offline".into(),
            summary: "offline · retrying next tick".into(),
            detail: "offline · retrying next tick".into(),
            consumes_interval: false,
        });
    }
    None
}

fn generic_ok(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted {
        return Adapted {
            outcome: Outcome::Failed,
            reason: "interrupted".into(),
            summary: "interrupted".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    if output.timed_out {
        return Adapted {
            outcome: Outcome::Failed,
            reason: "timeout".into(),
            summary: "time limit exceeded".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    if output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        let summary = format!(
            "exit {}",
            output
                .status
                .map_or_else(|| "signal".into(), |n| n.to_string())
        );
        if let Some(value) = stdout_value(output) {
            let code = child_code(&value).unwrap_or_default();
            let mut summary = summary;
            if !code.is_empty() {
                summary = format!("{summary} · {code}");
            }
            let detail = child_detail(&value);
            if !detail.is_empty() {
                for line in detail.lines().take(2) {
                    eprintln!("bob tick: warning: {line}");
                }
            }
            return Adapted {
                outcome: Outcome::Failed,
                reason: "exit_nonzero".into(),
                summary,
                detail,
                consumes_interval: true,
            };
        }
        return Adapted {
            outcome: Outcome::Failed,
            reason: "exit_nonzero".into(),
            summary,
            detail: String::new(),
            consumes_interval: true,
        };
    }
    match stdout_value(output) {
        None => {
            // Truly malformed (or empty) JSON with exit 0.
            let text = String::from_utf8_lossy(&output.stdout);
            if text.trim().is_empty() || text.trim() == "{}" {
                return Adapted {
                    outcome: Outcome::Ok,
                    reason: reason.into(),
                    summary: "done".into(),
                    detail: String::new(),
                    consumes_interval: true,
                };
            }
            eprintln!("bob tick: warning: output was not JSON; treating as ok");
            Adapted {
                outcome: Outcome::Ok,
                reason: "unreadable_json".into(),
                summary: "done (unreadable JSON)".into(),
                detail: "stdout was not JSON".into(),
                consumes_interval: true,
            }
        }
        Some(_) => Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        },
    }
}

fn counts(parts: Vec<(usize, &str, &str)>) -> String {
    let mut out: Vec<String> = Vec::new();
    for (n, singular, plural) in parts {
        if n == 0 {
            continue;
        }
        if n == 1 {
            out.push(format!("1 {singular}"));
        } else {
            out.push(format!("{n} {plural}"));
        }
    }
    if out.is_empty() {
        "no changes".into()
    } else {
        out.join(" · ")
    }
}

fn get_u64(value: &Value, path: &[&str]) -> usize {
    let mut cur = value;
    for key in path {
        match cur.get(*key) {
            Some(next) => cur = next,
            None => return 0,
        }
    }
    cur.as_u64().unwrap_or(0) as usize
}

pub(super) fn gcal(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: gcal output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    // Multi-day envelope: {"days": [...]}.
    if let Some(days) = value.get("days").and_then(Value::as_array) {
        let mut waiting_detail: Option<String> = None;
        let mut added = 0;
        let mut refiled = 0;
        let mut closed = 0;
        for day in days {
            if day.get("status").and_then(Value::as_str) == Some("waiting") {
                let detail = day
                    .get("waiting")
                    .and_then(|w| w.get("detail"))
                    .and_then(Value::as_str)
                    .unwrap_or("waiting")
                    .to_string();
                waiting_detail = Some(detail);
            }
            if let Some(pom) = day.get("pomodoro") {
                added +=
                    pom.get("links_added").and_then(Value::as_u64).unwrap_or(0)
                        as usize;
                refiled += pom
                    .get("links_refiled")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                closed += pom
                    .get("links_closed")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
            }
        }
        if let Some(detail) = waiting_detail {
            return Adapted {
                outcome: Outcome::Waiting,
                reason: "waiting".into(),
                summary: detail.clone(),
                detail,
                consumes_interval: true,
            };
        }
        let mut summary = counts(vec![
            (added, "added", "added"),
            (refiled, "refiled", "refiled"),
            (closed, "closed", "closed"),
        ]);
        if days.len() == 2 {
            summary = format!("yesterday + today · {summary}");
        } else {
            summary = format!("today · {summary}");
        }
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary,
            detail: String::new(),
            consumes_interval: true,
        };
    }
    // Single-day shape.
    if value.get("status").and_then(Value::as_str) == Some("waiting") {
        let detail = value
            .get("waiting")
            .and_then(|w| w.get("detail"))
            .and_then(Value::as_str)
            .unwrap_or("waiting")
            .to_string();
        return Adapted {
            outcome: Outcome::Waiting,
            reason: value
                .get("waiting")
                .and_then(|w| w.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("waiting")
                .to_string(),
            summary: detail.clone(),
            detail,
            consumes_interval: true,
        };
    }
    let pom = value.get("pomodoro");
    let added = pom
        .and_then(|p| p.get("links_added"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let refiled = pom
        .and_then(|p| p.get("links_refiled"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let closed = pom
        .and_then(|p| p.get("links_closed"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if value.get("day").is_none() && pom.is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: format!(
            "today · {}",
            counts(vec![
                (added, "added", "added"),
                (refiled, "refiled", "refiled"),
                (closed, "closed", "closed"),
            ])
        ),
        detail: String::new(),
        consumes_interval: true,
    }
}

pub(super) fn gmail(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out {
        return generic_ok(output, reason);
    }
    if output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: gmail output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    if value.get("pulled").is_none() && value.get("busy").is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    let busy = value.get("busy").and_then(Value::as_bool).unwrap_or(false);
    let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(true);
    if busy && ok {
        return Adapted {
            outcome: Outcome::Waiting,
            reason: "vault_busy".into(),
            summary: "vault busy · retrying next tick".into(),
            detail: "vault busy · retrying next tick".into(),
            consumes_interval: false,
        };
    }
    let filed = get_u64(&value, &["pulled"]);
    let watching = get_u64(&value, &["summary", "watching"]);
    let awaiting = get_u64(&value, &["summary", "awaiting"]);
    let archived = get_u64(&value, &["summary", "archived"]);
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: counts(vec![
            (filed, "filed", "filed"),
            (watching, "watching", "watching"),
            (awaiting, "awaiting", "awaiting"),
            (archived, "archived", "archived"),
        ]),
        detail: String::new(),
        consumes_interval: true,
    }
}

pub(super) fn gkeep(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: gkeep output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    let written = get_u64(&value, &["summary", "written"]);
    if value.get("summary").is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: counts(vec![(written, "note pulled", "notes pulled")]),
        detail: String::new(),
        consumes_interval: true,
    }
}

pub(super) fn refs(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: refs output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    let summary_obj = value.get("summary");
    if summary_obj.is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    // `summary.pdfs` counts every PDF the full scan visited, so a changed PDF
    // is one whose note was not `unchanged` and that neither failed nor was held.
    let pdfs = get_u64(&value, &["summary", "pdfs"]);
    let created = get_u64(&value, &["summary", "created"]);
    let updated = get_u64(&value, &["summary", "updated"]);
    let unchanged = get_u64(&value, &["summary", "unchanged"]);
    let markers = get_u64(&value, &["summary", "markers"]);
    let tasks = get_u64(&value, &["summary", "tasks"]);
    let failures = get_u64(&value, &["summary", "failures"]);
    let held = get_u64(&value, &["summary", "held"]);
    let changed = pdfs.saturating_sub(unchanged + failures + held);
    let mut summary = counts(vec![
        (changed, "PDF changed", "PDFs changed"),
        (created + updated, "note updated", "notes updated"),
        (markers, "marker", "markers"),
        (tasks, "task", "tasks"),
        (failures, "failure", "failures"),
    ]);
    if held > 0 {
        if summary == "no changes" {
            summary = format!("{held} held");
        } else {
            summary = format!("{summary} · {held} held");
        }
    }
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary,
        detail: String::new(),
        consumes_interval: true,
    }
}

pub(super) fn projects(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: projects output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    let changed = value
        .get("changed")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    if value.get("changed").is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: counts(vec![(changed, "note changed", "notes changed")]),
        detail: String::new(),
        consumes_interval: true,
    }
}

/// Map exhausted transient reconcile retries onto escalating waits.
/// Kept inside the tasks adapter: other steps keep using `child_code`
/// / `contention_wait`. A partial apply (`applied_files` non-empty)
/// always stays a failure.
fn tasks_retry_wait(output: &RawRunOutput) -> Option<Adapted> {
    if output.interrupted || output.timed_out {
        return None;
    }
    if output.status == Some(0) {
        return None;
    }
    let value = stdout_value(output)?;
    if value
        .get("applied_files")
        .and_then(Value::as_array)
        .is_some_and(|files| !files.is_empty())
    {
        return None;
    }
    match value.get("reason").and_then(Value::as_str) {
        Some("lock_contention") => Some(Adapted {
            outcome: Outcome::Waiting,
            reason: "vault_busy".into(),
            summary: "vault busy · retrying next tick".into(),
            detail: "vault busy · retrying next tick".into(),
            consumes_interval: false,
        }),
        Some("vault_changed")
        | Some("quiet_period")
        | Some("unstable_read") => Some(Adapted {
            outcome: Outcome::Waiting,
            reason: "inputs_changed".into(),
            summary: "notes changed during planning · retrying".into(),
            detail: "notes changed during planning · retrying".into(),
            consumes_interval: true,
        }),
        _ => None,
    }
}

pub(super) fn tasks(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return append_lock_from_output(wait, output);
        }
        if let Some(wait) = offline_wait(output) {
            return append_lock_from_output(wait, output);
        }
        if let Some(wait) = tasks_retry_wait(output) {
            return append_lock_from_output(wait, output);
        }
        return append_lock_from_output(generic_ok(output, reason), output);
    }
    let Some(value) = stdout_value(output) else {
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() || text.trim() == "{}" {
            return Adapted {
                outcome: Outcome::Ok,
                reason: reason.into(),
                summary: "done".into(),
                detail: String::new(),
                consumes_interval: true,
            };
        }
        eprintln!("bob tick: warning: tasks output was not JSON");
        return Adapted {
            outcome: Outcome::Ok,
            reason: "unreadable_json".into(),
            summary: "done (unreadable JSON)".into(),
            detail: "stdout was not JSON".into(),
            consumes_interval: true,
        };
    };
    if value.get("marked_next").is_none() && value.get("ok").is_none() {
        return Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        };
    }
    let mut total = 0;
    for key in [
        "marked_next",
        "marked_in_progress",
        "cleared",
        "marked_blocked",
        "unblocked",
        "struck_completed_references",
        "moved_completed_references",
        "removed_canceled_references",
        "consumed_blocked_references",
        "removed_duplicate_lines",
        "dependency_projection_updates",
        "adopted_dependency_lines",
        "healed_dependency_links",
        "canonicalized_dependency_lines",
        "blocks_line_updates",
        "settled",
        "sorted_pomodoros",
        "coalesced_pomodoros",
        "gap_notes_moved",
        "gap_bullets_added",
        "gap_bullets_pruned",
    ] {
        total += value
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
    }
    append_lock_detail(
        Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: counts(vec![(total, "status change", "status changes")]),
            detail: String::new(),
            consumes_interval: true,
        },
        Some(&value),
    )
}

/// A note that someone saved while the child was planning its write.
fn stale_wait(output: &RawRunOutput, step: &str) -> Option<Adapted> {
    output.status?;
    let code = child_code(&stdout_value(output)?)?;
    let summary = format!("notes changed during {step} · retrying");
    (code == "stale_note").then(|| Adapted {
        outcome: Outcome::Waiting,
        reason: "inputs_changed".into(),
        summary: summary.clone(),
        detail: summary,
        consumes_interval: true,
    })
}

/// A task that Bob left alone is a count here and never a failure. A run that
/// stopped because too many tasks would move is one.
pub(super) fn ideas(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out {
        return generic_ok(output, reason);
    }
    let value = stdout_value(output);
    if output.status != Some(0) {
        // The sync brought the enrollment of another machine.
        let code = value.as_ref().and_then(child_code);
        if let (Some(value), Some(idea_notes::NOT_THE_MOVING_MACHINE)) =
            (&value, code.as_deref())
        {
            return Adapted {
                outcome: Outcome::Ok,
                reason: "skipped".into(),
                summary: "skipped on this host".into(),
                detail: child_detail(value),
                consumes_interval: true,
            };
        }
        return contention_wait(output)
            .or_else(|| offline_wait(output))
            .or_else(|| stale_wait(output, "the move"))
            .unwrap_or_else(|| generic_ok(output, reason));
    }
    let Some(value) = value else {
        return generic_ok(output, reason);
    };
    let count = |name: &str| get_u64(&value, &["counts", name]);
    let warnings = value
        .get("warnings")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: counts(vec![
            (count("moves"), "task moved", "tasks moved"),
            (count("left"), "task left", "tasks left"),
            (count("too_fresh"), "pair settling", "pairs settling"),
            (count("unsound"), "broken pair", "broken pairs"),
            (warnings, "warning", "warnings"),
        ]),
        detail: warning_lines(&value),
        consumes_interval: true,
    }
}

pub(super) fn tidy(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out {
        return generic_ok(output, reason);
    }
    if output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        if let Some(wait) = stale_wait(output, "tidy") {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        return generic_ok(output, reason);
    };
    let warnings = value
        .get("warnings")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    Adapted {
        outcome: Outcome::Ok,
        reason: reason.into(),
        summary: counts(vec![
            (
                get_u64(&value, &["counts", "tasks_changed"]),
                "task tidied",
                "tasks tidied",
            ),
            (
                get_u64(&value, &["counts", "notes_settling"]),
                "note settling",
                "notes settling",
            ),
            (warnings, "warning", "warnings"),
        ]),
        detail: String::new(),
        consumes_interval: true,
    }
}

fn next_wake_hhmm(value: &Value) -> Option<String> {
    let raw = value.get("next_wake_at")?.as_str()?;
    if let Ok(when) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(when.format("%H:%M").to_string());
    }
    raw.split_once('T')
        .map(|(_, rest)| rest.chars().take(5).collect())
        .filter(|hhmm: &String| hhmm.len() == 5 && hhmm.as_bytes()[2] == b':')
}

fn snooze_summary(value: &Value) -> String {
    let woken = value
        .get("woken")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let head = if woken == 0 {
        "nothing due".to_string()
    } else {
        format!("woke {woken}")
    };
    match next_wake_hhmm(value) {
        Some(hhmm) => format!("{head} · next {hhmm}"),
        None => head,
    }
}

pub(super) fn snooze(output: &RawRunOutput, reason: &str) -> Adapted {
    if output.interrupted || output.timed_out || output.status != Some(0) {
        if let Some(wait) = contention_wait(output) {
            return wait;
        }
        if let Some(wait) = offline_wait(output) {
            return wait;
        }
        return generic_ok(output, reason);
    }
    let Some(value) = stdout_value(output) else {
        return generic_ok(output, reason);
    };
    match value.get("status").and_then(Value::as_str) {
        Some("deferred") => Adapted {
            outcome: Outcome::Waiting,
            reason: "deferred".into(),
            summary: "deferred · retrying next tick".into(),
            detail: child_detail(&value),
            consumes_interval: false,
        },
        Some("skipped") => Adapted {
            outcome: Outcome::Ok,
            reason: "skipped".into(),
            summary: match value.get("skip_reason").and_then(Value::as_str) {
                Some("zone_unconfigured") => {
                    "skipped: timezone unconfigured".into()
                }
                _ => "skipped on this host".into(),
            },
            detail: String::new(),
            consumes_interval: true,
        },
        Some("woke") | Some("nothing_due") => Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: snooze_summary(&value),
            detail: String::new(),
            consumes_interval: true,
        },
        _ => Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: "done".into(),
            detail: String::new(),
            consumes_interval: true,
        },
    }
}

/// Every warning of the child on its own line. A step that succeeds has no
/// other place for them.
fn warning_lines(value: &Value) -> String {
    value
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `linked 2 under FIX, RSCH`, with each Pomodoro once.
fn agents_summary(value: &Value) -> String {
    let linked: Vec<&Value> = value
        .get("tasks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|task| {
            task.get("outcome").and_then(Value::as_str) == Some("linked")
        })
        .collect();
    if linked.is_empty() {
        return "nothing to link".into();
    }
    let mut names: Vec<&str> = Vec::new();
    for task in &linked {
        let name = task
            .get("pomodoro")
            .and_then(Value::as_str)
            .unwrap_or("an unnamed Pomodoro");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    format!("linked {} under {}", linked.len(), names.join(", "))
}

pub(super) fn agents(output: &RawRunOutput, reason: &str) -> Adapted {
    let is_cut_short = output.interrupted || output.timed_out;
    let Some(value) = stdout_value(output).filter(|_| !is_cut_short) else {
        return generic_ok(output, reason);
    };
    let skipped = |summary: &str| Adapted {
        outcome: Outcome::Ok,
        reason: "skipped".into(),
        summary: summary.into(),
        detail: String::new(),
        consumes_interval: true,
    };
    if output.status != Some(0) {
        // Who may write is a rule, not a fault, so it never fails the tick.
        return match child_code(&value).as_deref() {
            Some("server_host") => skipped("skipped on this host"),
            Some("agent_refused") => skipped("skipped: run by an agent"),
            _ => generic_ok(output, reason),
        };
    }
    let why = value.get("reason").and_then(Value::as_str);
    match value.get("status").and_then(Value::as_str) {
        Some("deferred") => {
            let warnings = warning_lines(&value);
            Adapted {
                outcome: Outcome::Waiting,
                reason: "deferred".into(),
                summary: "deferred · retrying next tick".into(),
                detail: if warnings.is_empty() {
                    why.unwrap_or_default().replace('_', " ")
                } else {
                    warnings
                },
                consumes_interval: false,
            }
        }
        Some("skipped") => skipped(match why {
            Some("zone_unconfigured") => "skipped: timezone unconfigured",
            _ => "skipped on this host",
        }),
        Some("linked" | "nothing_to_link") => Adapted {
            outcome: Outcome::Ok,
            reason: reason.into(),
            summary: agents_summary(&value),
            detail: warning_lines(&value),
            consumes_interval: true,
        },
        _ => generic_ok(output, reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::subprocess_runner::RawRunOutput;

    fn failed_with(code: &str) -> RawRunOutput {
        RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {
                    "code": code,
                    "message": format!("child failed with {code}"),
                },
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    fn failed_with_top_code(code: &str) -> RawRunOutput {
        RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "code": code,
                "message": format!("child failed with {code}"),
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    #[test]
    fn lock_busy_maps_to_vault_busy_wait_without_consuming_interval() {
        for code in ["lock_busy", "scan_busy"] {
            for output in [failed_with(code), failed_with_top_code(code)] {
                for adapted in [
                    generic_ok(&output, "due"),
                    snooze(&output, "due"),
                    agents(&output, "due"),
                    gcal(&output, "due"),
                    gmail(&output, "due"),
                    gkeep(&output, "due"),
                    refs(&output, "due"),
                    projects(&output, "due"),
                    tasks(&output, "due"),
                    ideas(&output, "due"),
                    tidy(&output, "due"),
                ] {
                    assert_eq!(adapted.outcome, Outcome::Waiting, "{code}");
                    assert_eq!(adapted.reason, "vault_busy", "{code}");
                    assert_eq!(
                        adapted.summary, "vault busy · retrying next tick",
                        "{code}"
                    );
                    assert!(!adapted.consumes_interval, "{code}");
                }
            }
        }
    }

    #[test]
    fn inputs_changed_maps_to_wait_that_consumes_interval() {
        for output in [
            failed_with("inputs_changed"),
            failed_with_top_code("inputs_changed"),
        ] {
            for adapted in [
                generic_ok(&output, "due"),
                snooze(&output, "due"),
                agents(&output, "due"),
                gcal(&output, "due"),
                refs(&output, "due"),
                projects(&output, "due"),
                tasks(&output, "due"),
                gmail(&output, "due"),
                gkeep(&output, "due"),
                ideas(&output, "due"),
                tidy(&output, "due"),
            ] {
                assert_eq!(adapted.outcome, Outcome::Waiting);
                assert_eq!(adapted.reason, "inputs_changed");
                assert_eq!(
                    adapted.summary,
                    "notes changed during scan · retrying"
                );
                assert!(adapted.consumes_interval);
            }
        }
    }

    #[test]
    fn interrupts_and_timeouts_still_fail() {
        let interrupted = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {"code": "lock_busy", "message": "busy"},
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: true,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let timed_out = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {"code": "inputs_changed", "message": "busy"},
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: true,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        for output in [&interrupted, &timed_out] {
            for adapted in [
                generic_ok(output, "due"),
                gcal(output, "due"),
                refs(output, "due"),
                projects(output, "due"),
            ] {
                assert_eq!(adapted.outcome, Outcome::Failed);
            }
        }
        assert_eq!(generic_ok(&interrupted, "due").reason, "interrupted");
        assert_eq!(generic_ok(&timed_out, "due").reason, "timeout");
    }

    #[test]
    fn other_codes_still_fail() {
        let output = failed_with("sync_failed");
        let adapted = generic_ok(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
    }

    #[test]
    fn tidy_stale_note_wait_consumes_interval_but_other_errors_fail() {
        let stale = failed_with("stale_note");
        let adapted = tidy(&stale, "due");
        assert_eq!(adapted.outcome, Outcome::Waiting);
        assert_eq!(adapted.reason, "inputs_changed");
        assert_eq!(adapted.summary, "notes changed during tidy · retrying");
        assert!(adapted.consumes_interval);

        let verify = failed_with("verify_failed");
        let adapted = tidy(&verify, "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
    }

    #[test]
    fn ideas_wait_for_changed_notes_and_skip_on_another_machine() {
        let adapted = ideas(&failed_with("stale_note"), "due");
        assert_eq!(adapted.outcome, Outcome::Waiting);
        assert_eq!(adapted.reason, "inputs_changed");
        assert!(adapted.consumes_interval);

        let other = failed_with(idea_notes::NOT_THE_MOVING_MACHINE);
        let adapted = ideas(&other, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.reason, "skipped");

        let adapted = ideas(&failed_with("too_many_moves"), "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
    }

    #[test]
    fn tidy_summary_uses_changed_settling_and_warning_counts() {
        let output = RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "ok": true,
                "counts": {"tasks_changed": 2, "notes_settling": 1},
                "warnings": ["one unsafe repair left unchanged"],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = tidy(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.reason, "due");
        assert_eq!(
            adapted.summary,
            "2 tasks tidied · 1 note settling · 1 warning"
        );
        assert!(adapted.consumes_interval);

        let no_changes = RawRunOutput {
            stdout: serde_json::json!({
                "ok": true,
                "counts": {"tasks_changed": 0, "notes_settling": 0},
                "warnings": [],
            })
            .to_string()
            .into_bytes(),
            ..output
        };
        assert_eq!(tidy(&no_changes, "due").summary, "no changes");
    }

    fn failed_with_kind(kind: &str) -> RawRunOutput {
        RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {
                    "code": "sync_failed",
                    "kind": kind,
                    "message": format!("remote unreachable: {kind}"),
                    "hint": "the vault remote is unreachable; the next run retries",
                },
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    #[test]
    fn each_transient_kind_maps_to_offline_without_consuming_interval() {
        for kind in ["network", "timeout", "rate_limited", "transient"] {
            let output = failed_with_kind(kind);
            for adapted in [
                generic_ok(&output, "due"),
                snooze(&output, "due"),
                agents(&output, "due"),
                gcal(&output, "due"),
                gmail(&output, "due"),
                gkeep(&output, "due"),
                refs(&output, "due"),
                projects(&output, "due"),
                tasks(&output, "due"),
                ideas(&output, "due"),
                tidy(&output, "due"),
            ] {
                assert_eq!(adapted.outcome, Outcome::Waiting, "{kind}");
                assert_eq!(adapted.reason, "offline", "{kind}");
                assert_eq!(
                    adapted.summary, "offline · retrying next tick",
                    "{kind}"
                );
                assert!(!adapted.consumes_interval, "{kind}");
            }
        }
    }

    #[test]
    fn mixed_and_untyped_kinds_still_fail() {
        let mixed = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "failure_kinds": ["network", "route_problem"],
                "warnings": ["skipped Gmail thread aa01: network: down"],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        assert_eq!(generic_ok(&mixed, "due").outcome, Outcome::Failed);
        let untyped = failed_with("sync_failed");
        assert_eq!(generic_ok(&untyped, "due").outcome, Outcome::Failed);
    }

    #[test]
    fn offline_yields_to_interrupts_timeouts_and_lock_busy() {
        let with_timeout = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {"code": "sync_failed", "kind": "network", "message": "down"},
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: true,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        assert_eq!(generic_ok(&with_timeout, "due").outcome, Outcome::Failed);
        let with_interrupt = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {"code": "sync_failed", "kind": "network", "message": "down"},
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: true,
            stdout_truncated: false,
            output_incomplete: false,
        };
        assert_eq!(generic_ok(&with_interrupt, "due").outcome, Outcome::Failed);
        let both = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "code": "lock_busy",
                "error": {"kind": "network", "message": "down"},
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = generic_ok(&both, "due");
        assert_eq!(adapted.outcome, Outcome::Waiting);
        assert_eq!(adapted.reason, "vault_busy");
    }

    #[test]
    fn failure_detail_carries_message_and_hint() {
        let output = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "error": {
                    "code": "sync_failed",
                    "kind": "auth",
                    "message": "remote unreachable: auth",
                    "hint": "run bob login again",
                },
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = generic_ok(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert!(
            adapted.detail.contains("remote unreachable"),
            "{}",
            adapted.detail
        );
        assert!(
            adapted.detail.contains("run bob login again"),
            "{}",
            adapted.detail
        );
        let gmail_like = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "failure_kinds": ["network"],
                "warnings": ["skipped Gmail thread aa01: network: gog could not reach Google"],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        // Gmail network documents wait, but a mixed Gmail failure names its
        // cause through the same detail path when it fails.
        let mixed = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "failure_kinds": ["network", "route_problem"],
                "warnings": ["skipped Gmail thread aa01: network: gog could not reach Google"],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let failed = generic_ok(&mixed, "due");
        assert_eq!(failed.outcome, Outcome::Failed);
        assert!(failed.detail.contains("network"), "{}", failed.detail);
        let _ = generic_ok(&gmail_like, "due");
    }

    #[test]
    fn gmail_archive_paused_fails_with_kind_and_warning_detail() {
        let warning = "Gmail archive paused (backlog_unconfirmed): 1 closed thread needs confirmation; preview with `bob gmail sync -d`, then confirm with `bob gmail sync -c abcd`";
        let output = RawRunOutput {
            status: Some(1),
            stdout: serde_json::json!({
                "ok": false,
                "failure_kinds": ["archive_paused"],
                "warnings": [warning],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = gmail(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
        assert_eq!(adapted.detail, format!("archive_paused\n{warning}"));
    }

    fn snooze_ok(
        status: &str,
        woken: usize,
        next: Option<&str>,
    ) -> RawRunOutput {
        let mut woken_rows = Vec::new();
        for index in 0..woken {
            woken_rows.push(serde_json::json!({
                "title": format!("task-{index}"),
            }));
        }
        RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "status": status,
                "woken": woken_rows,
                "next_wake_at": next,
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    #[test]
    fn snooze_summaries_and_nonfailure_deferred_skipped() {
        let woke = snooze(
            &snooze_ok("woke", 1, Some("2026-10-08T19:00:00-04:00")),
            "due",
        );
        assert_eq!(woke.outcome, Outcome::Ok);
        assert_eq!(woke.summary, "woke 1 · next 19:00");
        assert!(woke.consumes_interval);

        let idle = snooze(
            &snooze_ok("nothing_due", 0, Some("2026-10-08T19:00:00-04:00")),
            "due",
        );
        assert_eq!(idle.summary, "nothing due · next 19:00");
        assert!(idle.consumes_interval);

        let deferred = snooze(&snooze_ok("deferred", 0, None), "due");
        assert_eq!(deferred.outcome, Outcome::Waiting);
        assert_eq!(deferred.reason, "deferred");
        assert_eq!(deferred.summary, "deferred · retrying next tick");
        assert!(!deferred.consumes_interval);

        let skipped = snooze(&snooze_ok("skipped", 0, None), "due");
        assert_eq!(skipped.outcome, Outcome::Ok);
        assert_eq!(skipped.reason, "skipped");
        assert_eq!(skipped.summary, "skipped on this host");
        assert!(skipped.consumes_interval);
    }

    fn snooze_skipped(reason: &str) -> RawRunOutput {
        RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "status": "skipped",
                "woken": [],
                "skip_reason": reason,
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    #[test]
    fn snooze_skipped_summary_names_skip_reason() {
        let host = snooze(&snooze_skipped("writer_host"), "due");
        assert_eq!(host.outcome, Outcome::Ok);
        assert_eq!(host.reason, "skipped");
        assert_eq!(host.summary, "skipped on this host");
        assert!(host.consumes_interval);

        let zone = snooze(&snooze_skipped("zone_unconfigured"), "due");
        assert_eq!(zone.outcome, Outcome::Ok);
        assert_eq!(zone.reason, "skipped");
        assert_eq!(zone.summary, "skipped: timezone unconfigured");
        assert!(zone.consumes_interval);
    }

    fn agents_ran(status: i32, document: Value) -> RawRunOutput {
        RawRunOutput {
            status: Some(status),
            stdout: document.to_string().into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    fn agents_report(status: &str, reason: Option<&str>) -> Value {
        serde_json::json!({
            "ok": true, "status": status, "reason": reason,
            "tasks": [], "warnings": [],
        })
    }

    #[test]
    fn agents_summary_counts_new_links_and_names_each_pomodoro_once() {
        let task = |outcome: &str, pomodoro: Option<&str>| serde_json::json!({"outcome": outcome, "pomodoro": pomodoro});
        let summary = |tasks: Vec<Value>| {
            let mut report = agents_report("linked", None);
            report["tasks"] = Value::from(tasks);
            let adapted = agents(&agents_ran(0, report), "due");
            assert_eq!(adapted.outcome, Outcome::Ok);
            assert_eq!(adapted.reason, "due");
            assert!(adapted.consumes_interval);
            adapted.summary
        };
        assert_eq!(
            summary(vec![
                task("linked", Some("FIX")),
                task("present", Some("MEET")),
                task("linked", Some("RSCH")),
            ]),
            "linked 2 under FIX, RSCH"
        );
        assert_eq!(
            summary(vec![
                task("linked", Some("FIX")),
                task("blocked", None),
                task("linked", Some("FIX")),
            ]),
            "linked 2 under FIX"
        );
        assert_eq!(
            summary(vec![task("linked", None)]),
            "linked 1 under an unnamed Pomodoro"
        );
    }

    #[test]
    fn agents_with_no_new_link_keeps_the_warnings_as_detail() {
        let mut report = agents_report("nothing_to_link", None);
        report["tasks"] =
            serde_json::json!([{"outcome": "present", "pomodoro": "FIX"}]);
        report["warnings"] = serde_json::json!(["one", "two"]);
        let adapted = agents(&agents_ran(0, report), "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.summary, "nothing to link");
        assert_eq!(adapted.detail, "one\ntwo");
        assert!(adapted.consumes_interval);
    }

    #[test]
    fn agents_deferred_waits_and_says_why() {
        let busy = agents_report("deferred", Some("lock_busy"));
        let mut two_running =
            agents_report("deferred", Some("multiple_open_timed"));
        two_running["warnings"] = serde_json::json!(["close one"]);
        for (report, detail) in
            [(busy, "lock busy"), (two_running, "close one")]
        {
            let adapted = agents(&agents_ran(0, report), "due");
            assert_eq!(adapted.outcome, Outcome::Waiting);
            assert_eq!(adapted.reason, "deferred");
            assert_eq!(adapted.summary, "deferred · retrying next tick");
            assert_eq!(adapted.detail, detail);
            assert!(!adapted.consumes_interval);
        }
    }

    #[test]
    fn agents_that_may_not_write_are_skipped_and_other_errors_fail() {
        let refused = |code: &str| {
            agents_ran(
                2,
                serde_json::json!({
                    "ok": false,
                    "error": {"code": code, "message": "no"},
                }),
            )
        };
        let skips = [
            (
                agents_ran(0, agents_report("skipped", Some("writer_host"))),
                "skipped on this host",
            ),
            (
                agents_ran(
                    0,
                    agents_report("skipped", Some("zone_unconfigured")),
                ),
                "skipped: timezone unconfigured",
            ),
            (refused("server_host"), "skipped on this host"),
            (refused("agent_refused"), "skipped: run by an agent"),
        ];
        for (output, summary) in skips {
            let adapted = agents(&output, "due");
            assert_eq!(adapted.outcome, Outcome::Ok, "{summary}");
            assert_eq!(adapted.reason, "skipped", "{summary}");
            assert_eq!(adapted.summary, summary);
            assert!(adapted.consumes_interval, "{summary}");
        }
        let failed = agents(&refused("config_invalid"), "due");
        assert_eq!(failed.outcome, Outcome::Failed);
        assert_eq!(failed.summary, "exit 2 · config_invalid");
        let mut late = refused("server_host");
        late.timed_out = true;
        assert_eq!(agents(&late, "due").reason, "timeout");
    }

    #[test]
    fn tasks_success_appends_lock_summary_and_accepts_older_json() {
        let with_lock = RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "ok": true,
                "marked_next": [{"path": "tasks.md"}],
                "lock": {
                    "waited_ms": 150,
                    "attempts": 2,
                    "held_ms": 12,
                },
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = tasks(&with_lock, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.detail, "lock wait 150ms · 2 probes · held 12ms");

        let older = RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "ok": true,
                "marked_next": [{"path": "tasks.md"}],
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = tasks(&older, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.detail, "");
    }

    #[test]
    fn tasks_summary_counts_gap_note_moves() {
        let output = RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "ok": true,
                "gap_notes_moved": [{
                    "from": "11:55",
                    "at": "12:10",
                    "text": "Lunch",
                    "line": 8,
                    "start": "12:10",
                    "end": "13:00",
                    "minutes": 50,
                    "open": false,
                    "basis": "ledger"
                }]
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = tasks(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.summary, "1 status change");
    }

    #[test]
    fn tasks_summary_counts_gap_bullets() {
        let output = RawRunOutput {
            status: Some(0),
            stdout: serde_json::json!({
                "ok": true,
                "gap_bullets_added": [{
                    "at": "10:00",
                    "start": "10:00",
                    "end": "12:00",
                    "minutes": 120
                }]
            })
            .to_string()
            .into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        };
        let adapted = tasks(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Ok);
        assert_eq!(adapted.summary, "1 status change");
    }

    fn tasks_failed_reason(
        reason: &str,
        applied_files: &[&str],
        with_lock: bool,
    ) -> RawRunOutput {
        let mut value = serde_json::json!({
            "ok": false,
            "reason": reason,
            "error": format!("the vault changed ({reason}); rerun the command"),
            "applied_files": applied_files,
        });
        if with_lock {
            value["lock"] = serde_json::json!({
                "waited_ms": 1000,
                "attempts": 8,
                "held_ms": 0,
            });
        }
        RawRunOutput {
            status: Some(1),
            stdout: value.to_string().into_bytes(),
            stderr: Vec::new(),
            timed_out: false,
            interrupted: false,
            stdout_truncated: false,
            output_incomplete: false,
        }
    }

    #[test]
    fn tasks_failure_appends_lock_summary() {
        let output = tasks_failed_reason("lock_contention", &[], true);
        let adapted = tasks(&output, "due");
        assert_eq!(adapted.outcome, Outcome::Waiting);
        assert_eq!(adapted.reason, "vault_busy");
        assert!(
            adapted
                .detail
                .contains("lock wait 1000ms · 8 probes · held 0ms"),
            "{}",
            adapted.detail
        );
    }

    #[test]
    fn tasks_lock_contention_waits_without_consuming_interval() {
        let adapted =
            tasks(&tasks_failed_reason("lock_contention", &[], true), "due");
        assert_eq!(adapted.outcome, Outcome::Waiting);
        assert_eq!(adapted.reason, "vault_busy");
        assert_eq!(adapted.summary, "vault busy · retrying next tick");
        assert!(!adapted.consumes_interval);
        assert!(
            adapted
                .detail
                .contains("lock wait 1000ms · 8 probes · held 0ms"),
            "{}",
            adapted.detail
        );
    }

    #[test]
    fn tasks_transient_input_reasons_wait_and_consume_interval() {
        for reason in ["vault_changed", "quiet_period", "unstable_read"] {
            let adapted = tasks(&tasks_failed_reason(reason, &[], true), "due");
            assert_eq!(adapted.outcome, Outcome::Waiting, "{reason}");
            assert_eq!(adapted.reason, "inputs_changed", "{reason}");
            assert_eq!(
                adapted.summary, "notes changed during planning · retrying",
                "{reason}"
            );
            assert!(adapted.consumes_interval, "{reason}");
            assert!(
                adapted
                    .detail
                    .contains("lock wait 1000ms · 8 probes · held 0ms"),
                "{reason}: {}",
                adapted.detail
            );
        }
    }

    #[test]
    fn tasks_partial_apply_stays_failed() {
        let adapted = tasks(
            &tasks_failed_reason("vault_changed", &["tasks.md"], true),
            "due",
        );
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
        assert!(
            adapted
                .detail
                .contains("lock wait 1000ms · 8 probes · held 0ms"),
            "{}",
            adapted.detail
        );
    }

    #[test]
    fn tasks_unknown_reason_stays_failed() {
        let adapted =
            tasks(&tasks_failed_reason("disk_full", &[], true), "due");
        assert_eq!(adapted.outcome, Outcome::Failed);
        assert_eq!(adapted.reason, "exit_nonzero");
        assert!(
            adapted
                .detail
                .contains("lock wait 1000ms · 8 probes · held 0ms"),
            "{}",
            adapted.detail
        );
    }
}
