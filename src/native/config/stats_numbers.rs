//! `stats.numbers` and `stats.collect`: the daily numbers Bob keeps in each
//! day's note, and the commands that supply them.
//!
//! Parsing never fails the `stats:` load. Each invalid entry becomes a
//! [`NumbersProblem`]: reports warn about it and skip that entry, while
//! `bob stats collect` refuses to write until every problem is fixed.

use std::{collections::HashSet, path::Path, time::Duration};

use chrono::NaiveDate;
use serde_yaml::{Mapping, Value};

use crate::native::{
    props::roles::day_property_has_meaning,
    stats::{
        range::parse_iso_date,
        registry::{builtin_ids, is_metric_id},
    },
    writer_pin::host_slug,
};

/// The band has room for this many numbers.
pub(crate) const MAX_NUMBERS: usize = 6;
pub(crate) const DEFAULT_SOURCE_TIMEOUT: Duration = Duration::from_secs(120);
/// The only substitution in a source command.
pub(crate) const DATE_PLACEHOLDER: &str = "{date}";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NumbersConfig {
    /// Valid entries in config order.
    pub(crate) numbers: Vec<NumberDef>,
    /// Host slug that may write collected numbers.
    pub(crate) host: Option<String>,
    /// Valid sources in config order.
    pub(crate) sources: Vec<SourceDef>,
    pub(crate) problems: Vec<NumbersProblem>,
}

/// One daily number. `id` is both the property name and the metric ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberDef {
    pub(crate) id: String,
    pub(crate) label: String,
    /// `None` for a number typed by hand.
    pub(crate) origin: Option<NumberOrigin>,
    pub(crate) since: Option<NaiveDate>,
}

/// Where a collected number comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberOrigin {
    pub(crate) source: String,
    /// JSON Pointer into the source's output.
    pub(crate) pointer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceDef {
    pub(crate) name: String,
    /// The command split into words; never run through a shell.
    pub(crate) argv: Vec<String>,
    /// JSON Pointers and the exact values that must be present before any
    /// number from the output is trusted.
    pub(crate) require: Vec<(String, serde_json::Value)>,
    pub(crate) timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumbersProblem {
    /// The number the problem belongs to, when it names one.
    pub(crate) id: Option<String>,
    pub(crate) message: String,
}

impl NumbersConfig {
    pub(crate) fn collected(
        &self,
    ) -> impl Iterator<Item = (&NumberDef, &NumberOrigin)> {
        self.numbers
            .iter()
            .filter_map(|number| Some((number, number.origin.as_ref()?)))
    }

    #[cfg(test)]
    fn source(&self, name: &str) -> Option<&SourceDef> {
        self.sources.iter().find(|source| source.name == name)
    }

    fn problem(&mut self, id: Option<&str>, message: String) {
        self.problems.push(NumbersProblem {
            id: id.map(str::to_string),
            message,
        });
    }
}

pub(crate) fn parse_numbers(
    numbers: Option<&Value>,
    collect: Option<&Value>,
    user_metrics: &[(String, Value)],
    path: &Path,
) -> NumbersConfig {
    let mut parsed = NumbersConfig::default();
    let known_sources = parse_collect(collect, path, &mut parsed);
    let entries = match numbers {
        None | Some(Value::Null) => &[][..],
        Some(Value::Sequence(entries)) => entries.as_slice(),
        Some(_) => {
            let message =
                format!("stats.numbers in {} must be a list", path.display());
            parsed.problem(None, message);
            &[][..]
        }
    };
    let mut seen = HashSet::new();
    for (index, entry) in entries.iter().enumerate() {
        let id = entry.get("id").and_then(Value::as_str).map(str::trim);
        let result = if index >= MAX_NUMBERS {
            Err(format!("is past the limit of {MAX_NUMBERS} numbers"))
        } else {
            parse_number(entry, id, &seen, user_metrics, &known_sources)
        };
        if let Some(id) = id {
            seen.insert(id.to_string());
        }
        match result {
            Ok(number) => parsed.numbers.push(number),
            Err(reason) => {
                let message = format!(
                    "stats.numbers[{index}]{} in {} {reason}",
                    id.map(|id| format!(" ({id})")).unwrap_or_default(),
                    path.display()
                );
                parsed.problem(id, message);
            }
        }
    }
    if parsed.host.is_none() && parsed.collected().next().is_some() {
        let message = format!(
            "stats.collect.host in {} must name the one host that collects",
            path.display()
        );
        parsed.problem(None, message);
    }
    parsed
}

fn parse_number(
    entry: &Value,
    id: Option<&str>,
    seen: &HashSet<String>,
    user_metrics: &[(String, Value)],
    known_sources: &HashSet<String>,
) -> Result<NumberDef, String> {
    let Value::Mapping(mapping) = entry else {
        return Err("must be a mapping".to_string());
    };
    let id = id.ok_or("needs an `id`")?;
    if !is_metric_id(id) {
        return Err("must have a lowercase id matching [a-z][a-z0-9_]*".into());
    }
    if seen.contains(id) {
        return Err("repeats the id of another number".into());
    }
    if builtin_ids().any(|builtin| builtin == id) {
        return Err("repeats the id of a built-in metric".into());
    }
    if user_metrics.iter().any(|(metric, _)| metric == id) {
        return Err("repeats the id of a stats.metrics entry".into());
    }
    if day_property_has_meaning(id) {
        return Err(
            "uses a property that already has a meaning on daily notes".into(),
        );
    }
    let label = match text(mapping, "label")? {
        Some(label) => label,
        None => words(id),
    };
    let origin = match (text(mapping, "from")?, text(mapping, "value")?) {
        (None, None) => None,
        (Some(source), Some(pointer)) => {
            if !known_sources.contains(&source) {
                return Err(format!("names unknown source {source:?}"));
            }
            check_pointer(&pointer)
                .map_err(|reason| format!("has a `value` that {reason}"))?;
            Some(NumberOrigin { source, pointer })
        }
        _ => return Err("needs both `from` and `value`, or neither".into()),
    };
    let since = match text(mapping, "since")? {
        None => None,
        Some(since) => Some(
            parse_iso_date(&since)
                .ok_or("has a `since` that is not YYYY-MM-DD")?,
        ),
    };
    Ok(NumberDef {
        id: id.to_string(),
        label,
        origin,
        since,
    })
}

/// Parse `stats.collect`. Returns every source name the config defines, so a
/// broken source is reported once instead of also as an unknown name on each
/// number that uses it.
fn parse_collect(
    collect: Option<&Value>,
    path: &Path,
    parsed: &mut NumbersConfig,
) -> HashSet<String> {
    let mut known = HashSet::new();
    let shown = path.display();
    let mapping = match collect {
        None | Some(Value::Null) => return known,
        Some(Value::Mapping(mapping)) => mapping,
        Some(_) => {
            parsed.problem(
                None,
                format!("stats.collect in {shown} must be a mapping"),
            );
            return known;
        }
    };
    match text(mapping, "host") {
        Ok(None) => {}
        Ok(Some(host)) if !host_slug(&host).is_empty() => {
            parsed.host = Some(host_slug(&host));
        }
        _ => parsed.problem(
            None,
            format!("stats.collect.host in {shown} must be a host name"),
        ),
    }
    let sources = match mapping.get("sources") {
        None | Some(Value::Null) => return known,
        Some(Value::Mapping(sources)) => sources,
        Some(_) => {
            parsed.problem(
                None,
                format!("stats.collect.sources in {shown} must be a mapping"),
            );
            return known;
        }
    };
    for (name, value) in sources {
        let Some(name) = name.as_str() else {
            parsed.problem(
                None,
                format!("stats.collect.sources in {shown} needs text names"),
            );
            continue;
        };
        known.insert(name.to_string());
        match parse_source(name, value) {
            Ok(source) => parsed.sources.push(source),
            Err(reason) => parsed.problem(
                None,
                format!("stats.collect.sources.{name} in {shown} {reason}"),
            ),
        }
    }
    known
}

fn parse_source(name: &str, value: &Value) -> Result<SourceDef, String> {
    let Value::Mapping(mapping) = value else {
        return Err("must be a mapping".into());
    };
    let command = text(mapping, "command")?.ok_or("needs a `command`")?;
    if command.contains('\0') {
        return Err("has a `command` with a NUL byte".into());
    }
    let argv = shlex::split(&command)
        .ok_or("has a `command` with malformed quoting")?;
    if argv.first().is_none_or(String::is_empty) {
        return Err("has an empty `command`".into());
    }
    if !argv.iter().any(|word| word.contains(DATE_PLACEHOLDER)) {
        return Err(format!("needs {DATE_PLACEHOLDER} in its `command`"));
    }
    let require = match mapping.get("require") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Mapping(require)) => require
            .iter()
            .map(|(pointer, expected)| {
                let pointer = pointer
                    .as_str()
                    .ok_or("has a `require` key that is not text")?;
                check_pointer(pointer).map_err(|reason| {
                    format!("has a `require` key that {reason}")
                })?;
                let expected = serde_json::to_value(expected)
                    .map_err(|_| "has a `require` value JSON cannot hold")?;
                Ok((pointer.to_string(), expected))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("has a `require` that is not a mapping".into()),
    };
    let timeout = match mapping.get("timeout") {
        None | Some(Value::Null) => DEFAULT_SOURCE_TIMEOUT,
        Some(value) => value
            .as_u64()
            .filter(|seconds| (1..=86_400).contains(seconds))
            .map(Duration::from_secs)
            .ok_or("has a `timeout` that is not a whole number of seconds")?,
    };
    Ok(SourceDef {
        name: name.to_string(),
        argv,
        require,
        timeout,
    })
}

/// A non-empty text value, `None` when absent, or an error for another type.
fn text(mapping: &Mapping, key: &str) -> Result<Option<String>, String> {
    match mapping.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => {
            Ok(Some(value.trim().to_string()))
        }
        Some(_) => Err(format!("has a `{key}` that is not text")),
    }
}

fn check_pointer(pointer: &str) -> Result<(), &'static str> {
    if pointer.starts_with('/') {
        Ok(())
    } else {
        Err("is not a JSON Pointer such as /data/count")
    }
}

/// `beads_opened` reads as `Beads opened`.
fn words(id: &str) -> String {
    let spaced = id.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => spaced,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::config::parse_stats_config;

    fn parse(stats: &str) -> NumbersConfig {
        parse_stats_config(stats, Path::new("/config.yml"))
            .expect("numbers never fail the load")
            .numbers
    }

    const SOURCES: &str = "
stats:
  collect:
    host: Athena
    sources:
      sase:
        command: sase stats project -r {date} -j
        require: { /freshness/status: confirmed }
      beads:
        command: sase bob stats -r {date} -f json
        timeout: 30
";

    fn with_numbers(entries: &str) -> NumbersConfig {
        parse(&format!("{SOURCES}  numbers:\n{entries}"))
    }

    fn only_problem(entries: &str) -> String {
        let config = with_numbers(entries);
        assert_eq!(config.problems.len(), 1, "{:?}", config.problems);
        config.problems[0].message.clone()
    }

    #[test]
    fn parses_the_documented_shape_in_order() {
        let config = with_numbers(
            "    - { id: commits, label: Commits, from: sase, value: /data/commits }
    - { id: beads_opened, from: beads, value: /opened, since: 2026-12-16 }
    - { id: pages_read }
",
        );
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!(config.host.as_deref(), Some("athena"));
        let ids: Vec<_> =
            config.numbers.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["commits", "beads_opened", "pages_read"]);
        assert_eq!(config.numbers[1].label, "Beads opened");
        assert_eq!(
            config.numbers[1].since,
            NaiveDate::from_ymd_opt(2026, 12, 16)
        );
        assert!(config.numbers[2].origin.is_none());
        assert_eq!(config.collected().count(), 2);
        let sase = config.source("sase").unwrap();
        assert_eq!(
            sase.argv,
            ["sase", "stats", "project", "-r", "{date}", "-j"]
        );
        assert_eq!(
            sase.require,
            [("/freshness/status".into(), "confirmed".into())]
        );
        assert_eq!(sase.timeout, DEFAULT_SOURCE_TIMEOUT);
        assert_eq!(
            config.source("beads").unwrap().timeout,
            Duration::from_secs(30)
        );
    }

    #[test]
    fn absent_and_empty_lists_configure_nothing() {
        for text in ["stats:\n", "stats:\n  numbers: []\n", SOURCES] {
            let config = parse(text);
            assert!(config.numbers.is_empty());
            assert!(config.problems.is_empty(), "{:?}", config.problems);
        }
    }

    #[test]
    fn each_invalid_entry_is_one_problem() {
        for (entry, expected) in [
            ("    - 7\n", "must be a mapping"),
            ("    - { label: X }\n", "needs an `id`"),
            ("    - { id: Commits }\n", "lowercase id"),
            ("    - { id: worked }\n", "built-in metric"),
            ("    - { id: summary }\n", "already has a meaning"),
            ("    - { id: created_drafted }\n", "already has a meaning"),
            ("    - { id: a, from: nope, value: /a }\n", "unknown source"),
            ("    - { id: a, from: sase }\n", "both `from` and `value`"),
            ("    - { id: a, value: /a }\n", "both `from` and `value`"),
            (
                "    - { id: a, from: sase, value: a }\n",
                "not a JSON Pointer",
            ),
            ("    - { id: a, since: soon }\n", "not YYYY-MM-DD"),
        ] {
            let message = only_problem(entry);
            assert!(message.contains(expected), "{entry}: {message}");
            assert!(message.contains("/config.yml"), "{message}");
        }
        assert!(only_problem("    - { id: a }\n    - { id: a }\n")
            .contains("another number"));
        let repeated = parse(
            "stats:\n  metrics:\n    a: { label: A, kind: field, field: a }\n  numbers:\n    - { id: a }\n",
        );
        assert!(repeated.problems[0].message.contains("stats.metrics"));
        assert_eq!(repeated.problems[0].id.as_deref(), Some("a"));
    }

    #[test]
    fn a_seventh_entry_is_refused_and_the_first_six_stay() {
        let entries: String = (1..=7)
            .map(|index| format!("    - {{ id: n{index} }}\n"))
            .collect();
        let config = with_numbers(&entries);
        assert_eq!(config.numbers.len(), MAX_NUMBERS);
        assert_eq!(config.problems.len(), 1);
        assert_eq!(config.problems[0].id.as_deref(), Some("n7"));
    }

    #[test]
    fn a_broken_source_is_reported_once_and_keeps_its_numbers() {
        for (source, expected) in [
            ("{ command: count }", "{date}"),
            ("{ command: \"count '{date}\" }", "malformed quoting"),
            ("{ timeout: 5 }", "needs a `command`"),
            ("{ command: count {date}, timeout: 0 }", "`timeout`"),
            (
                "{ command: count {date}, require: { status: ok } }",
                "JSON Pointer",
            ),
        ] {
            // `{date}` needs quotes inside a YAML flow mapping.
            let source = source.replace("count {date},", "\"count {date}\",");
            let config = parse(&format!(
                "stats:\n  collect:\n    host: h\n    sources:\n      s: {source}\n  numbers:\n    - {{ id: a, from: s, value: /a }}\n"
            ));
            assert_eq!(config.problems.len(), 1, "{:?}", config.problems);
            let message = &config.problems[0].message;
            assert!(message.contains(expected), "{source}: {message}");
            assert_eq!(config.numbers.len(), 1);
        }
    }

    #[test]
    fn collected_numbers_need_a_host() {
        let config = parse(
            "stats:\n  collect:\n    sources:\n      s: { command: \"c {date}\" }\n  numbers:\n    - { id: a, from: s, value: /a }\n",
        );
        assert!(config.problems[0].message.contains("stats.collect.host"));
    }

    #[test]
    fn shell_characters_stay_inside_their_words() {
        let config = parse(
            "stats:\n  collect:\n    host: h\n    sources:\n      s: { command: \"count {date} ; echo $HOME | tee '>x'\" }\n",
        );
        assert_eq!(
            config.sources[0].argv,
            ["count", "{date}", ";", "echo", "$HOME", "|", "tee", ">x"]
        );
    }
}
