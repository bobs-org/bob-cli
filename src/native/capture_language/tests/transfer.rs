//! Transfer scanner, execution resolver, and editor contract tests.

use super::super::model::RawLine;
use super::super::transfer::*;

fn scan(text: &str) -> TransferScan {
    scan_with_base(text, 0, text, false)
}

#[test]
fn execution_resolver_claims_transfer_before_target_run_fanout() {
    let parsed = super::super::parse_capture_draft_with_options_coded(
        "@inbox+bench @work+pgdump > @db",
        None,
        None,
        &super::super::CaptureParseOptions::routing_off(),
    )
    .expect("complete transfer parse");
    assert_eq!(parsed.items.len(), 1);
    assert!(parsed.items[0].fanout.is_none());
    let super::super::CaptureKind::Transfer {
        sources,
        destination,
        ..
    } = &parsed.items[0].parsed.kind
    else {
        panic!(
            "expected transfer kind, got {:?}",
            parsed.items[0].parsed.kind
        );
    };
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].block_id, "bench");
    assert_eq!(sources[1].block_id, "pgdump");
    assert_eq!(destination.route, "db");
}

#[test]
fn editor_transfer_contract_has_modes_spans_and_destination_fields() {
    let input = "@inbox+bench > @db+upgrade#future-work";
    let parsed = super::super::parse_for_editor(input);
    assert_eq!(parsed.mode, super::super::EditorMode::TaskMerge);
    assert_eq!(parsed.route.as_deref(), Some("db"));
    assert_eq!(parsed.block_id.as_deref(), Some("upgrade"));
    assert_eq!(parsed.section.as_deref(), Some("future-work"));
    let transfer = &parsed.transfers[0].transfer;
    assert_eq!(transfer.sources.len(), 1);
    assert_eq!(transfer.sources[0].marker, "@inbox+bench");
    assert_eq!(
        transfer.destination.kind,
        super::super::editor_model::EditorTransferDestinationKind::Drawer
    );
    assert_eq!(transfer.destination.drawer.as_deref(), Some("future-work"));
    assert_eq!(transfer.destination.block_id.as_deref(), Some("upgrade"));
    let kinds = parsed
        .spans
        .iter()
        .map(|span| span.kind)
        .collect::<Vec<_>>();
    assert!(kinds.contains(&super::super::SpanKind::TransferSource));
    assert!(kinds.contains(&super::super::SpanKind::TransferArrow));
    assert!(kinds.contains(&super::super::SpanKind::TransferDestination));
    assert!(kinds.contains(&super::super::SpanKind::Drawer));
    for span in &parsed.spans {
        assert!(input.is_char_boundary(span.start));
        assert!(input.is_char_boundary(span.end));
    }
}

#[test]
fn incomplete_transfer_is_never_reinterpreted_as_capture_text() {
    let input = "@inbox+bench > @db+";
    let editor = super::super::parse_for_editor(input);
    assert_eq!(editor.mode, super::super::EditorMode::Incomplete);
    assert_eq!(editor.needs, [super::super::Need::BlockId]);
    assert!(editor.spans.iter().any(|span| {
        span.kind == super::super::SpanKind::TransferDestination
    }));
    assert_eq!(editor.diagnostics[0].code, "incomplete_transfer");

    let error = super::super::parse_capture_draft_with_options_coded(
        input,
        None,
        None,
        &super::super::CaptureParseOptions::routing_off(),
    )
    .expect_err("execution refuses an incomplete transfer");
    assert_eq!(error.code, Some("incomplete_transfer_block_id"));
}

#[test]
fn transfer_plus_selector_is_an_incomplete_task_picker() {
    for (input, selector, selector_span) in [
        ("@inbox+bench > +", "+", (15, 16)),
        ("@inbox+bench > +up", "+up", (15, 18)),
    ] {
        let editor = super::super::parse_for_editor(input);
        assert_eq!(editor.mode, super::super::EditorMode::Incomplete);
        assert_eq!(editor.needs, [super::super::Need::TaskParent]);
        assert!(editor.transfers.is_empty());
        assert!(editor.spans.iter().any(|span| {
            span.kind == super::super::SpanKind::TransferSource
                && (span.start, span.end) == (0, 12)
        }));
        assert!(editor.spans.iter().any(|span| {
            span.kind == super::super::SpanKind::TransferArrow
                && (span.start, span.end) == (13, 14)
        }));
        assert!(editor.spans.iter().any(|span| {
            span.kind == super::super::SpanKind::InteractivePlaceholder
                && (span.start, span.end) == selector_span
        }));
        assert!(!editor.spans.iter().any(
            |span| span.kind == super::super::SpanKind::TransferDestination
        ));
        let diagnostic = editor.diagnostics.first().expect("diagnostic");
        assert_eq!(diagnostic.code, "incomplete_transfer");
        assert_eq!(diagnostic.message, "transfer destination needs a task: pick one with +, or type @route+id");
        assert_eq!(diagnostic.range, Some(selector_span));
        assert_eq!(&input[selector_span.0..selector_span.1], selector);

        let error = super::super::parse_capture_draft_with_options_coded(
            input,
            None,
            None,
            &super::super::CaptureParseOptions::routing_off(),
        )
        .expect_err("execution refuses an unresolved transfer task picker");
        assert_eq!(error.code, Some("incomplete_transfer_task"));
        assert!(error
            .message
            .ends_with("transfer destination needs a task: pick one with +, or type @route+id"));
    }
}

#[test]
fn escaped_arrow_drops_only_its_escape_and_skips_transfer_claiming() {
    let input = "@inbox+bench \\> @db";
    let editor = super::super::parse_for_editor(input);
    assert_eq!(editor.mode, super::super::EditorMode::SubBullet);
    assert_eq!(editor.body, "> @db");
    assert!(editor.transfers.is_empty());

    let parsed = super::super::parse_capture_draft_with_options_coded(
        input,
        None,
        None,
        &super::super::CaptureParseOptions::routing_off(),
    )
    .expect("escaped arrow remains ordinary capture text");
    assert!(matches!(
        &parsed.items[0].parsed.kind,
        super::super::CaptureKind::SubBullet { .. }
    ));
    assert_eq!(parsed.items[0].parsed.body, "> @db");
}

fn scan_with_base(
    text: &str,
    base: usize,
    source: &str,
    has_children: bool,
) -> TransferScan {
    let parent = RawLine {
        text,
        start: base,
        end: base + text.len(),
    };
    scan_transfer_line(&parent, source, has_children)
}

fn valid_sources(scan: &TransferScan) -> Vec<(String, String)> {
    match scan {
        TransferScan::Valid { sources, .. } => sources
            .iter()
            .map(|s| (s.route.clone(), s.block_id.clone()))
            .collect(),
        other => panic!("expected Valid, got {other:?}"),
    }
}

#[test]
fn single_source_note_destination_is_valid() {
    let parsed = scan("@inbox+bench > @db");
    let TransferScan::Valid {
        sources,
        arrow,
        destination,
    } = &parsed
    else {
        panic!("expected Valid, got {parsed:?}");
    };
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].route, "inbox");
    assert_eq!(sources[0].block_id, "bench");
    assert_eq!((sources[0].start, sources[0].end), (0, 12));
    assert_eq!((arrow.start, arrow.end), (13, 14));
    assert_eq!(destination.kind, TransferDestinationKind::Note);
    assert_eq!(destination.route, "db");
    assert_eq!((destination.start, destination.end), (15, 18));
}

#[test]
fn many_sources_keep_typed_order_and_spans() {
    let text = "@inbox+bench @work+pgdump > @db";
    let parsed = scan(text);
    let TransferScan::Valid {
        sources,
        arrow,
        destination,
    } = &parsed
    else {
        panic!("expected Valid, got {parsed:?}");
    };
    assert_eq!(
        valid_sources(&parsed),
        vec![
            ("inbox".to_string(), "bench".to_string()),
            ("work".to_string(), "pgdump".to_string()),
        ]
    );
    assert_eq!((sources[0].start, sources[0].end), (0, 12));
    assert_eq!((sources[1].start, sources[1].end), (13, 25));
    assert_eq!((arrow.start, arrow.end), (26, 27));
    assert_eq!((destination.start, destination.end), (28, 31));
}

#[test]
fn all_four_destinations_parse() {
    let note = scan("@a+x > @c");
    assert!(matches!(
        note,
        TransferScan::Valid {
            destination: TransferDestination {
                kind: TransferDestinationKind::Note,
                ..
            },
            ..
        }
    ));
    let task = scan("@a+x > @c+tid");
    let TransferScan::Valid { destination, .. } = &task else {
        panic!("expected Valid task, got {task:?}");
    };
    assert_eq!(destination.kind, TransferDestinationKind::Task);
    assert_eq!(destination.block_id.as_deref(), Some("tid"));
    let drawer = scan("@a+x > @c+tid#future-work");
    let TransferScan::Valid { destination, .. } = &drawer else {
        panic!("expected Valid drawer, got {drawer:?}");
    };
    assert_eq!(destination.kind, TransferDestinationKind::Drawer);
    assert_eq!(destination.drawer.as_deref(), Some("future-work"));
    let section = scan("@a+x > @c#future-work");
    let TransferScan::Valid { destination, .. } = &section else {
        panic!("expected Valid section, got {section:?}");
    };
    assert_eq!(destination.kind, TransferDestinationKind::Section);
    assert_eq!(destination.section.as_deref(), Some("future-work"));
}

#[test]
fn quoted_selectors_preserve_intent() {
    let drawer = scan("@a+x > @db+upgrade#\"Future Work\"");
    let TransferScan::Valid { destination, .. } = &drawer else {
        panic!("expected Valid quoted drawer, got {drawer:?}");
    };
    assert_eq!(destination.kind, TransferDestinationKind::Drawer);
    assert!(destination.drawer_exact);
    let section = scan("@mac_inbox+ws-proto > @dev#“Future Work”");
    let TransferScan::Valid { destination, .. } = &section else {
        panic!("expected Valid quoted section, got {section:?}");
    };
    assert_eq!(destination.kind, TransferDestinationKind::Section);
    assert!(destination.section_exact);
}

#[test]
fn partial_right_hand_sides_report_needs() {
    let bare = scan("@a+x >");
    let TransferScan::Incomplete { need, .. } = &bare else {
        panic!("expected Incomplete, got {bare:?}");
    };
    assert_eq!(*need, TransferNeed::Destination);
    for (text, need) in [
        ("@a+x > @", TransferNeed::Destination),
        ("@a+x > @c+", TransferNeed::BlockId),
        ("@a+x > @c+#d", TransferNeed::BlockId),
        ("@a+x > @c+tid#", TransferNeed::Drawer),
        ("@a+x > @c#", TransferNeed::Section),
        ("@a+x > @c+tid#\"Future", TransferNeed::Drawer),
        ("@a+x > @c#\"Future", TransferNeed::Section),
        ("@a+x > @c/", TransferNeed::Record),
        ("@a+x > @c/r#", TransferNeed::Section),
        ("@a+x > @c/r#\"Open", TransferNeed::Section),
    ] {
        let parsed = scan(text);
        let TransferScan::Incomplete { need: hit_need, .. } = &parsed else {
            panic!("expected Incomplete for {text:?}, got {parsed:?}");
        };
        assert_eq!(*hit_need, need, "{text:?}");
    }
}

#[test]
fn plus_transfer_destinations_only_open_the_picker_for_selector_tokens() {
    for (text, expected_span) in
        [("@a+x > +", (7, 8)), ("@a+x @b+y > +up", (12, 15))]
    {
        let parsed = scan(text);
        let TransferScan::Incomplete {
            sources,
            arrow,
            need,
            span,
            message,
        } = parsed
        else {
            panic!("expected task picker need for {text:?}, got {parsed:?}");
        };
        assert_eq!(need, TransferNeed::Task, "{text:?}");
        assert_eq!(span, expected_span, "{text:?}");
        assert_eq!(message, "transfer destination needs a task: pick one with +, or type @route+id");
        assert_eq!(arrow.start, text.find('>').unwrap());
        assert!(!sources.is_empty());
    }

    for text in ["@a+x > +5", "@a+x > ++", "@a+x > +-x", "@a+x > +up more"] {
        let parsed = scan(text);
        let TransferScan::Invalid { code, .. } = parsed else {
            panic!("expected destination marker error for {text:?}, got {parsed:?}");
        };
        assert_eq!(code, "transfer_destination_marker", "{text:?}");
    }

    assert!(matches!(scan("@a+x \\> +"), TransferScan::Escaped { .. }));
}

#[test]
fn escaped_arrow_keeps_literal_and_drops_backslash() {
    let parsed = scan("@a+x \\> @c");
    let TransferScan::Escaped {
        sources,
        backslash_span,
        arrow_span,
    } = &parsed
    else {
        panic!("expected Escaped, got {parsed:?}");
    };
    assert_eq!(sources.len(), 1);
    assert_eq!(*backslash_span, (5, 6));
    assert_eq!(*arrow_span, (6, 7));
    let elsewhere = scan("called Bob \\> 3 times");
    assert_eq!(elsewhere, TransferScan::Unclaimed);
}

#[test]
fn glued_arrows_need_spaces() {
    for (text, span) in [
        ("@a+x>@c", (4, 5)),
        ("@a+x >@c", (5, 6)),
        ("@a+x> @c", (4, 5)),
    ] {
        let parsed = scan(text);
        let TransferScan::Invalid {
            code, span: hit, ..
        } = &parsed
        else {
            panic!("expected Invalid for {text:?}, got {parsed:?}");
        };
        assert_eq!(*code, "transfer_arrow_spacing", "{text:?}");
        assert_eq!(*hit, span, "{text:?}");
    }
}

#[test]
fn extra_text_after_destination_is_refused() {
    for text in [
        "@a+x > @c extra",
        "@a+x > @c %s2",
        "@a+x > @c %p1",
        "@a+x > @c %c",
        "@a+x > @c &note:id",
        "@a+x > @c *",
        "@a+x > @c ~",
        "@a+x > @c #type",
        "@a+x > @db+upgrade extra",
    ] {
        let parsed = scan(text);
        let TransferScan::Invalid { code, .. } = &parsed else {
            panic!("expected Invalid extra_text for {text:?}, got {parsed:?}");
        };
        assert_eq!(*code, "transfer_extra_text", "{text:?}");
    }
}

#[test]
fn children_make_a_transfer_invalid() {
    let parsed = scan_with_base("@a+x > @c", 0, "@a+x > @c", true);
    let TransferScan::Invalid { code, .. } = &parsed else {
        panic!("expected Invalid children, got {parsed:?}");
    };
    assert_eq!(*code, "transfer_children");
}

#[test]
fn source_suffixes_name_the_drawer_or_toggle() {
    for text in ["@a+x#sec > @c", "@a+x! > @c"] {
        let parsed = scan(text);
        let TransferScan::Invalid { code, .. } = &parsed else {
            panic!("expected Invalid suffix for {text:?}, got {parsed:?}");
        };
        assert_eq!(*code, "transfer_source_suffix", "{text:?}");
    }
}

#[test]
fn source_markers_teach_plus_ids() {
    for text in ["@a:x > @c", "@a^x > @c", "^a:x > @c"] {
        let parsed = scan(text);
        let TransferScan::Invalid { code, message, .. } = &parsed else {
            panic!("expected Invalid marker for {text:?}, got {parsed:?}");
        };
        assert_eq!(*code, "transfer_source_marker", "{text:?}");
        assert!(message.contains("@route+id"), "{text:?}: {message}");
    }
}

#[test]
fn bad_destinations_name_the_four_shapes() {
    for text in [
        "@a+x > %s2",
        "@a+x > prose",
        "@a+x > @c+tid!",
        "@a+x > @@c",
        "@a+x > @c:xyz",
    ] {
        let parsed = scan(text);
        let TransferScan::Invalid { code, .. } = &parsed else {
            panic!("expected Invalid destination for {text:?}, got {parsed:?}");
        };
        assert_eq!(*code, "transfer_destination_marker", "{text:?}");
    }
}

#[test]
fn lexical_duplicates_use_parent_identity() {
    let dup = scan("@A+x @a+x > @c");
    let TransferScan::Invalid { code, .. } = &dup else {
        panic!("expected duplicate, got {dup:?}");
    };
    assert_eq!(*code, "duplicate_capture_target");
    let distinct = scan("@a+X @a+x > @c");
    assert!(
        matches!(distinct, TransferScan::Valid { .. }),
        "block IDs stay case-sensitive: {distinct:?}"
    );
}

#[test]
fn destination_is_source_when_it_names_a_source_task() {
    let parsed = scan("@a+x > @a+x");
    let TransferScan::Invalid { code, .. } = &parsed else {
        panic!("expected destination_is_source, got {parsed:?}");
    };
    assert_eq!(*code, "transfer_destination_is_source");
    let note_ok = scan("@a+x > @c");
    assert!(matches!(note_ok, TransferScan::Valid { .. }));
}

#[test]
fn prose_code_and_blockquotes_stay_unclaimed() {
    assert_eq!(scan("called Bob > 3 times"), TransferScan::Unclaimed);
    assert_eq!(scan("> @a+x > @c"), TransferScan::Unclaimed);
    // A `>` glued to anything but a leading source run stays prose.
    for text in [
        "=>",
        "a=>b",
        "<https://x.org/a>",
        "<https://example.com/post> %l",
        "x>y note",
        "note @a+x>@c",
        "@a+x note>@c",
        "@a+x >3 times",
        "->@c",
    ] {
        assert_eq!(scan(text), TransferScan::Unclaimed, "{text:?}");
    }
    assert_eq!(scan(""), TransferScan::Unclaimed);
    assert_eq!(scan("@@inbox"), TransferScan::Unclaimed);
    let code_draft = "`@a+x > @c`";
    assert_eq!(
        scan_with_base("@a+x > @c", 1, code_draft, false),
        TransferScan::Unclaimed
    );
    let wikilink_draft = "[[@a+x > @c]]";
    assert_eq!(
        scan_with_base("@a+x > @c", 2, wikilink_draft, false),
        TransferScan::Unclaimed
    );
}

#[test]
fn transfer_needs_use_editor_labels() {
    assert_eq!(TransferNeed::Destination.label(), "transfer_destination");
    assert_eq!(TransferNeed::Task.label(), "task_parent");
    assert_eq!(TransferNeed::BlockId.label(), "block_id");
    assert_eq!(TransferNeed::Drawer.label(), "drawer");
    assert_eq!(TransferNeed::Section.label(), "section");
    assert_eq!(TransferNeed::Record.label(), "record");
}

#[test]
fn utf8_and_crlf_offsets_stay_on_char_boundaries() {
    let draft = "🎉\n@inbox+bench @work+pgdump > @db+upgrade#future-work";
    let line = "@inbox+bench @work+pgdump > @db+upgrade#future-work";
    let base = "🎉\n".len();
    let parsed = scan_with_base(line, base, draft, false);
    let TransferScan::Valid {
        sources,
        arrow,
        destination,
    } = &parsed
    else {
        panic!("expected Valid UTF-8, got {parsed:?}");
    };
    assert_eq!((sources[0].start, sources[0].end), (base, base + 12));
    assert_eq!((arrow.start, arrow.end), (base + 26, base + 27));
    assert_eq!(
        (destination.start, destination.end),
        (base + 28, base + line.len())
    );
    let crlf_draft = "line1\r\n@a+x > @c";
    let crlf_line = "@a+x > @c";
    let crlf_base = "line1\r\n".len();
    let crlf = scan_with_base(crlf_line, crlf_base, crlf_draft, false);
    let TransferScan::Valid {
        sources,
        arrow,
        destination,
    } = &crlf
    else {
        panic!("expected Valid CRLF, got {crlf:?}");
    };
    assert_eq!(
        (sources[0].start, sources[0].end),
        (crlf_base, crlf_base + 4)
    );
    assert_eq!((arrow.start, arrow.end), (crlf_base + 5, crlf_base + 6));
    assert_eq!(
        (destination.start, destination.end),
        (crlf_base + 7, crlf_base + 9)
    );
}

/// A vault with one note of each type that `>` can meet, and both parsers'
/// reading of a draft against it.
struct TypedVault(crate::native::test_dir::TestDir);

impl TypedVault {
    fn new() -> Self {
        let dir = crate::native::test_dir::TestDir::new("bob-transfer-types-");
        for (name, contents) in [
            ("dev.md", "---\ntype: [[area]]\n---\n# Dev\n"),
            ("work.md", "---\ntype: [[area]]\n---\n# Work\n"),
            (
                "question.md",
                "---\ntype: [[album]]\nparent: \"[[dev]]\"\nsummary: Questions\nrecord:\n  noun: question\n  label: Question\n  fields:\n    size: {}\n---\n# Questions\n",
            ),
            (
                "lab.md",
                "---\ntype: [[notebook]]\nparent: \"[[dev]]\"\n---\n# Lab\n\n## Ideas\n",
            ),
            (
                "essay.md",
                "---\ntype: [[prose]]\n---\n# Essay\n\n## Drafts\n",
            ),
        ] {
            std::fs::write(dir.join(name), contents).unwrap();
        }
        std::fs::create_dir(dir.join("areas")).unwrap();
        Self(dir)
    }

    fn parse(
        &self,
        draft: &str,
    ) -> (
        Result<
            super::super::ParsedCaptureDraft,
            super::super::draft::TemplateCodedError,
        >,
        super::super::EditorParse,
    ) {
        let record_policy =
            crate::native::capture_record::record_policy_for_draft(
                &self.0, draft,
            );
        let notebook_policy =
            crate::native::capture_notebooks::notebook_policy_for_draft(
                &self.0, draft,
            );
        let strict = super::super::parse_capture_draft_with_options_coded(
            draft,
            None,
            None,
            &super::super::CaptureParseOptions {
                record_policy: Some(&record_policy),
                notebook_policy: Some(&notebook_policy),
                recognize_lists: true,
                ..super::super::CaptureParseOptions::routing_off()
            },
        );
        let editor = super::super::parse_for_editor_with(
            draft,
            &super::super::EditorParseOptions {
                record_policy: Some(&record_policy),
                notebook_policy: Some(&notebook_policy),
                ..super::super::EditorParseOptions::routing_off()
            },
        );
        (strict, editor)
    }

    /// Assert that both parsers refuse item `item` of `draft` with one code
    /// and one message, and return that message.
    fn assert_refused(&self, draft: &str, item: usize, code: &str) -> String {
        let (strict, editor) = self.parse(draft);
        let error = strict.expect_err(draft);
        assert_eq!(error.code, Some(code), "{draft:?}: {}", error.message);
        let parsed = &editor.items[item];
        let diagnostic = parsed
            .diagnostics
            .first()
            .unwrap_or_else(|| panic!("{draft:?}: the editor accepts it"));
        assert_eq!(diagnostic.code, code, "{draft:?}: {}", diagnostic.message);
        assert!(
            error.message.ends_with(&diagnostic.message),
            "{draft:?}: {:?} != {:?}",
            error.message,
            diagnostic.message
        );
        assert!(editor.transfers.is_empty(), "{draft:?}");
        assert!(editor.record_intents.is_empty(), "{draft:?}");
        diagnostic.message.clone()
    }
}

#[test]
fn both_parsers_accept_records_notebooks_and_prose_sections() {
    use super::super::editor_model::EditorTransferDestinationKind as Editor;
    use TransferDestinationKind as Strict;
    let vault = TypedVault::new();
    for (destination, strict_kind, editor_kind, route, section, id) in [
        (
            "@question/disk_life",
            Strict::Record,
            Editor::Section,
            "question/disk_life",
            None,
            None,
        ),
        (
            "@Question/disk_life#evidence",
            Strict::Record,
            Editor::Section,
            "question/disk_life",
            Some("evidence"),
            None,
        ),
        (
            "@question/disk_life#\"Open threads\"",
            Strict::Record,
            Editor::Section,
            "question/disk_life",
            Some("Open threads"),
            None,
        ),
        (
            "@lab",
            Strict::Notebook,
            Editor::Notebook,
            "lab",
            None,
            None,
        ),
        (
            "@lab#ideas",
            Strict::Section,
            Editor::Section,
            "lab",
            Some("ideas"),
            None,
        ),
        (
            "@lab+cloning",
            Strict::NoteBullet,
            Editor::NoteBullet,
            "lab",
            None,
            Some("cloning"),
        ),
        (
            "@essay#drafts",
            Strict::Section,
            Editor::Section,
            "essay",
            Some("drafts"),
            None,
        ),
        // An area's addresses keep their kinds.
        ("@work", Strict::Note, Editor::Note, "work", None, None),
        (
            "@work+pgdump",
            Strict::Task,
            Editor::Task,
            "work",
            None,
            Some("pgdump"),
        ),
    ] {
        let line = format!("@dev+noodle > {destination}");
        for (draft, item) in [
            (line.clone(), 0),
            (format!("Buy milk @work\n- a child\n\n{line}"), 1),
        ] {
            let (strict, editor) = vault.parse(&draft);
            let strict = strict
                .unwrap_or_else(|error| panic!("{draft:?}: {}", error.message));
            let super::super::CaptureKind::Transfer {
                destination: hit, ..
            } = &strict.items[item].parsed.kind
            else {
                panic!("{draft:?}: {:?}", strict.items[item].parsed.kind);
            };
            assert_eq!(hit.kind, strict_kind, "{draft:?}");
            assert_eq!(hit.route, route, "{draft:?}");
            assert_eq!(hit.section.as_deref(), section, "{draft:?}");
            assert_eq!(hit.block_id.as_deref(), id, "{draft:?}");

            let parsed = &editor.items[item];
            let mode = if strict_kind == Strict::Note {
                super::super::EditorMode::TaskMove
            } else {
                super::super::EditorMode::TaskMerge
            };
            assert_eq!(parsed.mode, mode, "{draft:?}");
            assert!(parsed.diagnostics.is_empty(), "{draft:?}");
            assert!(parsed.needs.is_empty(), "{draft:?}");
            assert_eq!(parsed.route.as_deref(), Some(route), "{draft:?}");
            assert_eq!(editor.transfers.len(), 1, "{draft:?}");
            let shown = &editor.transfers[0].transfer.destination;
            assert_eq!(shown.kind, editor_kind, "{draft:?}");
            assert_eq!(shown.route, route, "{draft:?}");
            assert_eq!(shown.section.as_deref(), section, "{draft:?}");
            assert_eq!(shown.block_id.as_deref(), id, "{draft:?}");
            assert!(editor.record_intents.is_empty(), "{draft:?}");
        }
    }
}

#[test]
fn an_album_address_without_a_record_needs_one_in_both_parsers() {
    let vault = TypedVault::new();
    for draft in [
        "@dev+noodle > @question/",
        "Buy milk @work\n\n@dev+noodle > @question/",
    ] {
        let (strict, editor) = vault.parse(draft);
        let error = strict.expect_err(draft);
        assert_eq!(error.code, Some("incomplete_transfer_record"), "{draft:?}");
        let parsed = editor.items.last().unwrap();
        assert_eq!(parsed.mode, super::super::EditorMode::Incomplete);
        assert_eq!(parsed.needs, [super::super::Need::Record], "{draft:?}");
        assert_eq!(parsed.diagnostics[0].code, "incomplete_transfer");
        assert!(
            error.message.ends_with(&parsed.diagnostics[0].message),
            "{draft:?}: {}",
            error.message
        );
        assert!(editor.record_intents.is_empty(), "{draft:?}");
    }
}

#[test]
fn destinations_that_hold_no_tasks_are_refused_alike_in_both_parsers() {
    let vault = TypedVault::new();
    let new = "> adds to an existing record; create it first, then merge";
    for (destination, code, message) in [
        ("@question/^new", "transfer_destination_record", new),
        (
            "@question/tracks",
            "transfer_destination_record",
            "question/tracks is a track that Bob writes; pick a record: @question/…",
        ),
        (
            "@question/disk_life+x",
            "transfer_destination_record",
            "a record holds no tasks; name the record or a section: @question/disk_life or @question/disk_life#…",
        ),
        (
            "@question",
            "transfer_destination_album",
            "question is an album; pick a record: @question/…",
        ),
        (
            "@question#notes",
            "transfer_destination_album",
            "question is an album; pick a record: @question/…",
        ),
        (
            "@question+x",
            "transfer_destination_album",
            "question is an album; pick a record: @question/…",
        ),
        (
            "@essay",
            "transfer_destination_prose",
            "a prose note holds no tasks; name a section: @essay#…",
        ),
        (
            "@essay+x",
            "transfer_destination_prose",
            "a prose note holds no tasks; name a section: @essay#…",
        ),
        (
            "@lab+cloning#x",
            "transfer_destination_notebook",
            "lab is a notebook, and its notes have no drawers; name the note or a section: @lab+… or @lab#…",
        ),
        (
            "@ref/papers/harbor",
            "transfer_destination_record",
            "ref/ holds reference notes, so a merge cannot add to it; name a task, a record, a notebook, or a section of an area, project, or prose note",
        ),
        (
            "@done/2026",
            "transfer_destination_record",
            "done/ holds archive notes, so a merge cannot add to it; name a task, a record, a notebook, or a section of an area, project, or prose note",
        ),
    ] {
        let line = format!("@dev+noodle > {destination}");
        for (draft, item) in [
            (line.clone(), 0),
            (format!("{line}\n- a child"), 0),
            (format!("Buy milk @work\n\n{line}"), 1),
            (format!("Buy milk @work\n- a child\n\n{line}\n\nMore"), 1),
        ] {
            let hit = vault.assert_refused(&draft, item, code);
            assert_eq!(hit, message, "{draft:?}");
        }
    }
}

#[test]
fn children_and_trailing_text_are_refused_under_every_destination() {
    let vault = TypedVault::new();
    for destination in [
        "@question/disk_life",
        "@lab",
        "@lab#ideas",
        "@lab+cloning",
        "@essay#drafts",
    ] {
        vault.assert_refused(
            &format!("@dev+noodle > {destination}\n- a child"),
            0,
            TRANSFER_CHILDREN_CODE,
        );
        vault.assert_refused(
            &format!("@dev+noodle > {destination} and more"),
            0,
            TRANSFER_EXTRA_TEXT_CODE,
        );
    }
}

#[test]
fn a_transfer_claims_before_notebooks_and_records() {
    let vault = TypedVault::new();
    for (draft, code) in [
        // Prose after the arrow used to reach the record at the line's end.
        (
            "@dev+noodle > some text @question/disk_life",
            TRANSFER_DESTINATION_MARKER_CODE,
        ),
        // `areas/` is a folder but no album, so `/` stays refused.
        ("@dev+noodle > @areas/foo", TRANSFER_DESTINATION_MARKER_CODE),
        (
            "@dev+noodle>@question/disk_life",
            TRANSFER_ARROW_SPACING_CODE,
        ),
        (
            "@dev:noodle > @question/disk_life",
            TRANSFER_SOURCE_MARKER_CODE,
        ),
        ("@lab+note > @question/disk_life", "notebook_holds_no_tasks"),
        ("@lab\n- @dev+noodle > @work", "list_bullet_marker"),
        ("@work\n- @dev+noodle > @question/", "list_bullet_marker"),
    ] {
        vault.assert_refused(draft, 0, code);
    }
    let (strict, editor) = vault.parse("@dev+noodle > @work#ideas");
    assert!(matches!(
        strict.expect("area section").items[0].parsed.kind,
        super::super::CaptureKind::Transfer { .. }
    ));
    assert_eq!(editor.mode, super::super::EditorMode::TaskMerge);
}

#[test]
fn a_refused_destination_keeps_its_spans() {
    let draft = "@dev+noodle > @question/^new";
    let (_, editor) = TypedVault::new().parse(draft);
    assert_eq!(editor.mode, super::super::EditorMode::Incomplete);
    assert!(editor.needs.is_empty());
    let spans = editor
        .spans
        .iter()
        .map(|span| (span.kind, &draft[span.start..span.end]))
        .collect::<Vec<_>>();
    assert_eq!(
        spans,
        [
            (super::super::SpanKind::TransferSource, "@dev+noodle"),
            (super::super::SpanKind::TransferArrow, ">"),
            (
                super::super::SpanKind::TransferDestination,
                "@question/^new"
            ),
        ]
    );
    assert_eq!(editor.diagnostics[0].range, Some((14, draft.len())));
}

#[test]
fn record_text_with_a_greater_than_sign_is_no_transfer() {
    let vault = TypedVault::new();
    for (draft, title) in [
        ("Rating > 5 @question/", "Rating > 5"),
        (
            "called Bob > 3 times @question/disk_life",
            "called Bob > 3 times",
        ),
        // The new record's own `^stem` is no task link.
        ("@question/^ramen > five", "> five"),
        (
            "Size @question/\n- size:: > 5 or < 9 @dev+x > @work",
            "Size",
        ),
        // Escaped arrows reach the record without the backslash.
        (
            "@dev+noodle \\> look @question/disk_life",
            "@dev+noodle > look",
        ),
        ("@dev+noodle \\> look @question/", "@dev+noodle > look"),
        // Any other `\\>` was never an escape.
        ("so \\> look @question/", "so \\> look"),
    ] {
        let (strict, editor) = vault.parse(draft);
        let strict = strict
            .unwrap_or_else(|error| panic!("{draft:?}: {}", error.message));
        let (super::super::CaptureKind::RecordNote { intent }
        | super::super::CaptureKind::RecordUpdate { intent }) =
            &strict.items[0].parsed.kind
        else {
            panic!("{draft:?}: {:?}", strict.items[0].parsed.kind);
        };
        assert_eq!(intent.title, title, "{draft:?}");
        assert_eq!(editor.record_intents[0].1.title, title, "{draft:?}");
        assert_eq!(editor.items[0].body, title, "{draft:?}");
    }
}

#[test]
fn an_escaped_arrow_reaches_a_notebook_list_as_text() {
    let (strict, editor) =
        TypedVault::new().parse("@lab\n- @dev+noodle \\> look");
    let strict = strict.unwrap_or_else(|error| panic!("{}", error.message));
    assert!(matches!(
        strict.items[0].parsed.kind,
        super::super::CaptureKind::NotebookNote { .. }
    ));
    assert_eq!(strict.items[0].parsed.body, "@dev+noodle > look");
    assert_eq!(editor.items[0].body, "@dev+noodle > look");
}
