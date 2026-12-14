//! The sole producer of the engine-neutral projected-Markdown contract.

use serde::Serialize;

use super::view::{
    Block, Chip, ChipKind, EditionField, EditionGroup, EditionRecord,
    EditionView, HeadingClass, Inline, KeyField, LinkTarget, ListKind,
    SnapshotHeading, SnapshotSection, SnapshotTask, SnapshotTaskStatus,
    SnapshotView, SpanClass,
};

#[derive(Serialize)]
struct ProjectedMetadata {
    title: String,
    #[serde(rename = "bob-snapshot")]
    bob_snapshot: bool,
    #[serde(rename = "bob-kicker")]
    bob_kicker: String,
    #[serde(rename = "bob-display-title")]
    bob_display_title: String,
    #[serde(rename = "bob-dek", skip_serializing_if = "Option::is_none")]
    bob_dek: Option<String>,
    #[serde(rename = "bob-meta")]
    bob_meta: Vec<String>,
    #[serde(rename = "bob-stats")]
    bob_stats: Vec<ProjectedStatusCount>,
    #[serde(rename = "bob-omitted", skip_serializing_if = "Option::is_none")]
    bob_omitted: Option<String>,
    #[serde(rename = "bob-snapshot-line")]
    bob_snapshot_line: String,
    #[serde(rename = "bob-footer")]
    bob_footer: String,
    #[serde(rename = "bob-glyph-table")]
    bob_glyph_table: String,
    #[serde(rename = "bob-return-links")]
    bob_return_links: bool,
    #[serde(rename = "bob-kind", skip_serializing_if = "Option::is_none")]
    bob_kind: Option<&'static str>,
    #[serde(rename = "bob-edition", skip_serializing_if = "Option::is_none")]
    bob_edition: Option<ProjectedEdition>,
}

#[derive(Serialize)]
struct ProjectedEdition {
    digest: String,
    members: usize,
    sources: Vec<ProjectedEditionSource>,
}

#[derive(Serialize)]
struct ProjectedEditionSource {
    route: String,
    sha256: String,
}

#[derive(Serialize)]
struct ProjectedStatusCount {
    status: &'static str,
    count: u64,
}

/// Serialize a complete view. Internal links are emitted only when their anchor is in
/// `view.anchors`, the final visible set; omitted targets are left as readable labels.
pub(crate) fn serialize_projected_markdown(
    view: &SnapshotView,
) -> Result<String, serde_yaml::Error> {
    let masthead = &view.masthead;
    let metadata = ProjectedMetadata {
        title: masthead.title.clone(),
        bob_snapshot: true,
        bob_kicker: render_inlines(view, &masthead.kicker),
        bob_display_title: render_inlines(view, &masthead.display_title),
        bob_dek: masthead
            .dek
            .as_ref()
            .map(|items| render_inlines(view, items)),
        bob_meta: masthead
            .meta
            .iter()
            .map(|items| render_inlines(view, items))
            .collect(),
        bob_stats: masthead
            .stats
            .iter()
            .map(|item| ProjectedStatusCount {
                status: item.status.as_str(),
                count: item.count,
            })
            .collect(),
        bob_omitted: masthead
            .omitted
            .as_ref()
            .map(|items| render_inlines(view, items)),
        bob_snapshot_line: render_inlines(view, &masthead.snapshot_line),
        bob_footer: render_inlines(view, &masthead.footer),
        bob_glyph_table: masthead.glyph_table.clone(),
        bob_return_links: masthead.return_links,
        bob_kind: view.edition.as_ref().map(|edition| edition.kind.as_str()),
        bob_edition: view.edition.as_ref().map(|edition| ProjectedEdition {
            digest: edition.digest.clone(),
            members: edition.members,
            sources: edition
                .sources
                .iter()
                .map(|source| ProjectedEditionSource {
                    route: source.route.clone(),
                    sha256: source.sha256.clone(),
                })
                .collect(),
        }),
    };
    let yaml = serde_yaml::to_string(&metadata)?;

    let mut output = String::with_capacity(yaml.len() + 512);
    output.push_str("---\n");
    output.push_str(&yaml);
    output.push_str("---\n\n");

    if let Some(edition) = &view.edition {
        output.push_str(&render_edition(view, edition));
        return Ok(output);
    }

    let preamble = render_blocks(view, &view.preamble, 0);
    if !preamble.is_empty() {
        output.push_str(&preamble);
        output.push_str("\n\n");
    }

    let mut sections = view.sections.iter().collect::<Vec<_>>();
    if let Some(closed) = &view.closed {
        sections.push(closed);
    }
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            output.push_str("\n\n");
        }
        output.push_str(&render_section(view, section));
    }
    if !sections.is_empty() {
        output.push('\n');
    }
    Ok(output)
}

fn render_section(view: &SnapshotView, section: &SnapshotSection) -> String {
    let mut output = render_heading(view, &section.heading);
    let body = render_blocks(view, &section.blocks, 0);
    if !body.is_empty() {
        output.push_str("\n\n");
        output.push_str(&body);
    }
    output
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum InlineFlowPart {
    Inlines(Vec<Inline>),
    Block(Block),
}

fn render_inline_flow(view: &SnapshotView, inlines: &[Inline]) -> String {
    split_inline_flow(inlines)
        .into_iter()
        .map(|part| match part {
            InlineFlowPart::Inlines(content) => render_inlines(view, &content),
            InlineFlowPart::Block(block) => render_block(view, &block, 0),
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn split_inline_flow(inlines: &[Inline]) -> Vec<InlineFlowPart> {
    let mut parts = Vec::new();
    for inline in inlines {
        match inline {
            Inline::EmbeddedBlock(block) => {
                parts.push(InlineFlowPart::Block(block.as_ref().clone()));
            }
            Inline::Emphasis(content) => push_wrapped_flow(
                &mut parts,
                split_inline_flow(content),
                Inline::Emphasis,
            ),
            Inline::Strong(content) => push_wrapped_flow(
                &mut parts,
                split_inline_flow(content),
                Inline::Strong,
            ),
            Inline::Strike(content) => push_wrapped_flow(
                &mut parts,
                split_inline_flow(content),
                Inline::Strike,
            ),
            Inline::Muted(content) => push_wrapped_flow(
                &mut parts,
                split_inline_flow(content),
                Inline::Muted,
            ),
            Inline::Link { label, target } => {
                let nested = split_inline_flow(label);
                push_wrapped_flow(&mut parts, nested, |label| Inline::Link {
                    label,
                    target: target.clone(),
                });
            }
            Inline::Chip(chip) => {
                let nested = split_inline_flow(&chip.content);
                push_wrapped_flow(&mut parts, nested, |content| {
                    Inline::Chip(Chip {
                        content,
                        kind: chip.kind,
                        target: chip.target.clone(),
                        crumbs: chip.crumbs.clone(),
                    })
                });
            }
            Inline::Span { class, content } => {
                let nested = split_inline_flow(content);
                push_wrapped_flow(&mut parts, nested, |content| Inline::Span {
                    class: *class,
                    content,
                });
            }
            leaf => push_flow_inline(&mut parts, leaf.clone()),
        }
    }
    parts
}

fn push_wrapped_flow(
    output: &mut Vec<InlineFlowPart>,
    nested: Vec<InlineFlowPart>,
    mut wrap: impl FnMut(Vec<Inline>) -> Inline,
) {
    for part in nested {
        match part {
            InlineFlowPart::Inlines(content) => {
                push_flow_inline(output, wrap(content));
            }
            block @ InlineFlowPart::Block(_) => output.push(block),
        }
    }
}

fn push_flow_inline(output: &mut Vec<InlineFlowPart>, inline: Inline) {
    if let Some(InlineFlowPart::Inlines(content)) = output.last_mut() {
        content.push(inline);
    } else {
        output.push(InlineFlowPart::Inlines(vec![inline]));
    }
}

fn plain_block_label(block: &Block) -> String {
    match block {
        Block::Embed { source, .. } => source.clone(),
        Block::Paragraph(content) | Block::EmptyState(content) => {
            plain_inlines(content)
        }
        Block::MissingImage { label } => plain_inlines(label),
        Block::Image { alt, .. } => alt.clone(),
        Block::Heading(heading) => plain_inlines(&heading.content),
        _ => String::new(),
    }
}

fn render_blocks(
    view: &SnapshotView,
    blocks: &[Block],
    indent: usize,
) -> String {
    blocks
        .iter()
        .map(|block| render_block(view, block, indent))
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn render_block(view: &SnapshotView, block: &Block, indent: usize) -> String {
    let rendered = match block {
        Block::Paragraph(content) => render_inline_flow(view, content),
        Block::Heading(heading) => render_heading(view, heading),
        Block::MicroHeading { anchor, content } => format!(
            "[{}]{{.bob-micro #{}}}",
            render_inlines(view, content),
            safe_anchor_id(&anchor.id)
        ),
        Block::List { kind, items } => render_list(view, *kind, items),
        Block::Code { language, text } => {
            render_code(language.as_deref(), text)
        }
        Block::Task(task) => render_task(view, task),
        Block::LabeledRow { label, items } => {
            let label = render_chip_label(view, label);
            let items = items
                .iter()
                .map(|item| render_inlines(view, item))
                .collect::<Vec<_>>()
                .join(" · ");
            format!("- {label} {items}")
        }
        Block::LogRow {
            label,
            date,
            content,
            older_count,
        } => {
            let mut line = format!("- {}", render_chip_label(view, label));
            if let Some(date) = date {
                line.push_str(" *");
                line.push_str(&render_inlines(view, date));
                line.push('*');
            }
            if !content.is_empty() {
                line.push_str(" — ");
                line.push_str(&render_inlines(view, content));
            }
            if let Some(count) = older_count {
                line.push_str(&format!(" [+{count} older]{{.muted}}"));
            }
            line
        }
        Block::Image {
            asset_id,
            alt,
            width_percent,
        } => render_image(view, asset_id, alt, *width_percent),
        Block::MissingImage { label } => {
            format!("[{}]{{.missing}}", render_inlines(view, label))
        }
        Block::Embed { source, blocks } => {
            render_div(view, "embed", &[("source", source.as_str())], blocks)
        }
        Block::LiveQuery { blocks } => {
            render_div(view, "livequery", &[], blocks)
        }
        Block::Callout {
            kind,
            title,
            blocks,
        } => {
            let mut content = Vec::new();
            if !title.is_empty() {
                content.push(render_div(
                    view,
                    "callout-title",
                    &[],
                    &[Block::Paragraph(title.clone())],
                ));
            }
            let body = render_blocks(view, blocks, 0);
            if !body.is_empty() {
                content.push(body);
            }
            render_div_content(
                "callout",
                &[("kind", kind.as_str())],
                &content.join("\n\n"),
            )
        }
        Block::Quote { blocks } => render_div(view, "quote", &[], blocks),
        Block::Compact { blocks } => render_div(view, "compact", &[], blocks),
        Block::EmptyState(content) => {
            format!("[{}]{{.muted}}", render_inlines(view, content))
        }
        Block::FootnoteDef { label, content } => {
            format!("[^{label}]: {}", render_inlines(view, content))
        }
    };
    indent_lines(&rendered, indent)
}

fn render_edition(view: &SnapshotView, edition: &EditionView) -> String {
    let mut parts = Vec::new();
    let intro = render_blocks(view, &edition.intro, 0);
    if !intro.is_empty() {
        parts.push(intro);
    }
    if edition.kind == super::view::EditionKind::Record {
        if !edition.key.is_empty() {
            parts.push(render_edition_key(view, &edition.key));
        }
        if let Some(record) = edition
            .record_index
            .and_then(|index| edition.records.get(index))
        {
            parts.push(render_record_edition_content(view, record));
        }
        return parts.join("\n\n");
    }

    if edition.contents {
        parts.push(render_edition_contents(view, edition));
    }
    if let Some(empty) = &edition.empty_groups {
        parts.push(render_div(
            view,
            "bob-contents-empty",
            &[],
            &[Block::Paragraph(vec![Inline::Text(empty.clone())])],
        ));
    }
    if !edition.key.is_empty() {
        parts.push(render_edition_key(view, &edition.key));
    }
    if edition.grouped {
        for record_index in &edition.root_records {
            if let Some(record) = edition.records.get(*record_index) {
                parts.push(render_edition_record(view, record, 2));
            }
        }
        for group in &edition.groups {
            parts.push(render_edition_group(view, edition, group));
        }
    } else {
        let mut prior_subgroup: Option<&str> = None;
        for record in &edition.records {
            if let Some(subgroup) = record.subgroup.as_deref()
                && prior_subgroup != Some(subgroup)
            {
                parts.push(format!(
                    "[{}]{{.bob-subgroup}}",
                    escape_text(subgroup)
                ));
                prior_subgroup = Some(subgroup);
            }
            parts.push(render_edition_record(view, record, 2));
        }
    }
    parts.join("\n\n")
}

fn render_edition_contents(
    view: &SnapshotView,
    edition: &EditionView,
) -> String {
    let mut items = Vec::new();
    if edition.grouped {
        items.extend(edition.root_records.iter().filter_map(|record_index| {
            edition.records.get(*record_index).map(|record| {
                edition_contents_item(
                    &numbered_heading_text(
                        record.section_number.as_deref(),
                        &record.title,
                    ),
                    &record.anchor,
                    Vec::new(),
                )
            })
        }));
        for group in &edition.groups {
            items.push(edition_contents_group(group, edition));
        }
    } else {
        for record in &edition.records {
            items.push(edition_contents_item(
                &numbered_heading_text(
                    record.section_number.as_deref(),
                    &record.title,
                ),
                &record.anchor,
                Vec::new(),
            ));
        }
    }
    let list = render_blocks(
        view,
        &[Block::List {
            kind: ListKind::Unordered,
            items,
        }],
        0,
    );
    let mut body = String::new();
    if let Some(rule) = edition.contents_rule.as_deref()
        && !rule.trim().is_empty()
    {
        body.push_str(&render_block(
            view,
            &Block::Paragraph(vec![Inline::Span {
                class: SpanClass::ContentsRule,
                content: vec![Inline::Text(rule.to_string())],
            }]),
            0,
        ));
        body.push_str("\n\n");
    }
    body.push_str(&list);
    render_div_content("bob-contents", &[], &body)
}

fn render_edition_key(view: &SnapshotView, key: &[KeyField]) -> String {
    let mut fields = Vec::new();
    for field in key {
        let rows = field
            .rows
            .iter()
            .map(|row| {
                Block::Paragraph(vec![
                    Inline::Chip(Chip {
                        content: vec![Inline::Text(row.label.clone())],
                        kind: ChipKind::Normal,
                        target: None,
                        crumbs: row.crumbs.clone(),
                    }),
                    Inline::Text(format!(" {}", row.description)),
                ])
            })
            .collect::<Vec<_>>();
        let body = render_blocks(view, &rows, 0);
        fields.push(render_div_content(
            "bob-key-field",
            &[
                ("label", field.label.as_str()),
                ("rule", field.rule.as_deref().unwrap_or_default()),
            ],
            &body,
        ));
    }
    render_div_content("bob-key", &[], &fields.join("\n\n"))
}

/// Combine an optional page-local token with a raw title or group label.
/// The result is fed through `Inline::Text` once; `escape_text` handles
/// punctuation. Do not pre-escape with `escape_leading_section_number`.
fn numbered_heading_text(number: Option<&str>, title: &str) -> String {
    match number {
        Some(number) if !number.is_empty() => format!("{number} {title}"),
        _ => title.to_owned(),
    }
}

fn edition_contents_item(
    label: &str,
    anchor: &super::view::SnapshotAnchor,
    children: Vec<Block>,
) -> super::view::ListItem {
    super::view::ListItem {
        content: vec![Inline::Link {
            label: vec![Inline::Text(label.to_string())],
            target: LinkTarget::Internal(anchor.identity.clone()),
        }],
        children,
        source: None,
    }
}

fn render_edition_group_heading(
    view: &SnapshotView,
    group: &EditionGroup,
) -> String {
    let level = (1 + group.depth).clamp(1, 4);
    let heading =
        numbered_heading_text(group.section_number.as_deref(), &group.label);
    format!(
        "{} {} {{#{} .bob-group depth=\"{}\" kicker=\"{}\"}}",
        "#".repeat(level),
        render_inlines(view, &[Inline::Text(heading)]),
        safe_anchor_id(&group.anchor.id),
        group.depth,
        escape_attribute(&group.kicker)
    )
}

fn render_edition_record(
    view: &SnapshotView,
    record: &EditionRecord,
    level: usize,
) -> String {
    let mut parts = Vec::new();
    let row_class = if record.row { " .bob-row" } else { "" };
    let heading =
        numbered_heading_text(record.section_number.as_deref(), &record.title);
    parts.push(format!(
        "{} {} {{#{} .bob-record{row_class}}}",
        "#".repeat(level.clamp(1, 5)),
        render_inlines(view, &[Inline::Text(heading)]),
        safe_anchor_id(&record.anchor.id)
    ));
    if !record.meta.is_empty() {
        parts.push(render_div(
            view,
            "bob-record-meta",
            &[],
            &[Block::Paragraph(record.meta.clone())],
        ));
    }
    for field in &record.fields {
        parts.push(render_edition_field(view, field));
    }
    if !record.body.is_empty() {
        parts.push(render_div(view, "bob-record-body", &[], &record.body));
    }
    parts.join("\n\n")
}

fn render_edition_group(
    view: &SnapshotView,
    edition: &EditionView,
    group: &EditionGroup,
) -> String {
    let mut parts = vec![render_edition_group_heading(view, group)];
    if let Some(description) = group.description.as_deref()
        && !description.trim().is_empty()
    {
        parts.push(render_block(
            view,
            &Block::Paragraph(vec![Inline::Span {
                class: SpanClass::Lede,
                content: vec![Inline::Text(description.to_string())],
            }]),
            0,
        ));
    }
    let record_level = (2 + group.depth).clamp(2, 5);
    let mut prior_subgroup: Option<&str> = None;
    for record_index in &group.records {
        let Some(record) = edition.records.get(*record_index) else {
            continue;
        };
        if let Some(subgroup) = record.subgroup.as_deref()
            && prior_subgroup != Some(subgroup)
        {
            parts.push(format!("[{}]{{.bob-subgroup}}", escape_text(subgroup)));
            prior_subgroup = Some(subgroup);
        }
        parts.push(render_edition_record(view, record, record_level));
    }
    for child in &group.children {
        parts.push(render_edition_group(view, edition, child));
    }
    parts.join("\n\n")
}

fn edition_contents_group(
    group: &EditionGroup,
    edition: &EditionView,
) -> super::view::ListItem {
    let mut children = Vec::new();
    if let Some(lede) = group.description.as_deref()
        && !lede.trim().is_empty()
    {
        children.push(Block::Paragraph(vec![Inline::Span {
            class: SpanClass::ContentsLede,
            content: vec![Inline::Text(lede.to_string())],
        }]));
    }
    let record_items = group
        .records
        .iter()
        .filter_map(|record_index| edition.records.get(*record_index))
        .map(|record| {
            edition_contents_item(
                &numbered_heading_text(
                    record.section_number.as_deref(),
                    &record.title,
                ),
                &record.anchor,
                Vec::new(),
            )
        })
        .collect::<Vec<_>>();
    if !record_items.is_empty() {
        children.push(Block::List {
            kind: ListKind::Unordered,
            items: record_items,
        });
    }
    let child_items = group
        .children
        .iter()
        .map(|child| edition_contents_group(child, edition))
        .collect::<Vec<_>>();
    if !child_items.is_empty() {
        children.push(Block::List {
            kind: ListKind::Unordered,
            items: child_items,
        });
    }
    edition_contents_item(
        &numbered_heading_text(group.section_number.as_deref(), &group.label),
        &group.anchor,
        children,
    )
}

fn render_record_edition_content(
    view: &SnapshotView,
    record: &EditionRecord,
) -> String {
    let mut parts =
        vec![format!("[]{{#{}}}", safe_anchor_id(&record.anchor.id))];
    parts.extend(
        record
            .fields
            .iter()
            .map(|field| render_edition_field(view, field)),
    );
    if !record.body.is_empty() {
        parts.push(render_div(view, "bob-record-body", &[], &record.body));
    }
    parts.join("\n\n")
}

fn render_edition_field(view: &SnapshotView, field: &EditionField) -> String {
    let classes = if field.missing {
        ".bob-field .bob-field-missing"
    } else {
        ".bob-field"
    };
    let content =
        render_blocks(view, &[Block::Paragraph(field.content.clone())], 0);
    let fence = ":".repeat(dynamic_fence_len(&content, ':'));
    format!(
        "{fence} {{{classes} label=\"{}\"}}\n{content}\n{fence}",
        escape_attribute(&field.label)
    )
}

fn render_heading(view: &SnapshotView, heading: &SnapshotHeading) -> String {
    let anchor = safe_anchor_id(&heading.anchor.id);
    let mut attributes = format!("#{}", anchor);
    match heading.class {
        HeadingClass::Normal => {}
        HeadingClass::Lane => attributes.push_str(" .lane"),
        HeadingClass::Appendix => attributes.push_str(" .appendix"),
    }
    format!(
        "{} {} {{{attributes}}}",
        heading.level.marker(),
        render_inlines(view, &heading.content)
    )
}

fn render_task(view: &SnapshotView, task: &SnapshotTask) -> String {
    let mut line =
        format!("- []{{.st .st-{}}}", task_status_class(task.status));
    if let Some(anchor) = &task.anchor {
        line.push_str(&format!(" []{{#{}}}", safe_anchor_id(&anchor.id)));
    }
    let flow = split_inline_flow(&task.content);
    let mut continuation = Vec::new();
    for (index, part) in flow.into_iter().enumerate() {
        match part {
            InlineFlowPart::Inlines(content) if index == 0 => {
                let content = render_inlines(view, &content);
                if !content.is_empty() {
                    line.push(' ');
                    line.push_str(&content);
                }
            }
            InlineFlowPart::Inlines(content) => {
                let content = render_inlines(view, &content);
                if !content.is_empty() {
                    continuation.push(content);
                }
            }
            InlineFlowPart::Block(block) => {
                continuation.push(render_block(view, &block, 0));
            }
        }
    }
    for chip in &task.chips {
        line.push(' ');
        line.push_str(&render_chip(view, chip));
    }
    if !task.children.is_empty() {
        continuation.push(render_blocks(view, &task.children, 0));
    }
    if !continuation.is_empty() {
        let continued = continuation
            .into_iter()
            .map(|part| indent_lines(&part, 2))
            .collect::<Vec<_>>()
            .join("\n\n");
        line.push('\n');
        line.push_str(&continued);
    }
    line
}

fn task_status_class(status: SnapshotTaskStatus) -> &'static str {
    match status {
        SnapshotTaskStatus::Scheduled => SnapshotTaskStatus::Blocked.as_str(),
        other => other.as_str(),
    }
}

fn render_list(
    view: &SnapshotView,
    kind: ListKind,
    items: &[super::view::ListItem],
) -> String {
    let mut output = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let marker = match kind {
            ListKind::Unordered => "- ".to_string(),
            ListKind::Ordered { start } => {
                format!("{}. ", start + index as u64)
            }
        };
        let mut line = marker.clone();
        let mut continuation = Vec::new();
        for (part_index, part) in
            split_inline_flow(&item.content).into_iter().enumerate()
        {
            match part {
                InlineFlowPart::Inlines(content) if part_index == 0 => {
                    line.push_str(&render_inlines(view, &content));
                }
                InlineFlowPart::Inlines(content) => {
                    continuation.push(render_inlines(view, &content));
                }
                InlineFlowPart::Block(block) => {
                    continuation.push(render_block(view, &block, 0));
                }
            }
        }
        if !item.children.is_empty() {
            continuation.push(render_blocks(view, &item.children, 0));
        }
        if !continuation.is_empty() {
            let continued = continuation
                .into_iter()
                .filter(|part| !part.is_empty())
                .map(|part| indent_lines(&part, marker.len()))
                .collect::<Vec<_>>()
                .join("\n\n");
            if !continued.is_empty() {
                line.push('\n');
                line.push_str(&continued);
            }
        }
        output.push(line);
    }
    output.join("\n")
}

fn render_chip_label(view: &SnapshotView, label: &[Inline]) -> String {
    format!("[{}]{{.label}}", render_inlines(view, label))
}

fn render_chip(view: &SnapshotView, chip: &Chip) -> String {
    let content = render_inlines(view, &chip.content);
    let crumb = if chip.crumbs.is_empty() {
        String::new()
    } else {
        let trail = chip
            .crumbs
            .iter()
            .map(|label| escape_text(label))
            .collect::<Vec<_>>()
            .join(" › ");
        format!("[{trail} › ]{{.bob-crumb}}")
    };
    let classes = match chip.kind {
        ChipKind::Normal => ".chip",
        ChipKind::Accent => ".chip .chip-accent",
    };
    if let Some(target) = &chip.target
        && let Some(destination) = render_target(view, target)
    {
        return format!("[{crumb}{content}]({destination}){{{classes}}}");
    }
    format!("[{crumb}{content}]{{{classes}}}")
}

fn render_image(
    view: &SnapshotView,
    asset_id: &str,
    alt: &str,
    width_percent: Option<u8>,
) -> String {
    let Some(asset) = view.assets.iter().find(|asset| asset.id == asset_id)
    else {
        return format!(
            "[Image not printable · {}]{{.missing}}",
            escape_text(asset_id)
        );
    };
    if asset.media_kind == super::view::AssetMediaKind::Missing {
        return format!(
            "[Missing image · {}]{{.missing}}",
            escape_text(
                asset.missing_label.as_deref().unwrap_or("unknown image")
            )
        );
    }
    let path = asset.relative_path.to_string_lossy().replace('\\', "/");
    let destination = escape_destination(&path);
    let width = width_percent
        .or(asset.width_percent)
        .filter(|width| *width > 0);
    let width = width.map(|width| format!("{{width={}%}}", width.min(100)));
    format!(
        "![{}](<{destination}>){}",
        escape_text(alt),
        width.unwrap_or_default()
    )
}

fn render_div(
    view: &SnapshotView,
    class: &str,
    attributes: &[(&str, &str)],
    blocks: &[Block],
) -> String {
    let body = render_blocks(view, blocks, 0);
    render_div_content(class, attributes, &body)
}

fn render_div_content(
    class: &str,
    attributes: &[(&str, &str)],
    body: &str,
) -> String {
    let mut classes = format!(".{}", safe_class(class));
    for (name, value) in attributes {
        classes.push_str(&format!(" {name}=\"{}\"", escape_attribute(value)));
    }
    let fence = ":".repeat(dynamic_fence_len(body, ':'));
    if body.is_empty() {
        format!("{fence} {{{classes}}}\n{fence}")
    } else {
        format!("{fence} {{{classes}}}\n{body}\n{fence}")
    }
}

fn render_code(language: Option<&str>, code: &str) -> String {
    let fence = "`".repeat(dynamic_fence_len(code, '`'));
    let language = language
        .filter(|language| !language.is_empty())
        .map(|language| format!(" {}", safe_info_string(language)))
        .unwrap_or_default();
    let mut output = format!("{fence}{language}\n{code}");
    if !code.ends_with('\n') {
        output.push('\n');
    }
    output.push_str(&fence);
    output
}

fn dynamic_fence_len(content: &str, fence_char: char) -> usize {
    let longest = content
        .lines()
        .map(|line| {
            line.chars()
                .take_while(|character| *character == fence_char)
                .count()
        })
        .max()
        .unwrap_or_default();
    longest.saturating_add(1).max(3)
}

fn safe_info_string(language: &str) -> String {
    language
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric()
                || matches!(character, '_' | '-' | '+' | '.')
        })
        .collect()
}

fn safe_class(class: &str) -> String {
    let class = class
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
        })
        .collect::<String>();
    if class.is_empty() {
        "missing".to_string()
    } else {
        class
    }
}

fn safe_anchor_id(id: &str) -> String {
    let mut result = String::with_capacity(id.len());
    for character in id.chars() {
        if character.is_ascii_alphanumeric()
            || matches!(character, '-' | '_' | '.' | ':')
        {
            result.push(character);
        } else {
            result.push('-');
        }
    }
    if result
        .as_bytes()
        .first()
        .is_none_or(|first| !first.is_ascii_alphanumeric())
    {
        result.insert_str(0, "id-");
    }
    result
}

fn render_inlines(view: &SnapshotView, inlines: &[Inline]) -> String {
    let mut output = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => output.push_str(&escape_text(text)),
            Inline::Anchor(anchor) => output
                .push_str(&format!("[]{{#{}}}", safe_anchor_id(&anchor.id))),
            Inline::Link { label, target } => {
                let label = render_inlines(view, label);
                if let Some(destination) = render_target(view, target) {
                    output.push_str(&format!("[{label}]({destination})"));
                } else {
                    output.push_str(&label);
                }
            }
            Inline::Emphasis(content) => {
                output.push('*');
                output.push_str(&render_inlines(view, content));
                output.push('*');
            }
            Inline::Strong(content) => {
                output.push_str("**");
                output.push_str(&render_inlines(view, content));
                output.push_str("**");
            }
            Inline::Strike(content) => {
                output.push_str(&render_strike(view, content))
            }
            Inline::Code(code) => output.push_str(&render_code_span(code)),
            Inline::Image {
                asset_id,
                alt,
                width_percent,
            } => output.push_str(&render_image(
                view,
                asset_id,
                alt,
                *width_percent,
            )),
            Inline::EmbeddedBlock(block) => {
                output.push_str(&plain_block_label(block));
            }
            Inline::Chip(chip) => output.push_str(&render_chip(view, chip)),
            Inline::Span { class, content } => {
                output.push('[');
                output.push_str(&render_inlines(view, content));
                output.push_str(&format!("]{{.{}}}", class.as_str()));
            }
            Inline::Muted(content) => {
                output.push('[');
                output.push_str(&render_inlines(view, content));
                output.push_str("]{.muted}");
            }
            Inline::FootnoteRef { label } => {
                output.push_str(&format!("[^{label}]"));
            }
            Inline::FootnoteInline { content } => {
                output.push_str("^[");
                output.push_str(&render_inlines(view, content));
                output.push(']');
            }
            Inline::Break => {
                output.push('\\');
                output.push('\n');
            }
        }
    }
    output
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum StrikePiece {
    Text {
        wrappers: Vec<InlineWrapper>,
        content: Inline,
    },
    Whitespace {
        wrappers: Vec<InlineWrapper>,
        text: String,
    },
    Link {
        label: Vec<Inline>,
        target: LinkTarget,
    },
    LinkChip(Chip),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InlineWrapper {
    Emphasis,
    Strong,
    Muted,
}

fn render_strike(view: &SnapshotView, content: &[Inline]) -> String {
    let mut pieces = Vec::new();
    collect_strike_pieces(content, &[], &mut pieces);

    let mut output = String::new();
    let mut current_wrappers: Option<Vec<InlineWrapper>> = None;
    let mut current_content = Vec::new();
    let mut current_strike = String::new();
    let mut run_has_text = false;

    for (index, piece) in pieces.iter().cloned().enumerate() {
        match piece {
            StrikePiece::Whitespace { wrappers, text } => {
                let next = pieces[index + 1..].iter().find(|piece| {
                    !matches!(piece, StrikePiece::Whitespace { .. })
                });
                let boundary_after = next.is_none_or(|piece| {
                    matches!(
                        piece,
                        StrikePiece::Link { .. } | StrikePiece::LinkChip(_)
                    )
                });
                if !run_has_text || boundary_after {
                    flush_strike_text_group(
                        view,
                        &mut current_strike,
                        &mut current_wrappers,
                        &mut current_content,
                    );
                    flush_strike_run(&mut output, &mut current_strike);
                    output.push_str(&text);
                    if boundary_after {
                        run_has_text = false;
                    }
                } else {
                    if current_wrappers
                        .as_ref()
                        .is_some_and(|current| *current != wrappers)
                    {
                        current_strike.push_str(&render_strike_text_group(
                            view,
                            current_wrappers
                                .take()
                                .as_deref()
                                .unwrap_or_default(),
                            &current_content,
                        ));
                        current_content.clear();
                    }
                    if current_wrappers.is_none() {
                        current_wrappers = Some(wrappers);
                    }
                    current_content.push(Inline::Text(text));
                }
            }
            StrikePiece::Text { wrappers, content } => {
                if current_wrappers
                    .as_ref()
                    .is_some_and(|current| *current != wrappers)
                {
                    current_strike.push_str(&render_strike_text_group(
                        view,
                        current_wrappers.take().as_deref().unwrap_or_default(),
                        &current_content,
                    ));
                    current_content.clear();
                }
                if current_wrappers.is_none() {
                    current_wrappers = Some(wrappers);
                }
                current_content.push(content);
                run_has_text = true;
            }
            StrikePiece::Link { label, target } => {
                flush_strike_text_group(
                    view,
                    &mut current_strike,
                    &mut current_wrappers,
                    &mut current_content,
                );
                flush_strike_run(&mut output, &mut current_strike);
                let label = render_inlines(view, &label);
                if let Some(destination) = render_target(view, &target) {
                    output.push_str(&format!("[{label}]({destination})"));
                } else {
                    output.push_str(&label);
                }
                run_has_text = false;
            }
            StrikePiece::LinkChip(chip) => {
                flush_strike_text_group(
                    view,
                    &mut current_strike,
                    &mut current_wrappers,
                    &mut current_content,
                );
                flush_strike_run(&mut output, &mut current_strike);
                output.push_str(&render_chip(view, &chip));
                run_has_text = false;
            }
        }
    }
    flush_strike_text_group(
        view,
        &mut current_strike,
        &mut current_wrappers,
        &mut current_content,
    );
    flush_strike_run(&mut output, &mut current_strike);
    output
}

fn flush_strike_text_group(
    view: &SnapshotView,
    current_strike: &mut String,
    current_wrappers: &mut Option<Vec<InlineWrapper>>,
    current_content: &mut Vec<Inline>,
) {
    if current_content.is_empty() {
        *current_wrappers = None;
        return;
    }
    current_strike.push_str(&render_strike_text_group(
        view,
        current_wrappers.take().as_deref().unwrap_or_default(),
        current_content,
    ));
    current_content.clear();
}

fn render_strike_text_group(
    view: &SnapshotView,
    wrappers: &[InlineWrapper],
    content: &[Inline],
) -> String {
    let mut rendered = render_inlines(view, content);
    for wrapper in wrappers.iter().rev() {
        rendered = match wrapper {
            InlineWrapper::Emphasis => format!("*{rendered}*"),
            InlineWrapper::Strong => format!("**{rendered}**"),
            InlineWrapper::Muted => format!("[{rendered}]{{.muted}}"),
        };
    }
    rendered
}

fn flush_strike_run(output: &mut String, current_strike: &mut String) {
    if !current_strike.is_empty() {
        output.push_str("~~");
        output.push_str(current_strike);
        output.push_str("~~");
        current_strike.clear();
    }
}

fn collect_strike_pieces(
    inlines: &[Inline],
    wrappers: &[InlineWrapper],
    output: &mut Vec<StrikePiece>,
) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                let leading = text.len() - text.trim_start().len();
                let trailing_end = text.trim_end().len();
                if leading == text.len() {
                    output.push(StrikePiece::Whitespace {
                        wrappers: wrappers
                            .get(..wrappers.len().saturating_sub(1))
                            .unwrap_or_default()
                            .to_vec(),
                        text: text.clone(),
                    });
                } else {
                    if leading > 0 {
                        output.push(StrikePiece::Whitespace {
                            wrappers: wrappers
                                .get(..wrappers.len().saturating_sub(1))
                                .unwrap_or_default()
                                .to_vec(),
                            text: text[..leading].to_string(),
                        });
                    }
                    if trailing_end > leading {
                        output.push(StrikePiece::Text {
                            wrappers: wrappers.to_vec(),
                            content: Inline::Text(
                                text[leading..trailing_end].to_string(),
                            ),
                        });
                    }
                    if trailing_end < text.len() {
                        output.push(StrikePiece::Whitespace {
                            wrappers: wrappers
                                .get(..wrappers.len().saturating_sub(1))
                                .unwrap_or_default()
                                .to_vec(),
                            text: text[trailing_end..].to_string(),
                        });
                    }
                }
            }
            Inline::Link { label, target } => output.push(StrikePiece::Link {
                label: label.clone(),
                target: target.clone(),
            }),
            Inline::Chip(chip) if chip.target.is_some() => {
                output.push(StrikePiece::LinkChip(chip.clone()))
            }
            Inline::Emphasis(content) => collect_with_wrapper(
                content,
                wrappers,
                InlineWrapper::Emphasis,
                output,
            ),
            Inline::Strong(content) => collect_with_wrapper(
                content,
                wrappers,
                InlineWrapper::Strong,
                output,
            ),
            Inline::Muted(content) => collect_with_wrapper(
                content,
                wrappers,
                InlineWrapper::Muted,
                output,
            ),
            Inline::Strike(content) => {
                collect_strike_pieces(content, wrappers, output)
            }
            content => output.push(StrikePiece::Text {
                wrappers: wrappers.to_vec(),
                content: content.clone(),
            }),
        }
    }
}

fn collect_with_wrapper(
    content: &[Inline],
    wrappers: &[InlineWrapper],
    wrapper: InlineWrapper,
    output: &mut Vec<StrikePiece>,
) {
    let mut nested = wrappers.to_vec();
    nested.push(wrapper);
    collect_strike_pieces(content, &nested, output);
}

fn render_code_span(code: &str) -> String {
    let longest = code
        .chars()
        .fold((0_usize, 0_usize), |(longest, current), character| {
            if character == '`' {
                let current = current + 1;
                (longest.max(current), current)
            } else {
                (longest, 0)
            }
        })
        .0;
    let fence = "`".repeat(longest + 1);
    if code.starts_with('`')
        || code.starts_with(' ')
        || code.ends_with('`')
        || code.ends_with(' ')
    {
        format!("{fence} {code} {fence}")
    } else {
        format!("{fence}{code}{fence}")
    }
}

fn render_target(view: &SnapshotView, target: &LinkTarget) -> Option<String> {
    let destination = match target {
        LinkTarget::Url(destination) | LinkTarget::ObsidianUri(destination) => {
            destination.clone()
        }
        LinkTarget::Internal(identity) => {
            let anchor = view
                .anchors
                .iter()
                .find(|anchor| &anchor.identity == identity)?;
            format!("#{}", safe_anchor_id(&anchor.id))
        }
        LinkTarget::ScopedInternal {
            identity,
            presentation_id,
        } => {
            let anchor = view.anchors.iter().find(|anchor| {
                &anchor.identity == identity && &anchor.id == presentation_id
            })?;
            format!("#{}", safe_anchor_id(&anchor.id))
        }
    };
    Some(format!("<{}>", escape_destination(&destination)))
}

fn escape_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_ascii_punctuation() {
            output.push('\\');
        }
        output.push(character);
    }
    output
}

fn escape_destination(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b' ' => output.push_str("%20"),
            b'\n' => output.push_str("%0A"),
            b'\r' => output.push_str("%0D"),
            b'\t' => output.push_str("%09"),
            b'<' => output.push_str("%3C"),
            b'>' => output.push_str("%3E"),
            b'\\' => output.push_str("%5C"),
            _ if byte.is_ascii() => output.push(byte as char),
            _ => output.push_str(&format!("%{byte:02X}")),
        }
    }
    output
}

fn escape_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['\n', '\r'], " ")
}

fn plain_inlines(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text) | Inline::Code(text) => text.clone(),
            Inline::Anchor(_) => String::new(),
            Inline::Link { label, .. } => plain_inlines(label),
            Inline::Emphasis(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Muted(content) => plain_inlines(content),
            Inline::Span { content, .. } => plain_inlines(content),
            Inline::Chip(chip) => plain_inlines(&chip.content),
            Inline::Image { alt, .. } => alt.clone(),
            Inline::EmbeddedBlock(block) => plain_block_label(block),
            Inline::FootnoteRef { label } => format!("[^{label}]"),
            Inline::FootnoteInline { content } => plain_inlines(content),
            Inline::Break => " ".to_string(),
        })
        .collect::<String>()
}

fn indent_lines(value: &str, indent: usize) -> String {
    if indent == 0 || value.is_empty() {
        return value.to_string();
    }
    let prefix = " ".repeat(indent);
    value
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{prefix}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
