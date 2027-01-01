//! `stats.numbers` and `stats.collect`: the daily tallies Bob keeps in each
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

/// The band has room for this many tallies.
pub(crate) const MAX_NUMBERS: usize = 6;
/// The line under a tally has room for this many details.
pub(crate) const MAX_DETAILS: usize = 2;
pub(crate) const DEFAULT_SOURCE_TIMEOUT: Duration = Duration::from_secs(120);
/// The only substitution in a source command.
pub(crate) const DATE_PLACEHOLDER: &str = "{date}";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NumbersConfig {
    /// Valid tallies in config order.
    pub(crate) numbers: Vec<NumberDef>,
    /// Host slug that may write collected numbers.
    pub(crate) host: Option<String>,
    /// Valid sources in config order.
    pub(crate) sources: Vec<SourceDef>,
    pub(crate) problems: Vec<NumbersProblem>,
}

/// What a tally measures. The config key that holds its JSON Pointer says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberKind {
    /// `value`: a count, so a period adds up its days.
    Count,
    /// `percent`: an average, so a period takes the mean of its days.
    Percent,
    /// `minutes`: a count of minutes, for a detail only.
    Minutes,
}

impl NumberKind {
    /// Every key that can hold a pointer.
    const ALL: [Self; 3] = [Self::Count, Self::Percent, Self::Minutes];

    fn key(self) -> &'static str {
        match self {
            Self::Count => "value",
            Self::Percent => "percent",
            Self::Minutes => "minutes",
        }
    }
}

/// One daily tally, or one detail of a tally. `id` is both the property name
/// and the metric ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberDef {
    pub(crate) id: String,
    /// For a detail, the words after its value: `44 queued`.
    pub(crate) label: String,
    pub(crate) kind: NumberKind,
    /// `None` for a tally typed by hand.
    pub(crate) origin: Option<NumberOrigin>,
    pub(crate) since: Option<NaiveDate>,
    pub(crate) is_detail: bool,
    /// Shown divided by this other detail of the same tally.
    pub(crate) per: Option<String>,
    /// The line under this tally. A detail shares its tally's source and
    /// `since`, and has no details of its own.
    pub(crate) detail: Vec<NumberDef>,
}

impl NumberDef {
    /// This tally, then its details: everything one source run supplies
    /// together.
    pub(crate) fn members(&self) -> impl Iterator<Item = &NumberDef> {
        std::iter::once(self).chain(&self.detail)
    }

    /// The name of this entry's own property and metric. A detail's label is
    /// written to follow its value, and with `per` it names the quotient, so
    /// the property goes by its ID instead.
    pub(crate) fn property_label(&self) -> String {
        if self.is_detail {
            title_words(&self.id)
        } else {
            self.label.clone()
        }
    }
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
    /// Every tally followed by its details, in config order.
    pub(crate) fn properties(&self) -> impl Iterator<Item = &NumberDef> {
        self.numbers.iter().flat_map(NumberDef::members)
    }

    /// The properties a source supplies, details included.
    pub(crate) fn collected(
        &self,
    ) -> impl Iterator<Item = (&NumberDef, &NumberOrigin)> {
        self.properties()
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
            Err(format!("is past the limit of {MAX_NUMBERS} tallies"))
        } else {
            parse_number(entry, id, &seen, user_metrics, &known_sources)
        };
        seen.extend(id.map(str::to_string));
        seen.extend(detail_ids(entry));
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
    check_id(id, seen, user_metrics)?;
    let label = match text(mapping, "label")? {
        Some(label) => label,
        None => title_words(id),
    };
    let pointer = pointer(mapping)?;
    let source = text(mapping, "from")?;
    let (kind, origin) = match (source, pointer) {
        (_, Some((NumberKind::Minutes, _))) => {
            return Err("has `minutes`, which only a detail may have".into());
        }
        (None, None) => (NumberKind::Count, None),
        (Some(source), Some((kind, pointer))) => {
            if !known_sources.contains(&source) {
                return Err(format!("names unknown source {source:?}"));
            }
            (kind, Some(NumberOrigin { source, pointer }))
        }
        _ => {
            return Err("needs both `from` and `value` (or `percent`), \
                        or neither"
                .into());
        }
    };
    if has(mapping, "per") {
        return Err("has `per`, which only a detail may have".into());
    }
    let since = match text(mapping, "since")? {
        None => None,
        Some(since) => Some(
            parse_iso_date(&since)
                .ok_or("has a `since` that is not YYYY-MM-DD")?,
        ),
    };
    let mut number = NumberDef {
        id: id.to_string(),
        label,
        kind,
        origin,
        since,
        is_detail: false,
        per: None,
        detail: Vec::new(),
    };
    number.detail = parse_details(mapping, &number, seen, user_metrics)?;
    Ok(number)
}

/// A property name that no metric, other tally, or daily-note key uses.
fn check_id(
    id: &str,
    seen: &HashSet<String>,
    user_metrics: &[(String, Value)],
) -> Result<(), String> {
    if !is_metric_id(id) {
        return Err("must have a lowercase id matching [a-z][a-z0-9_]*".into());
    }
    if seen.contains(id) {
        return Err("repeats the id of another tally".into());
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
    Ok(())
}

/// The one pointer of an entry and the kind its key names.
fn pointer(mapping: &Mapping) -> Result<Option<(NumberKind, String)>, String> {
    let mut found = None;
    for kind in NumberKind::ALL {
        let key = kind.key();
        let Some(pointer) = text(mapping, key)? else {
            continue;
        };
        if let Some((other, _)) = &found {
            let other = NumberKind::key(*other);
            return Err(format!("has both `{other}` and `{key}`"));
        }
        check_pointer(&pointer)
            .map_err(|reason| format!("has a `{key}` that {reason}"))?;
        found = Some((kind, pointer));
    }
    Ok(found)
}

/// Every ID named in an entry's `detail`, valid or not.
fn detail_ids(entry: &Value) -> Vec<String> {
    entry
        .get("detail")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|detail| detail.get("id")?.as_str())
        .map(|id| id.trim().to_string())
        .collect()
}

fn parse_details(
    mapping: &Mapping,
    tally: &NumberDef,
    seen: &HashSet<String>,
    user_metrics: &[(String, Value)],
) -> Result<Vec<NumberDef>, String> {
    let entries = match mapping.get("detail") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Sequence(entries)) => entries,
        Some(_) => return Err("has a `detail` that is not a list".into()),
    };
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let Some(origin) = &tally.origin else {
        return Err("has a `detail` but no `from`".into());
    };
    if entries.len() > MAX_DETAILS {
        return Err(format!("has more than {MAX_DETAILS} details"));
    }
    let mut seen = seen.clone();
    seen.insert(tally.id.clone());
    let mut details = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let detail = parse_detail(entry, tally, origin, &seen, user_metrics)
            .map_err(|reason| {
                let id = entry.get("id").and_then(Value::as_str);
                let id = id.map(|id| format!(" ({id})")).unwrap_or_default();
                format!("has detail[{index}]{id}, which {reason}")
            })?;
        seen.insert(detail.id.clone());
        details.push(detail);
    }
    for detail in &details {
        let Some(per) = &detail.per else { continue };
        if !details.iter().any(|other| {
            other.id == *per
                && other.id != detail.id
                && other.kind == NumberKind::Count
        }) {
            return Err(format!(
                "has detail ({}) with a `per` that is not another count in \
                 the same `detail`",
                detail.id
            ));
        }
    }
    Ok(details)
}

fn parse_detail(
    entry: &Value,
    tally: &NumberDef,
    origin: &NumberOrigin,
    seen: &HashSet<String>,
    user_metrics: &[(String, Value)],
) -> Result<NumberDef, String> {
    let Value::Mapping(mapping) = entry else {
        return Err("must be a mapping".into());
    };
    let id = text(mapping, "id")?.ok_or("needs an `id`")?;
    check_id(&id, seen, user_metrics)?;
    for key in ["from", "since", "detail"] {
        if has(mapping, key) {
            return Err(format!("has `{key}`, which only a tally may have"));
        }
    }
    let (kind, pointer) =
        pointer(mapping)?.ok_or("needs a `value` or `minutes`")?;
    if kind == NumberKind::Percent {
        return Err("has `percent`, which only a tally may have".into());
    }
    Ok(NumberDef {
        label: text(mapping, "label")?.unwrap_or_else(|| id.replace('_', " ")),
        kind,
        origin: Some(NumberOrigin {
            source: origin.source.clone(),
            pointer,
        }),
        since: tally.since,
        is_detail: true,
        per: text(mapping, "per")?,
        detail: Vec::new(),
        id,
    })
}

/// Whether `key` is set to anything but null.
fn has(mapping: &Mapping, key: &str) -> bool {
    mapping.get(key).is_some_and(|value| !value.is_null())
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
fn title_words(id: &str) -> String {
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
            (
                "    - { id: a, from: sase }\n",
                "needs both `from` and `value`",
            ),
            (
                "    - { id: a, value: /a }\n",
                "needs both `from` and `value`",
            ),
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
            .contains("another tally"));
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

    /// `capacity` with this pointer line and detail list, after `commits`.
    fn capacity(extra: &str) -> String {
        format!(
            "    - {{ id: commits, from: sase, value: /commits }}
    - {{ id: capacity, from: beads, since: 2027-01-02, {extra} }}
"
        )
    }

    const QUEUED: &str = "{ id: agents_queued, label: queued, value: /queued }";
    const WAIT: &str = "{ id: queue_minutes, label: avg wait, minutes: /queue_minutes, per: agents_queued }";

    #[test]
    fn parses_a_percent_tally_with_its_details() {
        let config = with_numbers(&capacity(&format!(
            "percent: /percent, detail: [{QUEUED}, {WAIT}]"
        )));
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!(config.numbers.len(), 2, "details are not tallies");
        let capacity = &config.numbers[1];
        assert_eq!(capacity.kind, NumberKind::Percent);
        let [queued, wait] = &capacity.detail[..] else {
            panic!("two details: {:?}", capacity.detail);
        };
        assert_eq!(
            (queued.kind, wait.kind),
            (NumberKind::Count, NumberKind::Minutes)
        );
        assert_eq!(queued.label, "queued");
        assert_eq!(wait.per.as_deref(), Some("agents_queued"));
        for detail in [queued, wait] {
            assert_eq!(detail.since, capacity.since);
            assert_eq!(detail.origin.as_ref().unwrap().source, "beads");
        }
        let ids: Vec<_> = config.collected().map(|(n, _)| &n.id).collect();
        assert_eq!(
            ids,
            ["commits", "capacity", "agents_queued", "queue_minutes"]
        );
    }

    #[test]
    fn six_tallies_may_each_have_details() {
        let entries: String = (1..=6)
            .map(|n| {
                format!(
                    "    - {{ id: n{n}, from: sase, value: /n, detail: [{{ id: d{n}, value: /d }}] }}\n"
                )
            })
            .collect();
        let config = with_numbers(&entries);
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert_eq!(config.properties().count(), 12);
        assert_eq!(config.numbers[0].detail[0].label, "d1");
    }

    #[test]
    fn an_invalid_detail_makes_its_whole_entry_invalid() {
        for (extra, expected) in [
            ("percent: /p, value: /v".into(), "both `value` and `percent`"),
            ("minutes: /m".into(), "only a detail"),
            ("percent: p".into(), "not a JSON Pointer"),
            ("percent: /p, per: commits".into(), "only a detail"),
            ("percent: /p, detail: 3".into(), "not a list"),
            ("percent: /p, detail: [3]".into(), "must be a mapping"),
            (
                format!(
                    "percent: /p, detail: [{QUEUED}, {WAIT}, {{ id: c, value: /c }}]"
                ),
                "more than 2 details",
            ),
            (
                "percent: /p, detail: [{ id: a, percent: /a }]".into(),
                "only a tally",
            ),
            (
                "percent: /p, detail: [{ id: a, value: /a, minutes: /b }]"
                    .into(),
                "both `value` and `minutes`",
            ),
            ("percent: /p, detail: [{ id: a }]".into(), "needs a `value`"),
            ("percent: /p, detail: [{ value: /a }]".into(), "needs an `id`"),
            (
                "percent: /p, detail: [{ id: a, value: /a, from: sase }]".into(),
                "`from`, which only a tally",
            ),
            (
                format!("percent: /p, detail: [{{ id: a, value: /a, detail: [{QUEUED}] }}]"),
                "`detail`, which only a tally",
            ),
            (format!("percent: /p, detail: [{WAIT}]"), "`per` that is not"),
            (
                "percent: /p, detail: [{ id: a, value: /a, per: a }]".into(),
                "`per` that is not",
            ),
            (
                "percent: /p, detail: [{ id: a, value: /a, per: b }, { id: b, minutes: /b }]"
                    .into(),
                "`per` that is not",
            ),
            (
                "percent: /p, detail: [{ id: capacity, value: /a }]".into(),
                "another tally",
            ),
            (
                "percent: /p, detail: [{ id: commits, value: /a }]".into(),
                "another tally",
            ),
            (
                format!("percent: /p, detail: [{QUEUED}, {QUEUED}]"),
                "another tally",
            ),
            (
                "percent: /p, detail: [{ id: summary, value: /a }]".into(),
                "already has a meaning",
            ),
            (
                "percent: /p, detail: [{ id: worked, value: /a }]".into(),
                "built-in metric",
            ),
        ] {
            let config = with_numbers(&capacity(&extra));
            assert_eq!(config.problems.len(), 1, "{extra}");
            let problem = &config.problems[0];
            assert!(
                problem.message.contains(expected),
                "{extra}: {}",
                problem.message
            );
            assert_eq!(problem.id.as_deref(), Some("capacity"));
            assert_eq!(config.numbers.len(), 1, "{extra}");
        }
        assert!(only_problem(&format!(
            "    - {{ id: a, detail: [{QUEUED}] }}\n"
        ))
        .contains("no `from`"));
        let later = with_numbers(&format!(
            "{}    - {{ id: agents_queued }}\n",
            capacity(&format!("percent: /p, detail: [{QUEUED}]"))
        ));
        assert_eq!(later.numbers.len(), 2);
        assert!(later.problems[0].message.contains("another tally"));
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
