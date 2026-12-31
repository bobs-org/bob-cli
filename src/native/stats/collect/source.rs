//! Running one source command and trusting, or not, what it prints.

use std::{path::Path, time::Duration};

use chrono::NaiveDate;
use serde_json::Value;

use crate::native::{
    config::stats_numbers::{SourceDef, DATE_PLACEHOLDER},
    env as bob_env,
    subprocess_runner::{run_raw, RawRunSpec},
};

const STDOUT_CAP: usize = 16 * 1024 * 1024;
const STDERR_CAP: usize = 64 * 1024;
const TERM_GRACE: Duration = Duration::from_secs(2);

/// Run `source` for one day and return its output once every `require` value
/// matches. Any doubt is an error with a reason.
pub(super) fn run(source: &SourceDef, day: NaiveDate) -> Result<Value, String> {
    let day = day.format("%Y-%m-%d").to_string();
    let mut words = source
        .argv
        .iter()
        .map(|word| word.replace(DATE_PLACEHOLDER, &day));
    let program = words.next().unwrap_or_default();
    let output = run_raw(&RawRunSpec {
        program: bob_env::expand_tilde(Path::new(&program)),
        args: words.map(Into::into).collect(),
        env: Vec::new(),
        env_remove: Vec::new(),
        timeout: source.timeout,
        term_grace: Some(TERM_GRACE),
        interrupt: None,
        stdout_cap: STDOUT_CAP,
        stderr_cap: STDERR_CAP,
    })
    .map_err(|error| format!("could not run {program}: {error}"))?;
    if output.timed_out {
        return Err(format!("timed out after {}s", source.timeout.as_secs()));
    }
    if output.status != Some(0) {
        let status = output
            .status
            .map_or("a signal".to_string(), |code| format!("status {code}"));
        let detail = last_line(&output.stderr)
            .map(|line| format!(": {line}"))
            .unwrap_or_default();
        return Err(format!("stopped with {status}{detail}"));
    }
    if output.stdout_truncated || output.output_incomplete {
        return Err("printed more output than Bob could read".to_string());
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "did not print JSON".to_string())?;
    check_required(source, &value)?;
    Ok(value)
}

fn check_required(source: &SourceDef, output: &Value) -> Result<(), String> {
    for (pointer, expected) in &source.require {
        match output.pointer(pointer) {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return Err(format!("{pointer} is {actual}, not {expected}"));
            }
            None => return Err(format!("{pointer} is absent")),
        }
    }
    Ok(())
}

/// The whole number of zero or more at `pointer`.
pub(super) fn number_at(output: &Value, pointer: &str) -> Result<i64, String> {
    let value = output
        .pointer(pointer)
        .ok_or_else(|| format!("{pointer} is absent"))?;
    value
        .as_i64()
        .filter(|value| *value >= 0)
        .ok_or_else(|| format!("{pointer} is {value}, not a whole number"))
}

/// The last non-blank stderr line, safe to print on one line.
fn last_line(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).rfind(|line| !line.is_empty())?;
    Some(
        line.chars()
            .filter(|character| !character.is_control())
            .take(200)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(script: &str, require: &[(&str, Value)]) -> SourceDef {
        SourceDef {
            name: "s".to_string(),
            argv: ["sh", "-c", script, "sh", "{date}"]
                .map(str::to_string)
                .to_vec(),
            require: require
                .iter()
                .map(|(pointer, value)| (pointer.to_string(), value.clone()))
                .collect(),
            timeout: Duration::from_secs(30),
        }
    }

    fn run_script(script: &str) -> Result<Value, String> {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        run(&source(script, &[("/status", "complete".into())]), day)
    }

    #[test]
    fn a_confirmed_output_is_trusted_and_gets_the_date() {
        let output =
            run_script(r#"printf '{"status":"complete","day":"%s"}' "$1""#)
                .unwrap();
        assert_eq!(output["day"], "2026-12-30");
    }

    #[test]
    fn every_doubtful_output_is_an_error() {
        for (script, expected) in [
            ("echo no >&2; echo oops >&2; exit 3", "status 3: oops"),
            ("echo '{\"status\":\"complete\"}'; exit 1", "status 1"),
            ("echo counting; echo '{}'", "did not print JSON"),
            ("true", "did not print JSON"),
            ("echo '{}'", "/status is absent"),
            (
                "echo '{\"status\":\"partial\"}'",
                "/status is \"partial\", not \"complete\"",
            ),
        ] {
            let error = run_script(script).unwrap_err();
            assert!(error.contains(expected), "{script}: {error}");
        }
    }

    #[test]
    fn a_missing_program_and_a_slow_one_are_errors() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let mut missing = source("", &[]);
        missing.argv[0] = "/definitely/missing/program".to_string();
        assert!(run(&missing, day).unwrap_err().contains("could not run"));
        let mut slow = source("sleep 30", &[]);
        slow.timeout = Duration::from_millis(100);
        assert!(run(&slow, day).unwrap_err().contains("timed out"));
    }

    #[test]
    fn only_whole_numbers_of_zero_or_more_count() {
        let output = serde_json::json!({
            "zero": 0, "many": 119, "negative": -1, "fraction": 1.5,
            "text": "7", "nothing": null, "huge": u64::MAX,
        });
        assert_eq!(number_at(&output, "/zero"), Ok(0));
        assert_eq!(number_at(&output, "/many"), Ok(119));
        for pointer in [
            "/negative",
            "/fraction",
            "/text",
            "/nothing",
            "/huge",
            "/absent",
        ] {
            assert!(number_at(&output, pointer).is_err(), "{pointer}");
        }
    }
}
