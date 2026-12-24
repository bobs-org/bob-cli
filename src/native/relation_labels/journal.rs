//! Relation label preference journal: `.bob/relations/<host>.jsonl`
//! (`docs/task-relations.md` §16, RV3).
//!
//! Events (`v: 1`):
//!
//! ```json
//! {"v":1,"ts":"2026-10-24T09:41:07-04:00","host":"mac","kind":"relation_label.hide","key":"implements","name":"implements","via":"bob-mac-capture"}
//! {"v":1,"ts":"2026-10-24T09:42:00-04:00","host":"mac","kind":"relation_label.unhide","key":"implements","name":"implements","via":"bob-mac-capture"}
//! {"v":1,"ts":"2026-10-24T10:02:11-04:00","host":"apollo","kind":"relation_label.rename","from":"inspired by","to":"prompted by","from_name":"inspired by","to_name":"prompted by","via":"bob-cli"}
//! {"v":1,"ts":"2026-12-23T10:02:11-05:00","host":"athena","kind":"relation_label.describe","key":"builds on","name":"builds on","description":"It starts from the other task's result.","via":"bob-mac-capture"}
//! ```
//!
//! `rename --reverse` adds `"reversed":true` to its rename event.
//!
//! Reading and ordering are the theme rule, over the shared namespaced
//! module: read every `*.jsonl`, skip malformed lines with a bounded
//! warning, sort by `(ts instant, host, path, line)`, and last writer
//! wins per key. A rename moves the source key's explicit hidden state
//! unless the target already has some. The label's sentence folds
//! beside that state and never counts as state: see [`Prefs::rename`].
//! Bob is the only writer: appends happen under `bob_sync.lock` with a
//! 3 s wait, one `O_APPEND` write per event, and the directory is
//! created on first use.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset};
use serde_json::{json, Value};

use super::relation_label_key;
use crate::native::pref_journal::{self, StoredEvent};

const NAMESPACE: pref_journal::Namespace = pref_journal::RELATIONS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EventPayload {
    Hide {
        key: String,
        name: String,
    },
    Unhide {
        key: String,
        name: String,
    },
    Rename {
        from: String,
        to: String,
        from_name: String,
        to_name: String,
        /// Written only by `rename --reverse`: every link now points the
        /// other way, so the old sentence no longer fits.
        reversed: bool,
    },
    Describe {
        key: String,
        name: String,
        description: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JournalEvent {
    pub(crate) ts: DateTime<FixedOffset>,
    pub(crate) host: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) payload: EventPayload,
}

/// Folded preferences per key: explicit hidden state, the label's
/// sentence, and the stored display name, so a hidden or described key
/// with zero uses stays listable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Prefs {
    by_key: BTreeMap<String, KeyPref>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct KeyPref {
    /// `None` until the label is hidden or unhidden on purpose. A
    /// sentence alone never sets it.
    hidden: Option<bool>,
    description: Option<String>,
    name: String,
}

impl Prefs {
    pub(crate) fn hidden(&self, key: &str) -> bool {
        self.by_key
            .get(key)
            .is_some_and(|pref| pref.hidden == Some(true))
    }

    /// Every key the journal still says something about, with its stored
    /// display name.
    pub(crate) fn names(&self) -> impl Iterator<Item = (&String, &String)> {
        self.by_key.iter().map(|(key, pref)| (key, &pref.name))
    }

    /// The sentence written for `key`, exactly as stored.
    pub(crate) fn description(&self, key: &str) -> Option<&str> {
        self.by_key.get(key)?.description.as_deref()
    }

    /// Hidden or unhidden on purpose. Describing a label does not count,
    /// so it never blocks a rename from moving hidden state.
    pub(crate) fn has_explicit_state(&self, key: &str) -> bool {
        self.by_key
            .get(key)
            .is_some_and(|pref| pref.hidden.is_some())
    }

    fn slot(&mut self, key: &str, name: &str) -> &mut KeyPref {
        let slot = self.by_key.entry(key.to_string()).or_default();
        if !name.is_empty() {
            slot.name = name.to_string();
        }
        slot
    }

    /// Apply one rename.
    ///
    /// - Hidden state moves to `to` unless `to` already has explicit
    ///   state; then `from` keeps its own.
    /// - The sentence on `from` is always cleared. `to` receives it
    ///   unless `to` already has one or the rename was `reversed`, which
    ///   leaves the old sentence describing the wrong direction.
    /// - A rename onto the same key (spelling only, or a pure reversal)
    ///   keeps both and only updates the stored spelling.
    fn rename(&mut self, from: &str, to: &str, to_name: &str, reversed: bool) {
        if from == to {
            if let Some(slot) = self.by_key.get_mut(to)
                && !to_name.is_empty()
            {
                slot.name = to_name.to_string();
            }
            return;
        }
        let Some(source) = self.by_key.get_mut(from) else {
            return;
        };
        let source_name = source.name.clone();
        let sentence = source.description.take().filter(|_| !reversed);
        let state = source.hidden;

        let target = self.by_key.get(to);
        let target_has_state =
            target.is_some_and(|target| target.hidden.is_some());
        let moved_state = state.filter(|_| !target_has_state);
        let moved_sentence = sentence.filter(|_| {
            target.is_none_or(|target| target.description.is_none())
        });
        if moved_state.is_some() || moved_sentence.is_some() {
            let target = self.by_key.entry(to.to_string()).or_default();
            // A target with explicit state keeps its stored name.
            if !target_has_state && !to_name.is_empty() {
                target.name = to_name.to_string();
            } else if target.name.is_empty() {
                target.name = source_name;
            }
            if moved_state.is_some() {
                target.hidden = moved_state;
            }
            if moved_sentence.is_some() {
                target.description = moved_sentence;
            }
        }
        if let Some(source) = self.by_key.get_mut(from) {
            if moved_state.is_some() {
                source.hidden = None;
            }
            if source.hidden.is_none() && source.description.is_none() {
                self.by_key.remove(from);
            }
        }
    }
}

pub(crate) fn load_prefs(vault: &Path) -> io::Result<(Prefs, Vec<String>)> {
    let (events, warnings) = read_journal(vault)?;
    Ok((fold_events(&events), warnings))
}

pub(crate) fn host_label() -> String {
    pref_journal::host_label()
}

/// Tests locate the host file a write just appended.
pub(crate) fn host_journal_path(vault: &Path, host: &str) -> PathBuf {
    pref_journal::host_journal_path(vault, NAMESPACE, host)
}

pub(crate) fn event_timestamp() -> DateTime<FixedOffset> {
    pref_journal::event_timestamp()
}

pub(crate) fn serialize_event(
    ts: DateTime<FixedOffset>,
    host: &str,
    payload: &EventPayload,
    via: &str,
) -> String {
    let ts = ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let mut value = match payload {
        EventPayload::Hide { key, name } => json!({
            "v": 1,
            "ts": ts,
            "host": host,
            "kind": "relation_label.hide",
            "key": key,
            "name": name,
            "via": via,
        }),
        EventPayload::Unhide { key, name } => json!({
            "v": 1,
            "ts": ts,
            "host": host,
            "kind": "relation_label.unhide",
            "key": key,
            "name": name,
            "via": via,
        }),
        EventPayload::Rename {
            from,
            to,
            from_name,
            to_name,
            reversed: _,
        } => json!({
            "v": 1,
            "ts": ts,
            "host": host,
            "kind": "relation_label.rename",
            "from": from,
            "to": to,
            "from_name": from_name,
            "to_name": to_name,
            "via": via,
        }),
        EventPayload::Describe {
            key,
            name,
            description,
        } => json!({
            "v": 1,
            "ts": ts,
            "host": host,
            "kind": "relation_label.describe",
            "key": key,
            "name": name,
            "description": description,
            "via": via,
        }),
    };
    // Omitted when false, so an ordinary rename serializes as it always has.
    if matches!(payload, EventPayload::Rename { reversed: true, .. }) {
        value["reversed"] = json!(true);
    }
    let mut line =
        serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
    line.push('\n');
    line
}

/// Append one journal event with a single `O_APPEND` write. Creates
/// `.bob/relations/` on first use.
pub(crate) fn append_event_at(
    vault: &Path,
    host: &str,
    payload: &EventPayload,
    via: &str,
    ts: DateTime<FixedOffset>,
) -> io::Result<String> {
    let line = serialize_event(ts, host, payload, via);
    pref_journal::append_line(vault, NAMESPACE, host, &line)?;
    Ok(line)
}

pub(crate) fn read_journal(
    vault: &Path,
) -> io::Result<(Vec<JournalEvent>, Vec<String>)> {
    let (stored, warnings) = pref_journal::read_raw(vault, NAMESPACE)?;
    let mut events = Vec::new();
    let mut malformed = 0usize;
    let mut warnings = warnings;
    for event in &stored {
        let Some(payload) = parse_payload(event) else {
            malformed += 1;
            if malformed <= pref_journal::MAX_MALFORMED_WARNINGS {
                warnings.push(format!(
                    "skipping malformed relation journal line {}:{}",
                    event.path, event.line
                ));
            }
            continue;
        };
        events.push(JournalEvent {
            ts: event.ts,
            host: event.host.clone(),
            path: event.path.clone(),
            line: event.line,
            payload,
        });
    }
    if malformed > pref_journal::MAX_MALFORMED_WARNINGS {
        warnings.push(format!(
            "skipped {malformed} malformed relation journal lines"
        ));
    }
    Ok((events, warnings))
}

#[cfg(test)]
pub(crate) fn parse_event(
    line: &str,
    path: &str,
    line_number: u32,
) -> Option<JournalEvent> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let object = value.as_object()?;
    if object.get("v").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let ts = object
        .get("ts")
        .and_then(Value::as_str)
        .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())?;
    let host = object.get("host").and_then(Value::as_str)?.to_string();
    if host.is_empty() {
        return None;
    }
    let kind = object.get("kind").and_then(Value::as_str)?.to_string();
    let stored = StoredEvent {
        ts,
        host,
        path: path.to_string(),
        line: line_number,
        kind,
        value,
    };
    let payload = parse_payload(&stored)?;
    Some(JournalEvent {
        ts: stored.ts,
        host: stored.host.clone(),
        path: stored.path.clone(),
        line: stored.line,
        payload,
    })
}

fn parse_payload(event: &StoredEvent) -> Option<EventPayload> {
    let object = event.value.as_object()?;
    match event.kind.as_str() {
        "relation_label.hide" => Some(EventPayload::Hide {
            key: required_key(object, "key")?,
            name: pref_journal::optional_name(object, "name"),
        }),
        "relation_label.unhide" => Some(EventPayload::Unhide {
            key: required_key(object, "key")?,
            name: pref_journal::optional_name(object, "name"),
        }),
        "relation_label.rename" => Some(EventPayload::Rename {
            from: required_key(object, "from")?,
            to: required_key(object, "to")?,
            from_name: pref_journal::optional_name(object, "from_name"),
            to_name: pref_journal::optional_name(object, "to_name"),
            reversed: object
                .get("reversed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        // Any length is accepted: only the writer enforces the limit.
        "relation_label.describe" => Some(EventPayload::Describe {
            key: required_key(object, "key")?,
            name: pref_journal::optional_name(object, "name"),
            description: object
                .get("description")
                .and_then(Value::as_str)
                .filter(|description| !description.trim().is_empty())?
                .to_string(),
        }),
        _ => None,
    }
}

fn required_key(
    object: &serde_json::Map<String, Value>,
    field: &str,
) -> Option<String> {
    pref_journal::required_key(object, field, relation_label_key)
}

pub(crate) fn fold_events(events: &[JournalEvent]) -> Prefs {
    let mut ordered = events.iter().collect::<Vec<_>>();
    pref_journal::sort_by_writer_order(&mut ordered, |event| {
        (
            event.ts,
            event.host.as_str(),
            event.path.as_str(),
            event.line,
        )
    });

    let mut prefs = Prefs::default();
    for event in ordered {
        match &event.payload {
            EventPayload::Hide { key, name } => {
                prefs.slot(key, name).hidden = Some(true);
            }
            EventPayload::Unhide { key, name } => {
                prefs.slot(key, name).hidden = Some(false);
            }
            EventPayload::Describe {
                key,
                name,
                description,
            } => {
                prefs.slot(key, name).description = Some(description.clone());
            }
            EventPayload::Rename {
                from,
                to,
                from_name: _,
                to_name,
                reversed,
            } => prefs.rename(from, to, to_name, *reversed),
        }
    }
    prefs
}
