//! JSON of an agent note's contributions: the input of
//! `bob agents update --contributions-json` and the view in `agent_note`.

use serde_json::{json, Map, Value};

use super::{
    cli::parse_evidence_items,
    contributions::{
        header_text, Contribution, ContributionOutcome, Contributions,
        ContributionsInput,
    },
    note::{EvidenceItem, EvidenceLink},
    store::AgentsError,
};

/// What `--contributions-json` takes, for the messages about it.
const SHAPES: &str = "expected [{\"name\":\"…\",\"outcome\":\
     \"done|failed|stopped\", …}, …] or {\"agent_count\": N, \
     \"contributions\": […]}";

fn invalid(detail: &str) -> AgentsError {
    AgentsError::refused(
        "contributions_invalid",
        format!("contributions JSON {detail}; {SHAPES}"),
    )
}

/// Parse `--contributions-json`: a list with one entry per agent, or an
/// object with that list, the number of agents, or both. A list alone counts
/// its agents and the one of the note.
pub(crate) fn parse(
    text: &str,
    link_hosts: &[String],
) -> Result<ContributionsInput, AgentsError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| invalid(&format!("does not parse ({error})")))?;
    let (list, agent_count) = match &value {
        Value::Array(_) => (Some(&value), None),
        Value::Object(object) => (
            object.get("contributions").filter(|list| !list.is_null()),
            count(object, "agent_count").map_err(|detail| invalid(&detail))?,
        ),
        _ => return Err(invalid("must be an array or an object")),
    };
    let mut input = ContributionsInput::default();
    if let Some(list) = list {
        let Value::Array(items) = list else {
            return Err(invalid("contributions must be an array"));
        };
        let mut entries = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let label = format!("contribution {index}");
            entries.push(
                parse_entry(item, link_hosts, &label, &mut input.warnings)
                    .map_err(|detail| invalid(&format!("{label}: {detail}")))?,
            );
        }
        input.entries = Some(entries);
    }
    input.agent_count = match (agent_count, &input.entries) {
        (Some(count), _) => count,
        (None, Some(entries)) if entries.is_empty() => 0,
        (None, Some(entries)) => {
            u32::try_from(entries.len() + 1).unwrap_or(u32::MAX)
        }
        (None, None) => {
            return Err(invalid("has neither contributions nor agent_count"))
        }
    };
    Ok(input)
}

fn parse_entry(
    value: &Value,
    link_hosts: &[String],
    label: &str,
    warnings: &mut Vec<String>,
) -> Result<Contribution, String> {
    let Value::Object(object) = value else {
        return Err("must be an object".to_owned());
    };
    let text = |key: &str| match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} must be a string or null")),
    };
    let name = text("name")?
        .filter(|name| !header_text(name).is_empty())
        .ok_or("name must not be empty")?;
    let outcome = text("outcome")?
        .as_deref()
        .and_then(ContributionOutcome::parse)
        .ok_or("outcome must be done, failed, or stopped")?;
    let refs = match object.get("refs") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            let parsed = parse_evidence_items(
                items,
                link_hosts,
                &format!("{label}, ref"),
            )
            .map_err(|detail| format!("refs: {detail}"))?;
            warnings.extend(parsed.warnings);
            parsed
                .items
                .into_iter()
                .zip(parsed.links)
                .map(|(text, link)| EvidenceItem { text, link })
                .collect()
        }
        Some(_) => return Err("refs must be an array".to_owned()),
    };
    Ok(Contribution {
        name,
        model: text("model")?,
        outcome,
        duration: text("duration")?,
        tries: count(object, "tries")?.unwrap_or(1).max(1),
        summary: text("summary")?,
        refs,
        more_refs: count(object, "more_refs")?.unwrap_or(0),
    })
}

fn count(
    object: &Map<String, Value>,
    key: &str,
) -> Result<Option<u32>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|count| u32::try_from(count).ok())
            .map(Some)
            .ok_or_else(|| format!("{key} must be a whole number")),
    }
}

/// `contributions[]` of an `agent_note`, in the shape of the input.
pub(super) fn view(contributions: Option<&Contributions>) -> Value {
    contributions
        .map(Contributions::entries)
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "model": entry.model,
                "outcome": entry.outcome.as_str(),
                "duration": entry.duration,
                "tries": entry.tries,
                "summary": entry.summary,
                "refs": entry
                    .refs
                    .iter()
                    .map(|item| json!({
                        "text": item.text,
                        "link": item.link.as_ref().map(link_view),
                    }))
                    .collect::<Vec<_>>(),
                "more_refs": entry.more_refs,
            })
        })
        .collect()
}

fn link_view(link: &EvidenceLink) -> Value {
    json!({
        "status": link.status,
        "url": link.url,
        "label": link.label,
        "project": link.project,
    })
}
