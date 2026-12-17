//! Pure reader and editor for catalog task tags on one Markdown task line.
//!
//! The module keeps byte spans so clients can preview and splice a line
//! without normalizing user-authored spacing or fields. It deliberately
//! does not own the catalog or project scheduling rules.

use std::ops::Range;

use super::{
    clock_tags::{self, DEPRECATED_OFF_TAGS},
    freshness::placement::is_run_extending_key,
    task_tags::{bob_owned_tag, TaskTagCatalog, TaskTagGroup},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TagOccurrence {
    /// Spelling without `#`, as it appears on the line.
    pub(crate) name: String,
    /// Byte span covering only the `#tag`, not trailing punctuation.
    pub(crate) span: Range<usize>,
    pub(crate) group: Option<TaskTagGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LineTags {
    /// Catalog tags outside protected Markdown ranges, in line order.
    pub(crate) present: Vec<TagOccurrence>,
    /// Catalog conflict members plus deprecated clock spellings.
    pub(crate) group_members: Vec<TagOccurrence>,
    /// Tags outside the catalog and Bob-owned vocabulary.
    pub(crate) foreign: Vec<TagOccurrence>,
    /// Tags owned by Bob's other writers (including deprecated spellings).
    pub(crate) bob_owned: Vec<TagOccurrence>,
    /// Hashtags inside code, links, embeds, or inline fields.
    pub(crate) protected_occurrences: Vec<TagOccurrence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HideOwner {
    Prj,
    DatedProject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TagEdit {
    Add(String),
    Remove(String),
}

impl TagEdit {
    pub(crate) fn add(name: impl Into<String>) -> Self {
        Self::Add(name.into())
    }

    pub(crate) fn remove(name: impl Into<String>) -> Self {
        Self::Remove(name.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
}

/// Read all live and protected hashtags on a task line.
pub(crate) fn read(line: &str, catalog: &TaskTagCatalog) -> LineTags {
    let line = without_cr(line);
    let protected = protected_mask(line);
    let mut result = LineTags::default();
    for (start, end, name) in hash_tags(line) {
        let occurrence = |group| TagOccurrence {
            name: name.clone(),
            span: start..end,
            group,
        };
        if protected[start] {
            result
                .protected_occurrences
                .push(occurrence(group_for_name(&name, catalog)));
            continue;
        }
        if start > 0
            && !line[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace)
        {
            continue;
        }
        if line
            .get(end..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|character| {
                !clock_tags::is_tag_right_boundary(character)
            })
        {
            continue;
        }
        if let Some(entry) = catalog.lookup(&name) {
            let item = occurrence(entry.group);
            if let Some(group) = entry.group {
                result.group_members.push(occurrence(Some(group)));
            }
            result.present.push(item);
        } else if is_deprecated_off(&name) {
            result
                .group_members
                .push(occurrence(Some(TaskTagGroup::Clock)));
            result.bob_owned.push(occurrence(Some(TaskTagGroup::Clock)));
        } else if bob_owned_tag(&name).is_some() {
            result.bob_owned.push(occurrence(None));
        } else {
            result.foreign.push(occurrence(None));
        }
    }
    result
}

/// Read whether project sync owns `#hide` on the task at a zero-based line
/// index. This delegates project parsing and schedule policy to `projects`.
pub(crate) fn hide_owner(
    note_text: &str,
    line_index: usize,
) -> Option<HideOwner> {
    super::projects::task_hide_owner(note_text, line_index)
}

/// Apply ordered edits while preserving bytes outside the changed tag spans
/// and insertion slot. The line may include a trailing CR but no line feed.
pub(crate) fn apply(
    line: &str,
    catalog: &TaskTagCatalog,
    edits: &[TagEdit],
) -> Result<String, Refusal> {
    let original = line.to_string();
    if !is_task_line(without_cr(line)) {
        return Err(refuse("unfamiliar_layout", "edit the line by hand"));
    }
    let before_signature = signature(without_cr(line));
    let mut current = line.to_string();
    for edit in edits {
        match edit {
            TagEdit::Add(name) => {
                current = add_one(&current, catalog, name)?;
            }
            TagEdit::Remove(name) => {
                current = remove_one(&current, catalog, name)?;
            }
        }
    }
    if signature(without_cr(&current)) != before_signature {
        return Err(refuse("unfamiliar_layout", "edit the line by hand"));
    }
    if edits.is_empty() {
        return Ok(original);
    }
    Ok(current)
}

fn add_one(
    line: &str,
    catalog: &TaskTagCatalog,
    name: &str,
) -> Result<String, Refusal> {
    let entry = catalog.lookup(name).ok_or_else(|| {
        if bob_owned_tag(name).is_some() {
            refuse("bob_owned_tag", "Bob owns this tag")
        } else {
            refuse("unknown_tag", "tag is not in the catalog")
        }
    })?;
    if bob_owned_tag(&entry.name).is_some() {
        return Err(refuse("bob_owned_tag", "Bob owns this tag"));
    }
    let line_body = without_cr(line);
    let tags = read(line_body, catalog);
    if let Some(group) = entry.group {
        let old = tags
            .group_members
            .iter()
            .filter(|tag| tag.group == Some(group))
            .cloned()
            .collect::<Vec<_>>();
        let target = old
            .iter()
            .filter(|tag| tag.name.eq_ignore_ascii_case(&entry.name))
            .count();
        if target == 1 && old.len() == 1 {
            return Ok(line.to_string());
        }
        if target == 1 {
            let mut next = line.to_string();
            for tag in old
                .iter()
                .filter(|tag| !tag.name.eq_ignore_ascii_case(&entry.name))
                .rev()
            {
                next = remove_span(&next, tag.span.clone());
            }
            return Ok(next);
        }
        if old.len() == 1 {
            return Ok(replace_span(line, old[0].span.clone(), &entry.tag));
        }
        if !old.is_empty() {
            let mut next = line.to_string();
            for tag in old.iter().rev() {
                next = remove_span(&next, tag.span.clone());
            }
            return insert_tag(&next, &entry.tag);
        }
    } else if tags
        .present
        .iter()
        .any(|tag| tag.name.eq_ignore_ascii_case(&entry.name))
    {
        return Ok(line.to_string());
    }
    insert_tag(line, &entry.tag)
}

fn remove_one(
    line: &str,
    catalog: &TaskTagCatalog,
    name: &str,
) -> Result<String, Refusal> {
    let entry = catalog.lookup(name);
    let bob_owned = bob_owned_tag(name);
    if entry.is_none() && bob_owned.is_none() && !is_deprecated_off(name) {
        return Err(refuse("unknown_tag", "tag is not in the catalog"));
    }
    if bob_owned.is_some() && !is_deprecated_off(name) {
        return Err(refuse("bob_owned_tag", "Bob owns this tag"));
    }

    let tags = read(without_cr(line), catalog);
    let target_group = entry
        .and_then(|tag| tag.group)
        .or_else(|| is_deprecated_off(name).then_some(TaskTagGroup::Clock));
    let is_off = name.eq_ignore_ascii_case("off") || is_deprecated_off(name);
    let occurrences = if is_off {
        tags.group_members
            .iter()
            .filter(|tag| tag.group == Some(TaskTagGroup::Clock))
            .cloned()
            .collect::<Vec<_>>()
    } else if let Some(group) = target_group {
        tags.group_members
            .iter()
            .filter(|tag| {
                tag.group == Some(group) && tag.name.eq_ignore_ascii_case(name)
            })
            .cloned()
            .collect::<Vec<_>>()
    } else {
        tags.present
            .iter()
            .filter(|tag| tag.name.eq_ignore_ascii_case(name))
            .cloned()
            .collect::<Vec<_>>()
    };
    if occurrences.is_empty() {
        let protected = tags.protected_occurrences.iter().any(|tag| {
            (is_off && tag.group == Some(TaskTagGroup::Clock))
                || tag.name.eq_ignore_ascii_case(name)
        });
        if protected {
            return Err(refuse(
                "protected_tag",
                "inside a link or field · edit the source",
            ));
        }
        return Ok(line.to_string());
    }
    let mut next = line.to_string();
    for tag in occurrences.iter().rev() {
        next = remove_span(&next, tag.span.clone());
    }
    Ok(next)
}

fn insert_tag(line: &str, tag: &str) -> Result<String, Refusal> {
    let body = without_cr(line);
    let at = insertion_slot(body)
        .ok_or_else(|| refuse("unfamiliar_layout", "edit the line by hand"))?;
    let mut out = String::with_capacity(line.len() + tag.len() + 1);
    out.push_str(&line[..at]);
    if at > 0 && !ends_whitespace(&line[..at]) {
        out.push(' ');
    }
    out.push_str(tag);
    if at < body.len() && !starts_whitespace(&line[at..]) {
        out.push(' ');
    }
    out.push_str(&line[at..]);
    Ok(out)
}

fn insertion_slot(line: &str) -> Option<usize> {
    let mut boundary = line.len();
    for (start, end) in inline_fields(line) {
        let field = &line[start..end];
        let key = field
            .trim_start_matches(['[', '('])
            .split_once("::")
            .map(|(key, _)| key.trim())
            .unwrap_or("");
        if is_run_extending_key(&key.to_ascii_lowercase()) {
            continue;
        }
        boundary = boundary.min(start);
    }
    for marker in [
        "⏫", "🔼", "🔽", "🔺", "🔻", "📅", "⏳", "🛫", "➕", "✅", "❌", "🔁",
        "🆔", "🏁",
    ] {
        if let Some(start) = token_marker(line, marker) {
            boundary = boundary.min(start);
        }
    }
    if let Some(start) = block_id_start(line) {
        boundary = boundary.min(start);
    }
    // Keep trailing whitespace on the original side of the inserted tag.
    let mut content_end = line.len();
    while content_end > 0 {
        let ch = line[..content_end].chars().next_back()?;
        if !ch.is_whitespace() {
            break;
        }
        content_end -= ch.len_utf8();
    }
    Some(boundary.min(content_end))
}

fn token_marker(line: &str, marker: &str) -> Option<usize> {
    line.match_indices(marker).find_map(|(start, _)| {
        line[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
            .then_some(start)
    })
}

fn block_id_start(line: &str) -> Option<usize> {
    let trimmed_end = line.trim_end_matches(char::is_whitespace);
    let start = trimmed_end.rfind('^')?;
    if start == 0 || !line[..start].chars().next_back()?.is_whitespace() {
        return None;
    }
    let id = &trimmed_end[start + 1..];
    (!id.is_empty()
        && id.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
        }))
    .then_some(start)
}

fn remove_span(line: &str, span: Range<usize>) -> String {
    let body = without_cr(line);
    let mut start = span.start;
    let mut end = span.end;
    if start > 0 && body.as_bytes()[start - 1] == b' ' {
        start -= 1;
    } else if end < body.len() && body.as_bytes()[end] == b' ' {
        end += 1;
    }
    let mut out = String::with_capacity(line.len() - (end - start));
    out.push_str(&line[..start]);
    out.push_str(&line[end..]);
    out
}

fn replace_span(line: &str, span: Range<usize>, replacement: &str) -> String {
    let mut out = String::with_capacity(line.len() + replacement.len());
    out.push_str(&line[..span.start]);
    out.push_str(replacement);
    out.push_str(&line[span.end..]);
    out
}

fn signature(line: &str) -> (String, bool, Vec<String>, Option<String>) {
    let checkbox = checkbox_prefix(line).unwrap_or_default().to_string();
    let has_task = read(line, TaskTagCatalog::builtin_ref())
        .bob_owned
        .iter()
        .any(|tag| tag.name.eq_ignore_ascii_case("task"));
    let fields = inline_fields(line)
        .into_iter()
        .map(|(start, end)| line[start..end].to_string())
        .collect();
    let id = block_id_start(line).map(|start| line[start..].trim().to_string());
    (checkbox, has_task, fields, id)
}

fn is_task_line(line: &str) -> bool {
    checkbox_prefix(line).is_some()
}

fn checkbox_prefix(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut index = 0;
    if bytes.first().is_some_and(u8::is_ascii_digit) {
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if !matches!(bytes.get(index), Some(b'.' | b')')) {
            return None;
        }
        index += 1;
    } else if matches!(bytes.first(), Some(b'-' | b'+' | b'*')) {
        index = 1;
    } else {
        return None;
    }
    if !bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    if bytes.get(index) != Some(&b'[') || bytes.get(index + 2) != Some(&b']') {
        return None;
    }
    let mark = bytes[index + 1];
    // Bob's checkbox vocabulary: Ready, Next, WIP, Blocked, done,
    // canceled, and the custom `!` mark. The leading `*` bullet is
    // already consumed above, so `* [*] …` stays a star bullet with a
    // Next mark.
    if !matches!(mark, b' ' | b'*' | b'/' | b'?' | b'x' | b'X' | b'-' | b'!') {
        return None;
    }
    index += 3;
    if !bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    Some(&line[..index])
}

fn without_cr(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

fn ends_whitespace(text: &str) -> bool {
    text.chars().next_back().is_some_and(char::is_whitespace)
}

fn starts_whitespace(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_whitespace)
}

fn group_for_name(
    name: &str,
    catalog: &TaskTagCatalog,
) -> Option<TaskTagGroup> {
    catalog
        .lookup(name)
        .and_then(|entry| entry.group)
        .or_else(|| is_deprecated_off(name).then_some(TaskTagGroup::Clock))
}

fn is_deprecated_off(name: &str) -> bool {
    DEPRECATED_OFF_TAGS
        .iter()
        .any(|tag| tag.trim_start_matches('#').eq_ignore_ascii_case(name))
}

fn hash_tags(line: &str) -> Vec<(usize, usize, String)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'#' {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        let name_start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || matches!(bytes[index], b'_' | b'-' | b'/'))
        {
            index += 1;
        }
        if index == name_start {
            continue;
        }
        out.push((start, index, line[name_start..index].to_string()));
    }
    out
}

fn inline_fields(line: &str) -> Vec<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if !matches!(bytes[index], b'[' | b'(') {
            index += 1;
            continue;
        }
        let close = if bytes[index] == b'[' { b']' } else { b')' };
        let Some(relative) =
            bytes[index + 1..].iter().position(|byte| *byte == close)
        else {
            index += 1;
            continue;
        };
        let end = index + 1 + relative + 1;
        let inner = &line[index + 1..end - 1];
        if inner.contains("::") {
            spans.push((index, end));
            index = end;
        } else {
            index += 1;
        }
    }
    spans
}

fn protected_mask(line: &str) -> Vec<bool> {
    let mut protected = vec![false; line.len()];
    for (start, end) in inline_fields(line) {
        mark(&mut protected, start, end);
    }
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let start = index;
            while index < bytes.len() && bytes[index] == b'`' {
                index += 1;
            }
            let width = index - start;
            if let Some(close) = find_ticks(bytes, index, width) {
                mark(&mut protected, start, close);
                index = close;
            }
            continue;
        }
        let embed = bytes[index..].starts_with(b"![[");
        if embed || bytes[index..].starts_with(b"[[") {
            let open = index + if embed { 3 } else { 2 };
            if let Some(relative) = line[open..].find("]]") {
                let end = open + relative + 2;
                mark(&mut protected, index, end);
                index = end;
                continue;
            }
        }
        if bytes[index] == b'['
            && let Some(close_text) = line[index + 1..].find(']')
        {
            let after = index + 1 + close_text + 1;
            if line[after..].starts_with('(')
                && let Some(close_url) = line[after + 1..].find(')')
            {
                let end = after + 1 + close_url + 1;
                mark(&mut protected, index, end);
                index = end;
                continue;
            }
        }
        index += 1;
    }
    protected
}

fn find_ticks(bytes: &[u8], mut index: usize, width: usize) -> Option<usize> {
    while index < bytes.len() {
        if bytes[index] != b'`' {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index] == b'`' {
            index += 1;
        }
        if index - start == width {
            return Some(index);
        }
    }
    None
}

fn mark(mask: &mut [bool], start: usize, end: usize) {
    if let Some(range) = mask.get_mut(start..end) {
        range.fill(true);
    }
}

fn refuse(code: &'static str, message: &'static str) -> Refusal {
    Refusal { code, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const GROUPS: [&str; 5] =
        ["read", "apply", "refuse", "hide_owner", "capture_parity"];

    fn builtin() -> &'static TaskTagCatalog {
        TaskTagCatalog::builtin_ref()
    }

    #[test]
    fn read_uses_whole_tokens_and_protects_markup_and_fields() {
        let line = "- [ ] #task Work #Hide #office #hide/sub `#off` [[#agent]] [link](url/#on) [note:: #agent]";
        let tags = read(line, builtin());
        assert_eq!(
            tags.present
                .iter()
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
            ["Hide"]
        );
        assert_eq!(
            tags.foreign
                .iter()
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
            ["office", "hide/sub"]
        );
        assert_eq!(
            tags.bob_owned
                .iter()
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
            ["task"]
        );
        assert_eq!(
            tags.protected_occurrences
                .iter()
                .map(|tag| tag.name.as_str())
                .collect::<Vec<_>>(),
            ["off", "agent", "on", "agent"]
        );
    }

    #[test]
    fn apply_inserts_after_stamps_and_before_task_suffix() {
        let line = "- [ ] #task Draft [fresh:: D] [created_at:: 2026-12-16T09:12] [created::2026-12-16] ^draft\r";
        assert_eq!(
            apply(line, builtin(), &[TagEdit::add("hide")]).unwrap(),
            "- [ ] #task Draft [fresh:: D] [created_at:: 2026-12-16T09:12] #hide [created::2026-12-16] ^draft\r"
        );
    }

    #[test]
    fn apply_swaps_group_member_in_place_and_removes_off_conflicts() {
        assert_eq!(
            apply(
                "- [ ] #task Draft #agent ^d",
                builtin(),
                &[TagEdit::add("agent_plan")]
            )
            .unwrap(),
            "- [ ] #task Draft #agent_plan ^d"
        );
        assert_eq!(
            apply(
                "- [ ] #task Draft #offclock #on ^d",
                builtin(),
                &[TagEdit::remove("off")]
            )
            .unwrap(),
            "- [ ] #task Draft ^d"
        );
    }

    #[test]
    fn apply_preserves_unrelated_spacing_and_refuses_protected_only_removal() {
        assert_eq!(
            apply(
                "- [ ] #task Draft  [created::D] ^d",
                builtin(),
                &[TagEdit::add("hide")]
            )
            .unwrap(),
            "- [ ] #task Draft  #hide [created::D] ^d"
        );
        let refusal = apply(
            "- [ ] #task Draft `#hide`",
            builtin(),
            &[TagEdit::remove("hide")],
        )
        .unwrap_err();
        assert_eq!(refusal.code, "protected_tag");
    }

    #[test]
    fn malformed_non_task_line_refuses() {
        assert_eq!(
            apply("#task prose", builtin(), &[TagEdit::add("hide")])
                .unwrap_err()
                .code,
            "unfamiliar_layout"
        );
    }

    fn vectors() -> Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/task_line_tags/vectors.json");
        let text = std::fs::read_to_string(path).expect("read tag vectors");
        let value: Value =
            serde_json::from_str(&text).expect("parse tag vectors");
        assert_eq!(value["schema_version"], 1);
        let groups = value["groups"].as_object().expect("groups object");
        for group in groups.keys() {
            assert!(
                GROUPS.contains(&group.as_str()),
                "unknown vector group {group}"
            );
        }
        for group in GROUPS {
            assert!(
                groups.get(group).is_some(),
                "missing vector group {group}"
            );
        }
        value
    }

    fn edits(value: &Value) -> Vec<TagEdit> {
        value["edits"]
            .as_array()
            .expect("edits array")
            .iter()
            .map(|edit| {
                if let Some(name) = edit["add"].as_str() {
                    TagEdit::add(name)
                } else if let Some(name) = edit["remove"].as_str() {
                    TagEdit::remove(name)
                } else {
                    panic!("unknown edit vector: {edit}")
                }
            })
            .collect()
    }

    fn names(tags: &[TagOccurrence]) -> Vec<&str> {
        tags.iter().map(|tag| tag.name.as_str()).collect()
    }

    #[test]
    fn shared_vectors_cover_read_apply_refuse_and_hide_ownership() {
        let fixture = vectors();
        for vector in fixture["groups"]["read"].as_array().unwrap() {
            let line = vector["input"]["line"].as_str().unwrap();
            let actual = read(line, builtin());
            let expected = &vector["expected"];
            for (key, actual_names) in [
                ("present", names(&actual.present)),
                ("group_members", names(&actual.group_members)),
                ("foreign", names(&actual.foreign)),
                ("bob_owned", names(&actual.bob_owned)),
                ("protected", names(&actual.protected_occurrences)),
            ] {
                if let Some(expected_names) = expected[key].as_array() {
                    let expected_names = expected_names
                        .iter()
                        .map(|name| name.as_str().unwrap())
                        .collect::<Vec<_>>();
                    assert_eq!(
                        actual_names, expected_names,
                        "{}: {key}",
                        vector["id"]
                    );
                }
            }
        }
        for vector in fixture["groups"]["apply"].as_array().unwrap() {
            let line = vector["input"]["line"].as_str().unwrap();
            let actual = apply(line, builtin(), &edits(&vector["input"]))
                .unwrap_or_else(|error| panic!("{}: {error:?}", vector["id"]));
            assert_eq!(actual, vector["expected"]["line"], "{}", vector["id"]);
        }
        for vector in fixture["groups"]["refuse"].as_array().unwrap() {
            let error = apply(
                vector["input"]["line"].as_str().unwrap(),
                builtin(),
                &edits(&vector["input"]),
            )
            .expect_err("refusal vector must refuse");
            assert_eq!(
                error.code,
                vector["expected"]["code"].as_str().unwrap(),
                "{}",
                vector["id"]
            );
        }
        for vector in fixture["groups"]["hide_owner"].as_array().unwrap() {
            let actual = hide_owner(
                vector["input"]["note"].as_str().unwrap(),
                vector["input"]["line_index"].as_u64().unwrap() as usize,
            );
            let expected = match vector["expected"]["owner"].as_str().unwrap() {
                "Prj" => Some(HideOwner::Prj),
                "DatedProject" => Some(HideOwner::DatedProject),
                other => panic!("unknown hide owner {other}"),
            };
            assert_eq!(actual, expected, "{}", vector["id"]);
        }
    }

    #[test]
    fn capture_parity_vectors_use_the_capture_line_writer() {
        let fixture = vectors();
        for vector in fixture["groups"]["capture_parity"].as_array().unwrap() {
            let input = &vector["input"];
            let created = input["created"].as_str().unwrap();
            let birth = input["birth"].as_str().unwrap();
            let birth =
                chrono::NaiveDateTime::parse_from_str(birth, "%Y-%m-%dT%H:%M")
                    .expect("pinned birth minute");
            let capture_line = |body: &str| {
                crate::native::capture::format_task_line(
                    body,
                    created,
                    Some(birth),
                    None,
                    None,
                )
            };
            let actual_capture = capture_line(input["body"].as_str().unwrap());
            assert_eq!(
                actual_capture,
                vector["expected"]["task_line"].as_str().unwrap(),
                "{}: capture output",
                vector["id"]
            );
            let base =
                capture_line(input["body_without_tags"].as_str().unwrap());
            let add = input["tags"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| TagEdit::add(name.as_str().unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(
                apply(&base, builtin(), &add).unwrap(),
                actual_capture,
                "{}: contract round trip",
                vector["id"]
            );
        }
    }
}
