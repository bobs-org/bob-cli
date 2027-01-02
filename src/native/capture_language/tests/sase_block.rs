//! Unit tests for isolated SASE block syntax (`%sase:`, `%sase!`, and child
//! ```` ```sase ```` fences) across `directive.rs`, `draft.rs`, `item.rs`,
//! `editor_model.rs`, and `editor_parse.rs`.

use super::super::directive::{DirectiveKind, DirectiveOccurrence};
use super::*;
use crate::native::url_routing::UrlRoutingPolicy;

fn sase_strict_options() -> CaptureParseOptions<'static> {
    CaptureParseOptions {
        sase_blocks: true,
        ..CaptureParseOptions::routing_off()
    }
}

fn sase_editor_options() -> EditorParseOptions<'static> {
    EditorParseOptions {
        sase_blocks: true,
        ..EditorParseOptions::routing_off()
    }
}

fn exec_sase_item(raw: &str) -> Result<ParsedCaptureText, String> {
    parse_capture_text_with_options(raw, None, None, &sase_strict_options())
}

fn exec_sase_draft(raw: &str) -> Result<ParsedCaptureDraft, String> {
    parse_capture_draft_with_options(raw, None, None, &sase_strict_options())
}

fn exec_sase_coded(
    raw: &str,
) -> Result<
    ParsedCaptureDraft,
    crate::native::capture_language::draft::TemplateCodedError,
> {
    parse_capture_draft_with_options_coded(
        raw,
        None,
        None,
        &sase_strict_options(),
    )
}

fn edit_sase(raw: &str) -> EditorParse {
    parse_for_editor_with(raw, &sase_editor_options())
}

fn sase_payload_spans(parse: &EditorParse) -> Vec<(usize, usize)> {
    parse
        .spans
        .iter()
        .filter(|span| span.kind == SpanKind::SaseBlockPayload)
        .map(|span| (span.start, span.end))
        .collect()
}

fn sase_directive_spans(parse: &EditorParse) -> Vec<(usize, usize)> {
    parse
        .spans
        .iter()
        .filter(|span| span.kind == SpanKind::Directive)
        .map(|span| (span.start, span.end))
        .collect()
}

#[test]
fn public_grammar_keeps_sase_blocks_compatible() {
    assert_eq!(GRAMMAR_REVISION, 70);
    let strict = parse_capture_text_with_options(
        "@work Fix %sase: #plan",
        None,
        None,
        &CaptureParseOptions::routing_off(),
    )
    .expect("public grammar accepts an opaque SASE tail");
    assert_eq!(strict.sase_block.set().unwrap().payload, "#plan");

    let parsed = parse_for_editor("@work Fix %sase: #plan");
    assert_eq!(parsed.items[0].sase_block.set().unwrap().payload, "#plan");
    assert_eq!(sase_payload_spans(&parsed), vec![(17, 22)]);
    assert_eq!(sase_directive_spans(&parsed), vec![(10, 16)]);
    assert_eq!(&"@work Fix %sase: #plan"[10..16], "%sase:");

    let split = split_capture_draft("@work Fix\n```sase\n\n@@decl\n```");
    assert_eq!(
        split.items.len(),
        1,
        "grammar 53 binds the child fence to its item before blank splitting"
    );
    assert_eq!(split.items[0].sase_fences[0].payload, "\n@@decl");
}

#[test]
fn configured_machine_marker_is_separate_from_the_opaque_recipe() {
    use crate::native::{
        config::{AgentMachine, MachinesPin},
        pomodoro_homes::Hue,
    };

    let machines = vec![
        AgentMachine {
            name: "athena".into(),
            hosts: Vec::new(),
            label: "home server".into(),
            color: Hue::Blue,
            key: Some('t'),
            gateway_url: None,
            capacity_pacing: true,
            sleeps: false,
        },
        AgentMachine {
            name: "apollo".into(),
            hosts: Vec::new(),
            label: "rendezvous server".into(),
            color: Hue::Orange,
            key: Some('p'),
            gateway_url: None,
            capacity_pacing: true,
            sleeps: false,
        },
    ];
    let agents = crate::native::config::AgentsConfig {
        machines: MachinesPin::Configured(machines),
        ..Default::default()
    };
    let strict_options = CaptureParseOptions {
        agents: Some(&agents),
        ..CaptureParseOptions::routing_off()
    };
    let editor_options = EditorParseOptions {
        agents: Some(&agents),
        ..EditorParseOptions::routing_off()
    };

    let parsed = parse_capture_text_with_options(
        "@work Fix %sase:apollo #plan",
        None,
        None,
        &strict_options,
    )
    .expect("configured machine marker parses");
    let set = parsed.sase_block.set().expect("SASE set");
    assert_eq!(set.machine.name(), Some("apollo"));
    assert_eq!(set.payload, "#plan");

    let machine_only = parse_capture_text_with_options(
        "@work Delegate %sase:apollo",
        None,
        None,
        &strict_options,
    )
    .expect("machine-only marker is a valid empty recipe");
    let machine_only_set = machine_only.sase_block.set().expect("SASE set");
    assert_eq!(machine_only_set.machine.name(), Some("apollo"));
    assert!(machine_only_set.payload.is_empty());

    let child = parse_capture_text_with_options(
        "@work Delegate\n```sase @apollo\n#plan\n```",
        None,
        None,
        &strict_options,
    )
    .expect("configured child fence machine parses");
    let child_set = child.sase_block.set().expect("SASE set");
    assert_eq!(child_set.machine.name(), Some("apollo"));
    assert_eq!(child_set.payload, "#plan");

    let editor =
        parse_for_editor_with("@work Fix %sase:apollo #plan", &editor_options);
    assert_eq!(
        editor
            .spans
            .iter()
            .filter(|span| span.kind == SpanKind::SaseMachine)
            .map(|span| (span.start, span.end))
            .collect::<Vec<_>>(),
        vec![(16, 22)]
    );
    assert_eq!(sase_payload_spans(&editor), vec![(23, 28)]);

    // Without the feature config, the exact same bytes keep the old opaque
    // tail meaning. Recipe sigils after the colon never name a machine.
    let legacy = exec_sase_item("@work Fix %sase:apollo #plan").unwrap();
    assert_eq!(legacy.sase_block.set().unwrap().payload, "apollo #plan");
    for (raw, payload) in [
        ("@work Fix %sase:#plan", "#plan"),
        ("@work Fix %sase:%m:opus", "%m:opus"),
        ("@work Fix %sase:+demo", "+demo"),
        ("@work Fix %sase:{template}", "{template}"),
    ] {
        let parsed =
            parse_capture_text_with_options(raw, None, None, &strict_options)
                .unwrap();
        assert_eq!(
            parsed.sase_block.set().unwrap().machine,
            SaseMachine::Unnamed,
            "{raw}"
        );
        assert_eq!(parsed.sase_block.set().unwrap().payload, payload, "{raw}");
    }

    // Only a word glued to the colon names a machine; after the separator
    // space the same word is prose.
    for (raw, payload) in [
        (
            "@work Fix %sase: apollo disk is full",
            "apollo disk is full",
        ),
        ("@work Fix %sase: disk is full", "disk is full"),
        ("@work Fix %sase: athena", "athena"),
    ] {
        let parsed =
            parse_capture_text_with_options(raw, None, None, &strict_options)
                .unwrap_or_else(|error| panic!("{raw}: {error}"));
        let set = parsed.sase_block.set().unwrap();
        assert_eq!(set.machine, SaseMachine::Unnamed, "{raw}");
        assert_eq!(set.payload, payload, "{raw}");
        let editor = parse_for_editor_with(raw, &editor_options);
        assert!(
            editor.diagnostics.is_empty()
                && editor
                    .spans
                    .iter()
                    .all(|span| span.kind != SpanKind::SaseMachine),
            "{raw}: {editor:?}"
        );
        assert_eq!(
            sase_payload_spans(&editor),
            vec![(raw.len() - payload.len(), raw.len())],
            "{raw}"
        );
    }

    let schedule = parse_capture_text_with_options(
        "@work Pay %s3 %sase:apollo #plan",
        None,
        None,
        &strict_options,
    )
    .expect("schedule and machine marker parse together");
    assert_eq!(schedule.scheduled_offset, Some(3));
    assert_eq!(schedule.sase_block.set().unwrap().payload, "#plan");

    let error = parse_capture_draft_with_options_coded(
        "@work Fix %sase:apolo #plan",
        None,
        None,
        &strict_options,
    )
    .expect_err("unknown machine refuses");
    assert_eq!(error.code, Some("unknown_sase_machine"));
    assert!(error.message.contains("%sase:apollo #plan"), "{error:?}");
}

#[test]
fn an_old_machine_name_addresses_its_row() {
    use crate::native::{
        config::{AgentMachine, MachinesPin},
        pomodoro_homes::Hue,
    };

    let machine = |name: &str, hosts: &[&str], color| AgentMachine {
        name: name.into(),
        hosts: hosts.iter().map(|host| (*host).to_string()).collect(),
        label: name.into(),
        color,
        key: None,
        gateway_url: None,
        capacity_pacing: true,
        sleeps: false,
    };
    let pin = MachinesPin::Configured(vec![
        machine("athena", &[], Hue::Blue),
        machine("hypnos", &["mac", "2nd-mac"], Hue::Green),
    ]);
    let agents = crate::native::config::AgentsConfig {
        machines: pin,
        ..Default::default()
    };
    let options = CaptureParseOptions {
        agents: Some(&agents),
        ..CaptureParseOptions::routing_off()
    };
    for (raw, payload) in [
        ("@work Fix %sase:mac #plan", "#plan"),
        ("@work Fix %sase:MAC #plan", "#plan"),
        ("@work Fix %sase:mac", ""),
        ("@work Fix\n```sase @mac\n#plan\n```", "#plan"),
        ("@work Fix\n```sase @Mac\n```", ""),
    ] {
        let parsed = parse_capture_text_with_options(raw, None, None, &options)
            .unwrap_or_else(|error| panic!("{raw}: {error}"));
        let set = parsed.sase_block.set().expect(raw);
        assert_eq!(set.machine.name(), Some("hypnos"), "{raw}");
        assert_eq!(set.payload, payload, "{raw}");
    }

    // After the separator space the same word is prose. A hostname that is no
    // machine slug is recipe text here, as it was before.
    for (raw, payload) in [
        ("@work Fix %sase: mac disk is full", "mac disk is full"),
        ("@work Fix %sase:2nd-mac #plan", "2nd-mac #plan"),
    ] {
        let parsed = parse_capture_text_with_options(raw, None, None, &options)
            .unwrap_or_else(|error| panic!("{raw}: {error}"));
        let set = parsed.sase_block.set().expect(raw);
        assert_eq!(
            (&set.machine, &*set.payload),
            (&SaseMachine::Unnamed, payload),
            "{raw}"
        );
    }
    for (raw, code) in [
        ("@work Fix %sase:macs #plan", "unknown_sase_machine"),
        (
            "@work Fix\n```sase @macs\n#plan\n```",
            "unknown_sase_machine",
        ),
        (
            "@work Fix\n```sase @2nd-mac\n#plan\n```",
            "invalid_sase_opener",
        ),
    ] {
        let error =
            parse_capture_draft_with_options_coded(raw, None, None, &options)
                .expect_err(raw);
        assert_eq!(error.code, Some(code), "{raw}");
        // What to write instead is the name of the row.
        assert!(!error.message.contains("mac,"), "{}", error.message);
    }
}

#[test]
fn directive_lexes_sase_tail_clear_and_preserves_schedule() {
    let line =
        "@work Fix preview %o:agent %sase: +demo %m:@xlarge %o:agent %s3";
    let occs = crate::native::capture_language::directive::scan_line_with_sase(
        line, 0, None, true,
    );
    assert_eq!(occs.len(), 2);
    assert!(matches!(
        &occs[0],
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::TaskTag { name: Some(name), .. },
            span,
        } if name.as_str() == "agent" && &line[span.clone()] == "%o:agent"
    ));
    let tail_start = line.find("%sase:").unwrap();
    let payload_start = tail_start + "%sase: ".len();
    assert!(matches!(
        &occs[1],
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::SaseSet { delimiter_end, payload_start: p_start },
            span,
        } if *delimiter_end == tail_start + 6
            && *p_start == payload_start
            && *span == (tail_start..line.len())
            && &line[*p_start..] == "+demo %m:@xlarge %o:agent %s3"
    ));

    // `%s` and `%s3` stay unchanged and do not collide with `%sase:` or `%sase!`.
    for raw_sched in
        ["@work Pay %s", "@work Pay %s3", "@work Pay %s3 %sase: %s2"]
    {
        let parsed = exec_sase_item(raw_sched).expect("schedule parses");
        let expected_offset = if raw_sched.contains("%s3") { 3 } else { 1 };
        assert_eq!(parsed.scheduled_offset, Some(expected_offset));
    }
    let sched_and_sase = exec_sase_item("@work Pay %s3 %sase: #plan %s2")
        .expect("schedule plus sase");
    assert_eq!(sched_and_sase.scheduled_offset, Some(3));
    assert_eq!(
        sched_and_sase.sase_block.set().unwrap().payload,
        "#plan %s2"
    );

    let clear_and_sched = super::super::directive::scan_line_with_sase(
        "@work+id %s3 %sase!",
        0,
        None,
        true,
    );
    assert_eq!(clear_and_sched.len(), 2);
    assert!(matches!(
        &clear_and_sched[0],
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::Schedule { offset: 3 },
            ..
        }
    ));
    assert!(matches!(
        &clear_and_sched[1],
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::SaseClear,
            ..
        }
    ));

    // Gated off keeps old `%s` behavior.
    let gated = crate::native::capture_language::directive::scan_line_with_sase(
        "@work Pay %s3",
        0,
        None,
        false,
    );
    assert!(matches!(
        &gated[0],
        DirectiveOccurrence::Complete {
            kind: DirectiveKind::Schedule { offset: 3 },
            ..
        }
    ));
}

#[test]
fn inline_tail_respects_boundaries_protected_markdown_escapes_and_spacing() {
    // At most one separating space consumed; further leading and trailing spaces preserved verbatim.
    let two_spaces = exec_sase_item("@work Fix %sase:  #plan  ").unwrap();
    assert_eq!(two_spaces.sase_block.set().unwrap().payload, " #plan  ");
    assert_eq!(two_spaces.body, "Fix");

    let zero_spaces = exec_sase_item("@work Fix %sase:#plan ").unwrap();
    assert_eq!(zero_spaces.sase_block.set().unwrap().payload, "#plan ");

    let tab_after = exec_sase_item("@work Fix %sase:\t#plan\t").unwrap();
    assert_eq!(tab_after.sase_block.set().unwrap().payload, "\t#plan\t");

    // Literal `@research:...`, `+project`, `%m:@xlarge`, `#plan`, `%o:agent`,
    // `{{ bead_id }}`, `$(...)`, escaped tokens, URLs, and `&dep` inside payload stay opaque.
    let raw = "前言 café 🚀 Fix preview %o:agent %sase: @research:x +project %m:@xlarge #plan %o:agent {{ bead_id }} $(echo hi) \\%c \\#fix &a:b https://x.example   ";
    let draft = exec_sase_draft(raw).expect("valid opaque tail");
    let item = &draft.items[0];
    assert_eq!(item.parsed.route, None);
    assert_eq!(item.parsed.body, "前言 café 🚀 Fix preview");
    assert_eq!(item.parsed.task_tags.len(), 1);
    assert_eq!(item.parsed.task_tags[0].name.as_str(), "agent");
    assert!(item.parsed.dependencies.is_empty());
    assert!(item.parsed.type_marker.is_none());
    let set = item.parsed.sase_block.set().expect("sase set");
    let expected_payload = "@research:x +project %m:@xlarge #plan %o:agent {{ bead_id }} $(echo hi) \\%c \\#fix &a:b https://x.example   ";
    assert_eq!(set.payload, expected_payload);
    assert_eq!(set.payload_ranges.len(), 1);
    let (ps, pe) = set.payload_ranges[0];
    assert_eq!(&raw[ps..pe], expected_payload);

    let ed = edit_sase(raw);
    assert!(ed.diagnostics.is_empty(), "{:?}", ed.diagnostics);
    assert_eq!(ed.items[0].sase_block, item.parsed.sase_block);
    assert_eq!(sase_payload_spans(&ed), vec![(ps, pe)]);
    assert!(
        !ed.spans.iter().any(|s| matches!(
            s.kind,
            SpanKind::Route
                | SpanKind::TaskType
                | SpanKind::DependencySigil
                | SpanKind::TemplatePlaceholder
                | SpanKind::RefUrl
        )),
        "no stray Bob highlight inside payload: {:?}",
        ed.spans
    );

    // Protected Markdown, glued tokens, and escaped `%sase:` stay literal prose.
    for literal in [
        "Document `%sase: #plan` and `%sase!`",
        "Document [[%sase: #plan]] and [[%sase!]]",
        "Keep foo%sase: bar and foo%sase!",
        "Keep \\%sase: #plan",
        "Keep \\%sase: literal words",
        "Keep \\%sase!",
    ] {
        let parsed = exec_sase_item(literal).expect(literal);
        assert!(parsed.sase_block.is_no_edit(), "{literal}: {parsed:?}");
        let ed_lit = edit_sase(literal);
        assert!(
            ed_lit.diagnostics.is_empty(),
            "{literal}: {:?}",
            ed_lit.diagnostics
        );
        assert!(ed_lit.items[0].sase_block.is_no_edit(), "{literal}");
    }
}

#[test]
fn child_fences_isolate_multibyte_crlf_blanks_and_following_items_in_both_splits(
) {
    let raw = concat!(
        "@work 前言 café 🚀 Fix preview %o:agent\r\n",
        "  ```sase\r\n",
        "  @research:topic +project %m:@xlarge #plan %o:agent  \r\n",
        "\r\n",
        "  @@literal\r\n",
        "  ---\r\n",
        "  - [ ] Fake req\r\n",
        "  Check {{ bead_id }} and $(cmd) and %c %t \\#keep \\%k  \r\n",
        "  ```\r\n",
        "\r\n",
        "@cash Next task %s3\r\n",
    );

    for allow_lists in [true, false] {
        let split = split_capture_draft_with_sase_blocks(raw, allow_lists);
        assert!(
            split.declarations.is_empty(),
            "fenced @@literal stayed opaque"
        );
        assert_eq!(split.items.len(), 2, "allow_lists={allow_lists}");
        assert_eq!(split.items[0].sase_fences.len(), 1);
        assert_eq!(split.items[0].line_start, 1);
        assert_eq!(split.items[0].line_end, 9);
        assert_eq!(split.items[1].line_start, 11);
        assert_eq!(
            &raw[split.items[1].start..split.items[1].end],
            "@cash Next task %s3"
        );
    }

    let draft = exec_sase_draft(raw).expect("valid multiline CRLF fence draft");
    assert_eq!(draft.items.len(), 2);
    let first = &draft.items[0].parsed;
    assert_eq!(first.route.as_deref(), Some("work"));
    assert_eq!(first.body, "前言 café 🚀 Fix preview");
    assert!(first.sub_bullets.is_empty());
    assert!(first.clip.is_none());
    let set = first.sase_block.set().expect("fence set");
    assert_eq!(set.syntax, SaseBlockSyntax::ChildFence);
    assert!(set.closed);
    let expected_payload = concat!(
        "@research:topic +project %m:@xlarge #plan %o:agent  \r\n",
        "\r\n",
        "@@literal\r\n",
        "---\r\n",
        "- [ ] Fake req\r\n",
        "Check {{ bead_id }} and $(cmd) and %c %t \\#keep \\%k  ",
    );
    assert_eq!(set.payload, expected_payload);
    // Exact payload line slices skip the 2-space structural indent prefix.
    let line_slices: Vec<&str> = set
        .payload_lines
        .iter()
        .map(|l| &raw[l.start..l.end])
        .collect();
    assert_eq!(
        line_slices,
        vec![
            "@research:topic +project %m:@xlarge #plan %o:agent  ",
            "",
            "@@literal",
            "---",
            "- [ ] Fake req",
            "Check {{ bead_id }} and $(cmd) and %c %t \\#keep \\%k  ",
        ]
    );

    let second = &draft.items[1].parsed;
    assert_eq!(second.route.as_deref(), Some("cash"));
    assert_eq!(second.body, "Next task");
    assert_eq!(second.scheduled_offset, Some(3));
    assert!(second.sase_block.is_no_edit());

    let ed = edit_sase(raw);
    assert!(ed.diagnostics.is_empty(), "{:?}", ed.diagnostics);
    assert_eq!(ed.items.len(), 2);
    assert_eq!(ed.items[0].sase_block, first.sase_block);
    let ed_spans = sase_payload_spans(&ed);
    assert_eq!(
        ed_spans.len(),
        6,
        "one payload span is emitted for each body line, including blanks"
    );
    assert_eq!(ed_spans[1].0, ed_spans[1].1, "blank line is zero-width");
    assert_eq!(
        &raw[ed_spans[0].0..ed_spans[0].1],
        "@research:topic +project %m:@xlarge #plan %o:agent  "
    );
    assert_eq!(
        &raw[ed_spans[5].0..ed_spans[5].1],
        "Check {{ bead_id }} and $(cmd) and %c %t \\#keep \\%k  "
    );
    assert_eq!(ed.items[1].route.as_deref(), Some("cash"));

    // Longer backtick and tilde fences preserve inner shorter delimiters; bare `\r` preserves offsets.
    let long_fence = "@work Deploy\n````SaSe\n```\ninside\n```\n````\n\nNext";
    let long_draft = exec_sase_draft(long_fence).expect("longer fence");
    assert_eq!(long_draft.items.len(), 2);
    assert_eq!(
        long_draft.items[0].parsed.sase_block.set().unwrap().payload,
        "```\ninside\n```"
    );

    let tilde_cr = "@work Fix\r~~~~sase\r#plan\r\rline2\r~~~~\r\r@cash Next";
    let cr_draft = exec_sase_draft(tilde_cr).expect("tilde + bare CR");
    assert_eq!(cr_draft.items.len(), 2);
    assert_eq!(
        cr_draft.items[0].parsed.sase_block.set().unwrap().payload,
        "#plan\r\rline2"
    );
    assert_eq!(cr_draft.items[1].parsed.route.as_deref(), Some("cash"));
}

#[test]
fn list_tasks_and_globals_support_sase_blocks_and_bullet_fences_stay_bullets() {
    let list_raw = concat!(
        "@work\n",
        "- First %o:agent\n",
        "  ```sase\n",
        "  +demo\n",
        "\n",
        "- fake\n",
        "  ```\n",
        "- Second\n",
    );
    let draft = exec_sase_draft(list_raw).expect("task list with fence");
    assert_eq!(draft.items.len(), 2);
    assert_eq!(draft.items[0].parsed.body, "First");
    assert_eq!(
        draft.items[0].parsed.sase_block.set().unwrap().payload,
        "+demo\n\n- fake"
    );
    assert_eq!(draft.items[1].parsed.body, "Second");
    assert!(draft.items[1].parsed.sase_block.is_no_edit());

    // Global `@@work` inherits onto routeless tasks with SASE fence.
    let global_raw = "@@work\n\nBuild widget\n```sase\n@@ignored\n```";
    let g_draft = exec_sase_draft(global_raw).expect("global inherits");
    assert_eq!(g_draft.items.len(), 1);
    assert_eq!(g_draft.items[0].parsed.route.as_deref(), Some("work"));
    assert_eq!(
        g_draft.items[0].parsed.sase_block.set().unwrap().payload,
        "@@ignored"
    );

    // Bulleted `- ```sase` lines are NOT standalone SASE fences.
    let bullet_raw = "Ship release\n- ```sase\n- echo ship_secret\n- ```";
    let split = split_capture_draft_with_sase_blocks(bullet_raw, true);
    assert!(split.items[0].sase_fences.is_empty());
    let bullet_parsed = exec_sase_item(bullet_raw).expect("sub-bullets");
    assert!(bullet_parsed.sase_block.is_no_edit());
    assert_eq!(bullet_parsed.sub_bullets.len(), 3);
}

#[test]
fn collisions_report_duplicate_sase_block() {
    let cases = [
        "@work Fix %sase: one\n```sase\ntwo\n```",
        "@work Fix\n```sase\none\n```\n```sase\ntwo\n```",
        "@work+id %sase! %sase: one",
        "@work+id %sase!\n```sase\none\n```",
        "@work+id %sase! %sase!",
        "@work Fix %sase: one\n- %sase: two",
    ];
    for raw in cases {
        let err = exec_sase_coded(raw).expect_err(raw);
        assert_eq!(err.code, Some("duplicate_sase_block"), "{raw}: {err:?}");
        let ed = edit_sase(raw);
        assert!(
            ed.items[0]
                .diagnostics
                .iter()
                .any(|d| d.code == "duplicate_sase_block"),
            "{raw}: {:?}",
            ed.items[0].diagnostics
        );
    }

    // Subsequent `%sase:` or `%sase!` inside `%sase:` payload is literal payload, not duplicate.
    for literal_second in [
        "@work Fix %sase: one %sase: two",
        "@work Fix %sase: one %sase!",
    ] {
        let ok = exec_sase_item(literal_second).expect(literal_second);
        assert!(ok.sase_block.set().is_some());
        let ed = edit_sase(literal_second);
        assert!(
            ed.diagnostics.is_empty(),
            "{literal_second}: {:?}",
            ed.diagnostics
        );
    }
}

#[test]
fn existing_task_sase_edits_and_explicit_clear() {
    for (raw, expect_set, expect_agent) in [
        ("@work+focus-1 %sase: #plan", Some("#plan"), false),
        (
            "@work+focus-1 %o:agent %sase: #plan +demo",
            Some("#plan +demo"),
            true,
        ),
        ("@work+focus-1\n```sase\n#plan\n```", Some("#plan"), false),
        (
            "@work+focus-1 %o:agent\n```sase\n#plan\n```",
            Some("#plan"),
            true,
        ),
        ("@work+focus-1 %sase!", None, false),
        ("@work+focus-1 %o:agent %sase!", None, true),
    ] {
        let parsed = exec_sase_item(raw).expect(raw);
        assert_eq!(
            parsed.kind,
            CaptureKind::TaskSaseBlock {
                block_id: "focus-1".to_string()
            },
            "{raw}"
        );
        assert_eq!(parsed.route.as_deref(), Some("work"), "{raw}");
        assert_eq!(!parsed.task_tags.is_empty(), expect_agent, "{raw}");
        if let Some(expected_payload) = expect_set {
            assert_eq!(
                parsed.sase_block.set().unwrap().payload,
                expected_payload,
                "{raw}"
            );
        } else {
            assert!(parsed.sase_block.clear().is_some(), "{raw}");
        }

        let ed = edit_sase(raw);
        assert!(ed.diagnostics.is_empty(), "{raw}: {:?}", ed.diagnostics);
        assert_eq!(ed.items[0].mode, EditorMode::TaskSaseBlock, "{raw}");
        assert_eq!(ed.items[0].sase_block, parsed.sase_block, "{raw}");
    }
}

#[test]
fn incomplete_open_fence_misplaced_clear_and_unsupported_shapes_never_fall_through(
) {
    // Empty `%sase:` pending input supports editor feedback and fails strict submission.
    for empty_tail in [
        "@work Fix %sase:",
        "@work Fix %sase:   ",
        "@work+focus-1 %sase:",
    ] {
        let err = exec_sase_coded(empty_tail).expect_err(empty_tail);
        assert_eq!(
            err.code,
            Some("incomplete_sase_block"),
            "{empty_tail}: {err:?}"
        );
        let ed = edit_sase(empty_tail);
        assert!(
            ed.diagnostics.is_empty(),
            "{empty_tail}: {:?}",
            ed.diagnostics
        );
        assert_eq!(ed.items[0].mode, EditorMode::Incomplete, "{empty_tail}");
        assert!(
            ed.items[0].needs.contains(&Need::SasePayload),
            "{empty_tail}"
        );
    }

    // Bare `%sase` supports editor feedback before `%s` error can swallow it.
    for bare in ["@work Fix %sase", "@work+focus-1 %sase"] {
        let err = exec_sase_coded(bare).expect_err(bare);
        assert_eq!(err.code, Some("incomplete_sase_block"), "{bare}: {err:?}");
        let ed = edit_sase(bare);
        assert_eq!(ed.items[0].mode, EditorMode::Incomplete, "{bare}");
        assert!(ed.items[0].needs.contains(&Need::SaseBlock), "{bare}");
        let start = bare.find("%sase").expect(bare);
        assert_eq!(
            sase_directive_spans(&ed),
            vec![(start, start + "%sase".len())],
            "{bare}"
        );
    }

    // Open fence supports editor feedback with payload preserved and rejects strict submission.
    let open = "@work Fix preview\n```sase\n#plan\n+demo";
    let err = exec_sase_coded(open).expect_err("open fence rejected strictly");
    assert_eq!(err.code, Some("unclosed_sase_block"));
    let ed_open = edit_sase(open);
    assert_eq!(ed_open.items[0].mode, EditorMode::Incomplete);
    assert!(ed_open.items[0].needs.contains(&Need::SaseBlockClose));
    let open_set = ed_open.items[0]
        .sase_block
        .set()
        .expect("open set preserved");
    assert!(!open_set.closed);
    assert_eq!(open_set.payload, "#plan\n+demo");
    assert_eq!(sase_payload_spans(&ed_open).len(), 2);

    // Closed empty fence cannot silently clear a recipe and rejects strictly.
    let closed_empty = "@work+focus-1\n```sase\n   \n```";
    let err = exec_sase_coded(closed_empty).expect_err("closed empty rejected");
    assert_eq!(err.code, Some("incomplete_sase_block"));
    let ed_empty = edit_sase(closed_empty);
    assert_eq!(ed_empty.items[0].mode, EditorMode::Incomplete);
    assert!(ed_empty.items[0].needs.contains(&Need::SasePayload));

    // Misplaced clear never falls through to Task or SubBullet.
    for bad_clear in [
        "Fix bug %sase!",
        "@work Fix bug %sase!",
        "@work+focus-1! %sase!",
        "@work+focus-1#notes %sase!",
        "@work+focus-1 #fix %sase!",
        "@work+focus-1 %o:off %sase!",
        "@work+focus-1 &a:b %sase!",
        "@work:focus-1 %sase!\n- note",
        "@work+focus-1 %o:off %sase!\n- note",
        "%sase!",
    ] {
        let err = exec_sase_coded(bad_clear).expect_err(bad_clear);
        assert_eq!(
            err.code,
            Some("misplaced_sase_clear"),
            "{bad_clear}: {err:?}"
        );
        let ed = edit_sase(bad_clear);
        assert!(
            ed.items[0]
                .diagnostics
                .iter()
                .any(|d| d.code == "misplaced_sase_clear"),
            "{bad_clear}: {:?}",
            ed.items[0].diagnostics
        );
    }

    // Unsupported item shapes never fall through to SubBullet, TaskToggle, TaskTag, NotePull, Bullet, Ref, or session ops.
    let policy = UrlRoutingPolicy {
        capture: true,
        gkeep: true,
        exclude_hosts: Vec::new(),
    };
    let ref_opts = CaptureParseOptions {
        url_routing: Some(&policy),
        sase_blocks: true,
        ..CaptureParseOptions::routing_off()
    };
    assert!(parse_capture_text_with_options(
        "https://example.com @work %sase: #plan",
        None,
        None,
        &ref_opts,
    )
    .is_err());
    assert!(parse_capture_text_with_options(
        "https://example.com @work\n```sase\n#plan\n```",
        None,
        None,
        &ref_opts,
    )
    .is_err());

    for bad_shape in [
        "```sase\n#plan\n```",
        "@work\n```sase\n#plan\n```",
        "@work %sase: #plan",
        "%sase: #plan",
        "@work+focus-1#notes %sase: #plan",
        "@work+focus-1! %sase: #plan",
        "@work+focus-1 #fix %sase: #plan",
        "@work+focus-1 %o:off %sase: #plan",
        "@work+focus-1 %s3 %sase: #plan",
        "@work+focus-1 %f %sase: #plan",
        "@work+focus-1 %z:2d %sase: #plan",
        "@work+focus-1 &a:b %sase: #plan",
        "@work+focus-1 %o:off %sase: #plan\n- note",
        "@work+focus-1 %s3 %sase: #plan\n- one\n- two",
        "@work+focus-1 %f %sase: #plan\n- note",
        "@work+focus-1 %z:2d %sase: #plan\n- note",
        "@work+focus-1! %sase: #plan\n- note",
        "@work+a @work+b %sase: #plan",
        "@work+a @work+b %sase: #plan\n- note",
        "@work:focus-1 %sase: #plan",
        "^work:focus-1\n```sase\n#plan\n```",
        "@work#Section\n- Note bullet %sase: #plan",
        "x=3 %sase: #plan",
        "@work Fix\n- %sase: #plan",
    ] {
        assert!(
            exec_sase_coded(bad_shape).is_err(),
            "expected err for {bad_shape:?}"
        );
        let ed = edit_sase(bad_shape);
        assert!(
            !ed.items[0].diagnostics.is_empty()
                || ed.items[0].mode == EditorMode::Incomplete,
            "expected editor refusal/incomplete for {bad_shape:?}: {:?}",
            ed.items[0]
        );
    }

    // Session syntax (`x=3`) and configured route scopes inside payload stay isolated.
    let session_in_payload =
        exec_sase_item("@work Fix %sase: x=3").expect("session in payload");
    assert_eq!(session_in_payload.body, "Fix");
    assert_eq!(session_in_payload.sase_block.set().unwrap().payload, "x=3");

    let scope_map = std::collections::BTreeMap::from([(
        '1',
        crate::native::capture_language::RouteScopeKind::Album,
    )]);
    let scoped_edit = parse_for_editor_with(
        "@work Fix %sase: @1re",
        &EditorParseOptions {
            sase_blocks: true,
            route_scopes: Some(&scope_map),
            ..EditorParseOptions::routing_off()
        },
    );
    assert!(scoped_edit.diagnostics.is_empty());
    assert_eq!(scoped_edit.items[0].route.as_deref(), Some("work"));
    assert!(!scoped_edit
        .spans
        .iter()
        .any(|s| s.kind == SpanKind::RouteScope));
}

#[test]
fn empty_sase_preload_option_permits_only_inline_task_sase_block() {
    let preload_opts = CaptureParseOptions {
        allow_empty_sase_preload: true,
        ..sase_strict_options()
    };
    let parsed = parse_capture_text_with_options(
        "@work+preview %sase:",
        None,
        None,
        &preload_opts,
    )
    .expect("empty inline preload parses when option set");
    assert_eq!(
        parsed.kind,
        CaptureKind::TaskSaseBlock {
            block_id: "preview".to_string()
        }
    );
    let set = parsed.sase_block.set().expect("set intent");
    assert_eq!(set.syntax, SaseBlockSyntax::InlineTail);
    assert!(set.payload.is_empty());

    for disallowed in [
        "@work Fix %sase:",
        "@work+preview\n```sase\n   \n```",
        "@work+preview %sase",
        "@work+preview %o:off %sase:",
        "@work+preview %o:off %sase:\n- note",
        "@work+preview\n- note\n```sase\n```",
    ] {
        assert!(
            parse_capture_text_with_options(
                disallowed,
                None,
                None,
                &preload_opts,
            )
            .is_err(),
            "preload option must still refuse {disallowed:?}"
        );
    }
}

/// An item that files notes on `@route+id` keeps its `sub_bullet` shape and
/// carries the recipe edit beside them, the same in both parsers.
#[test]
fn notes_on_an_existing_task_share_the_item_with_one_recipe_edit() {
    for (raw, payload, note, rows) in [
        ("@work+id %sase: #plan\n- One\n- Two", Some("#plan"), "", 2),
        (
            "@work+id %sase: #plan\n- #ideas\n  - Deep",
            Some("#plan"),
            "",
            2,
        ),
        ("@work+id %sase: #plan\n- [ ] A req", Some("#plan"), "", 1),
        ("@work+id#ideas %sase: #plan\n- One", Some("#plan"), "", 1),
        ("Note @work+id %sase: #plan", Some("#plan"), "Note", 0),
        ("Note @work+id %s2 %sase: #plan", Some("#plan"), "Note", 0),
        ("Note @work+id %o:agent %sase!\n- One", None, "Note", 1),
        ("@work+id %c %sase: #plan %c", Some("#plan %c"), "", 0),
        ("@work+id &other:dep %c %o:agent %sase!", None, "", 0),
        ("@work+id #fix %o:agent %sase!\n- One", None, "", 1),
        ("@work+id\n```sase\n#plan\n```\n- One", Some("#plan"), "", 1),
        (
            "@work+id\n- One\n```sase\n#plan\n```\n- Two",
            Some("#plan"),
            "",
            2,
        ),
        ("@work+id\n- One\n```sase\n#plan\n```", Some("#plan"), "", 1),
    ] {
        let parsed = exec_sase_item(raw).expect(raw);
        assert!(
            matches!(
                &parsed.kind,
                CaptureKind::SubBullet {
                    target: SubBulletTarget::BlockId(id),
                    ..
                } if id == "id"
            ),
            "{raw}: {parsed:?}"
        );
        assert_eq!(parsed.body, note, "{raw}");
        assert_eq!(parsed.sub_bullets.len(), rows, "{raw}");
        match payload {
            Some(payload) => assert_eq!(
                parsed.sase_block.set().expect(raw).payload,
                payload,
                "{raw}"
            ),
            None => assert!(parsed.sase_block.clear().is_some(), "{raw}"),
        }
        let editor = edit_sase(raw);
        let item = &editor.items[0];
        assert!(item.diagnostics.is_empty(), "{raw}: {item:?}");
        assert_eq!(item.mode, EditorMode::SubBullet, "{raw}");
        assert_eq!(item.sase_block, parsed.sase_block, "{raw}");
        assert_eq!(item.sub_bullets.len(), rows, "{raw}");
    }
}

/// Empty rows supply no notes, so the item is still a marker-only edit, and
/// an unfinished row never makes a valid recipe look wrong.
#[test]
fn placeholder_rows_never_turn_a_recipe_edit_into_an_error() {
    for (raw, mode) in [
        ("@work+id %sase: #plan\n- ", EditorMode::TaskSaseBlock),
        ("@work+id %sase: #plan\n- [ ] ", EditorMode::TaskSaseBlock),
        (
            "@work+id %o:agent %sase!\n- [ ] ",
            EditorMode::TaskSaseBlock,
        ),
        ("@work+id %o:agent\n- [ ] ", EditorMode::TaskTag),
        (
            "@work+id %sase: #plan\n- [ ] \n- One",
            EditorMode::SubBullet,
        ),
    ] {
        let parsed = exec_sase_item(raw).expect(raw);
        let same_shape = match &parsed.kind {
            CaptureKind::TaskSaseBlock { .. } => EditorMode::TaskSaseBlock,
            CaptureKind::TaskTag { .. } => EditorMode::TaskTag,
            CaptureKind::SubBullet { .. } => EditorMode::SubBullet,
            other => panic!("{raw}: {other:?}"),
        };
        assert_eq!(same_shape, mode, "{raw}");
        let item = &edit_sase(raw).items[0];
        assert_eq!(item.mode, mode, "{raw}");
        assert!(item.diagnostics.is_empty(), "{raw}: {item:?}");
    }
    // A relationship still needs a real note beside the edit.
    for raw in [
        "@work+id &other:dep %o:agent\n- [ ] ",
        "@work+id &other:dep %sase: #plan\n- [ ] ",
        "@work+id &other:dep %sase!\n- ",
    ] {
        assert!(exec_sase_item(raw).is_err(), "{raw}");
        assert!(
            !edit_sase(raw).items[0].diagnostics.is_empty(),
            "{raw}: editor"
        );
    }
    for raw in [
        "@work+id %sase: #plan\n- #",
        "@work+id %o:agent %sase!\n- #",
        "@work+id %o:agent\n- #",
        "@work+id %sase:\n- One",
        "Note @work+id %o:agent %sase:",
        "@work+id\n- One\n```sase\n#plan",
    ] {
        let item = &edit_sase(raw).items[0];
        assert_eq!(item.mode, EditorMode::Incomplete, "{raw}");
        assert!(item.diagnostics.is_empty(), "{raw}: {item:?}");
        assert!(exec_sase_item(raw).is_err(), "{raw}");
    }
    assert_eq!(
        edit_sase("@work+id %sase:\n- One").items[0].needs,
        [Need::SasePayload]
    );
    // `- #` still names its drawer menu's target beside either edit.
    for raw in ["@work+id %o:agent\n- #", "@work+id %sase!\n- #"] {
        assert!(
            edit_sase(raw).items[0].drawer_bullet_target.is_some(),
            "{raw}"
        );
    }
}

#[test]
fn a_child_fence_may_name_a_machine_or_refuse_an_invalid_opener() {
    let named =
        exec_sase_item("@work Fix preview\n```sase @Apollo\n#plan\n```")
            .expect("named child fence");
    let set = named.sase_block.set().expect("set");
    assert_eq!(set.machine.name(), Some("apollo"));
    assert!(set.opener_valid);
    assert_eq!(set.payload, "#plan");

    let empty = exec_sase_item("@work Fix preview\n```sase @apollo\n```")
        .expect("machine-only child fence");
    let empty_set = empty.sase_block.set().expect("set");
    assert_eq!(empty_set.machine.name(), Some("apollo"));
    assert!(empty_set.payload.trim().is_empty());
    let ed_empty = edit_sase("@work Fix preview\n```sase @apollo\n```");
    assert!(
        !ed_empty.items[0].needs.contains(&Need::SasePayload),
        "{:?}",
        ed_empty.items[0].needs
    );

    let err = exec_sase_coded("@work Fix preview\n```sase extra\n#plan\n```")
        .expect_err("invalid opener");
    assert_eq!(err.code, Some("invalid_sase_opener"), "{err:?}");
    let ed = edit_sase("@work Fix preview\n```sase extra\n#plan\n```");
    assert!(
        ed.items[0]
            .diagnostics
            .iter()
            .any(|diag| diag.code == "invalid_sase_opener"),
        "{:?}",
        ed.items[0].diagnostics
    );
}

#[test]
fn the_machine_slot_is_the_word_glued_to_an_inline_marker() {
    use super::super::sase_block::machine_slot_at;

    let slot = |marked: &str| {
        let cursor = marked.find('|').expect("caret");
        let raw = marked.replacen('|', "", 1);
        machine_slot_at(&raw, cursor)
            .map(|slot| (raw[slot.start..slot.end].to_string(), slot.start))
    };
    for (marked, word, start) in [
        ("Fix %sase:|", "", 10),
        ("Fix %sase:| #plan", "", 10),
        ("Fix %sase:ap|", "ap", 10),
        ("Fix %sase:|apollo #plan", "apollo", 10),
        ("Fix %sase:|\r\n- note", "", 10),
        ("One %sase:\n\nTwo %sase:a|", "a", 22),
    ] {
        assert_eq!(slot(marked), Some((word.to_string(), start)), "{marked:?}");
    }
    for marked in [
        "Fix %sase|:",
        "Fix %sase: |",
        "Fix %sase:|#plan",
        "Fix \\%sase:|",
        "Fix\n```sase\n%sase:|\n```",
        "Fix %sase\n|",
    ] {
        assert_eq!(slot(marked), None, "{marked:?}");
    }
}

#[test]
fn masking_blanks_only_inline_recipes_and_keeps_every_offset() {
    use super::super::sase_block::mask_inline_tails;

    for (raw, want) in [
        ("Fix sink", "Fix sink".to_string()),
        ("Fix %sase:mac Dö", format!("Fix {}", " ".repeat(13))),
        (
            "Ö one %sase: ☃\r\n- two\r\n\r\nThree %sase:a b\n",
            format!(
                "Ö one {}\r\n- two\r\n\r\nThree {}\n",
                " ".repeat(10),
                " ".repeat(9)
            ),
        ),
        ("Fix %sase! now", "Fix %sase! now".to_string()),
        ("Fix `%sase: x` now", "Fix `%sase: x` now".to_string()),
        (
            "Fix [[a %sase: x]] now",
            "Fix [[a %sase: x]] now".to_string(),
        ),
    ] {
        let masked = mask_inline_tails(raw);
        assert_eq!(masked, want, "{raw:?}");
        assert_eq!(masked.len(), raw.len(), "{raw:?}");
    }
}

#[test]
fn an_edit_stops_before_the_recipe_and_its_separator() {
    use super::super::sase_block::edit_range_before_tail;

    let raw = "One\nFix it  %sase:mac keep";
    let limit = raw.find("  %sase:").unwrap();
    for (range, cursor, want) in [
        // An edit clear of the recipe is unchanged.
        ((4, 7), 7, Some((4, 7))),
        ((0, 3), 3, Some((0, 3))),
        ((8, raw.len()), limit, Some((8, limit))),
        // A caret in the separator stays covered; one space survives.
        ((8, raw.len()), limit + 1, Some((8, limit + 1))),
        ((limit + 2, raw.len()), limit, Some((limit, limit))),
        ((limit + 5, limit + 8), limit, None),
    ] {
        assert_eq!(edit_range_before_tail(raw, range, cursor), want);
    }
}

#[test]
fn recipe_line_positions_indentations_line_endings_and_bulk_items() {
    // Above, between, and below bullets, requirements, and drawers; column 0,
    // deeper spaces, and tabs; LF, CRLF, and bare CR; second item in bulk draft.
    for (label, raw) in [
        ("above notes", "@work Fix\n  %sase: #plan\n- note\n- [ ] req\n- **NOTES**\n  - detail"),
        ("between notes and req", "@work Fix\n- note\n  %sase: #plan\n- [ ] req"),
        ("below drawer", "@work Fix\n- **NOTES**\n  - detail\n  %sase: #plan"),
        ("column zero", "@work Fix\n%sase: #plan\n- note"),
        ("deep spaces", "@work Fix\n      %sase: #plan\n- note"),
        ("tab indent", "@work Fix\n\t%sase: #plan\n- note"),
        ("crlf", "@work Fix\r\n  %sase: #plan\r\n- note\r\n"),
        ("bare cr", "@work Fix\r  %sase: #plan\r- note"),
        ("second item", "First task\n\n@work Fix\n  %sase: #plan\n- note"),
        (
            "list item with recipe",
            "@work\n- First\n  %sase: #plan\n  - note\n- Second\n  %sase: #check",
        ),
    ] {
        let parsed = edit_sase(raw);
        let item = parsed.items.last().expect(label);
        assert!(
            item.diagnostics.is_empty(),
            "{label}: unexpected diagnostics {:?}",
            item.diagnostics
        );
        let set = item.sase_block.set().unwrap_or_else(|| {
            panic!("{label}: expected set recipe, got {:?}", item.sase_block)
        });
        assert_eq!(set.syntax, SaseBlockSyntax::InlineTail, "{label}");
        assert!(set.closed, "{label}");
        assert_eq!(set.payload_lines.len(), 1, "{label}");
        let payload = &raw[set.payload_lines[0].start..set.payload_lines[0].end];
        assert!(payload == "#plan" || payload == "#check", "{label}: {payload:?}");
        // Directive span covers `%sase:`, payload span covers payload only.
        assert!(
            item.spans.iter().any(|span| {
                span.kind == SpanKind::Directive
                    && &raw[span.start..span.end] == "%sase:"
            }),
            "{label}: {:?}",
            item.spans
        );
        let exec =
            exec_sase_draft(raw).unwrap_or_else(|e| panic!("{label}: {e}"));
        let exec_item = exec.items.last().expect(label);
        assert!(exec_item.parsed.sase_block.set().is_some(), "{label}");
    }

    // Template with a recipe line keeps the recipe attached to its template item.
    let template_raw =
        "Task {0} %t\n  %sase: #plan {0}\n- note {0}\n\nalpha\nbeta";
    let analysis = super::super::template::analyze(template_raw);
    assert!(analysis.directive.is_some(), "{analysis:?}");
    assert_eq!(analysis.rows.len(), 2, "{analysis:?}");
    let expanded = super::super::template::expand(template_raw)
        .expect("template with recipe line expands")
        .expect("template expansion");
    assert_eq!(
        expanded.text,
        "Task alpha\n  %sase: #plan alpha\n- note alpha\n\nTask beta\n  %sase: #plan beta\n- note beta\n"
    );
}

#[test]
fn recipe_line_refusals_and_bullet_diagnostic_rewrite() {
    // `- %sase: …` child bullet gets a diagnostic rewrite replacing only the
    // bullet prefix (and leading indent) with recipe indentation, preserving
    // every byte of the marker and payload.
    for (raw, expected_fixed) in [
        ("Fix it\n- %sase: #plan", "Fix it\n  %sase: #plan"),
        (
            "Fix it\n* %sase: #plan\n- note",
            "Fix it\n  %sase: #plan\n- note",
        ),
        (
            "Fix it\n+ %sase:apollo #plan",
            "Fix it\n  %sase:apollo #plan",
        ),
        ("Fix it\n  - %sase: #plan", "Fix it\n  %sase: #plan"),
        ("@work+id\n- %sase!", "@work+id\n  %sase!"),
        (
            "@work\n- First\n  - %sase: #plan",
            "@work\n- First\n  %sase: #plan",
        ),
    ] {
        let ed = edit_sase(raw);
        let diag = ed
            .diagnostics
            .iter()
            .find(|diag| diag.code == "invalid_sase_block")
            .unwrap_or_else(|| {
                panic!("expected invalid_sase_block in {raw:?}")
            });
        let rewrite = diag.rewrite.as_ref().unwrap_or_else(|| {
            panic!("expected diagnostic rewrite for {raw:?}: {diag:?}")
        });
        assert_eq!(rewrite.label, "Make recipe line", "{raw:?}");
        let mut fixed = raw.to_string();
        fixed.replace_range(rewrite.start..rewrite.end, &rewrite.replacement);
        assert_eq!(fixed, expected_fixed, "{raw:?}");
        // Applying the rewrite yields a valid parse with zero diagnostics.
        let fixed_ed = edit_sase(&fixed);
        assert!(
            fixed_ed.diagnostics.is_empty(),
            "{raw:?} -> {fixed:?}: {:?}",
            fixed_ed.diagnostics
        );
        // Execution also refuses the bullet form with invalid_sase_block.
        let err = exec_sase_coded(raw).expect_err(raw);
        assert_eq!(err.code, Some("invalid_sase_block"), "{raw:?}");
    }

    // Never offer a bullet-stripping rewrite on a first-level `@route` list
    // bullet, or on a child line carrying a tag or prose before the marker.
    let list_first = edit_sase("@work\n- %sase: #plan");
    assert!(
        list_first
            .diagnostics
            .iter()
            .all(|diag| diag.rewrite.is_none()),
        "must not offer bullet-stripping rewrite on first-level list bullet: {:?}",
        list_first.diagnostics
    );
    assert!(exec_sase_coded("@work\n- %sase: #plan").is_err());

    for raw in [
        "Fix it\n- %o:agent %sase: #plan",
        "Fix it\n- note %sase: #plan",
    ] {
        let ed = edit_sase(raw);
        let diag = ed
            .diagnostics
            .iter()
            .find(|diag| diag.code == "invalid_sase_block")
            .unwrap_or_else(|| {
                panic!("expected invalid_sase_block in {raw:?}")
            });
        assert!(
            diag.rewrite.is_none(),
            "must not offer rewrite for {raw:?}: {diag:?}"
        );
        let err = exec_sase_coded(raw).expect_err(raw);
        assert_eq!(err.code, Some("invalid_sase_block"), "{raw:?}");
    }

    // Two recipes, recipe line + fence, orphan after blank line, and recipe
    // line directly under a bare `@work` header are all refused.
    for (raw, expected_code) in [
        ("Fix it %sase: #one\n  %sase: #two", "duplicate_sase_block"),
        (
            "Fix it\n  %sase: #one\n  %sase: #two",
            "duplicate_sase_block",
        ),
        ("Fix it\n  %sase: #one\n  %sase!", "duplicate_sase_block"),
        (
            "Fix it\n  %sase: #one\n```sase\n#two\n```",
            "duplicate_sase_block",
        ),
        ("Fix it\n\n  %sase: #plan", "invalid_sase_block"),
        ("  %sase: #plan", "invalid_sase_block"),
        ("  %sase!", "misplaced_sase_clear"),
        ("@work\n  %sase: #plan", "invalid_sase_block"),
    ] {
        let ed = edit_sase(raw);
        assert!(
            ed.diagnostics.iter().any(|diag| diag.code == expected_code),
            "{raw:?}: {:?}",
            ed.diagnostics
        );
        let err = exec_sase_coded(raw).expect_err(raw);
        assert_eq!(err.code, Some(expected_code), "{raw:?}");
    }
}

#[test]
fn rewrites_below_recipe_line_stay_attached_and_indentation_stays_inert() {
    use super::super::rewrite::{rewrite_draft, RewriteRule};
    use super::super::sase_block::cursor_in_sase_block;

    // Requirement (`- [ `) and drawer (`- *`) rewrites below a recipe line
    // still see the parent task (masked view does not split the item).
    let req_raw = "Fix it\n  %sase: #plan\n- [ ";
    let req_rw = rewrite_draft(req_raw, Some(req_raw.len()));
    assert_eq!(
        req_rw.rule,
        Some(RewriteRule::ExpandReqMarker),
        "{req_rw:?}"
    );
    assert_eq!(req_rw.text, "Fix it\n  %sase: #plan\n- [ ] ");

    let drawer_raw = "Fix it\n  %sase: #plan\n- *";
    let drawer_rw = rewrite_draft(drawer_raw, Some(drawer_raw.len()));
    assert_eq!(
        drawer_rw.rule,
        Some(RewriteRule::ExpandDrawerMarker),
        "{drawer_rw:?}"
    );
    assert_eq!(drawer_rw.text, "Fix it\n  %sase: #plan\n- ****");

    // Caret in indentation before a lifted recipe marker is inert for rewrites.
    for raw in [
        "Fix it\n  %sase: #plan",
        "Fix it\n  %sase!",
        "Fix it\n  %sa",
    ] {
        let indent_start = raw.find('\n').unwrap() + 1;
        assert!(cursor_in_sase_block(raw, indent_start), "{raw:?}");
        assert!(cursor_in_sase_block(raw, indent_start + 1), "{raw:?}");
        let rw = rewrite_draft(raw, Some(indent_start + 1));
        assert_eq!(rw.rule, None, "{raw:?}");
    }
}

#[test]
fn global_destination_keeps_unfinished_recipe_needs() {
    for (label, global_raw, local_raw) in [
        ("incomplete %sa", "Fix @@work %sa", "Fix @work %sa"),
        (
            "inherited %sa",
            "One @@work\n\nFix %sa",
            "One @work\n\nFix @work %sa",
        ),
        ("empty %sase:", "Fix @@work %sase:", "Fix @work %sase:"),
        (
            "inherited %sase:",
            "One @@work\n\nFix %sase:",
            "One @work\n\nFix @work %sase:",
        ),
        (
            "unfinished type and %sase:",
            "Fix @@work # %sase:",
            "Fix @work # %sase:",
        ),
        (
            "unfinished dep and %sase:",
            "Fix @@work & %sase:",
            "Fix @work & %sase:",
        ),
        (
            "unclosed fence",
            "Fix @@work\n```sase\n#plan",
            "Fix @work\n```sase\n#plan",
        ),
    ] {
        let global = edit_sase(global_raw);
        let local = edit_sase(local_raw);
        let global_item = global.items.last().expect(label);
        let local_item = local.items.last().expect(label);
        assert_eq!(global_item.mode, local_item.mode, "{label}: {global:?}");
        assert_eq!(
            global_item.mode,
            EditorMode::Incomplete,
            "{label}: {global:?}"
        );
        assert_eq!(
            global_item.needs, local_item.needs,
            "{label}: global={:?} local={:?}",
            global_item.needs, local_item.needs
        );
        assert_eq!(
            global_item.route.as_deref(),
            Some("work"),
            "{label}: {global:?}"
        );
    }

    // Bare `@@` still needs a route first, ahead of the item's own recipe need.
    let bare_global = edit_sase("Fix %sa\n\n@@");
    assert_eq!(bare_global.items[0].mode, EditorMode::Incomplete);
    assert_eq!(bare_global.items[0].route, None);
    assert_eq!(
        bare_global.items[0].needs,
        vec![Need::Route, Need::SaseBlock]
    );

    // Dependency target routing still updates alongside a recipe need.
    let with_dep = edit_sase("Fix @@work &other:id %sase:");
    assert_eq!(with_dep.items[0].mode, EditorMode::Incomplete);
    assert_eq!(with_dep.items[0].route.as_deref(), Some("work"));
    assert_eq!(with_dep.items[0].needs, vec![Need::SasePayload]);
    let target = with_dep.items[0]
        .dependency_target
        .as_ref()
        .expect("dependency target");
    assert_eq!(target.route.as_deref(), Some("work"));
    assert!(target.inherited);

    // A complete recipe under `@@work` inherits the route and needs nothing.
    for complete_raw in [
        "Fix @@work %sase: #plan",
        "One @@work\n\nFix\n  %sase: #plan",
    ] {
        let parsed = edit_sase(complete_raw);
        let item = parsed.items.last().expect(complete_raw);
        assert_eq!(item.mode, EditorMode::Task, "{complete_raw}");
        assert_eq!(item.route.as_deref(), Some("work"), "{complete_raw}");
        assert!(item.needs.is_empty(), "{complete_raw}: {:?}", item.needs);
    }
}

#[test]
fn auto_is_a_machine_request_only_in_the_machine_slot() {
    let config = crate::native::config::agents::parse_agents_config(
        "agents:\n  capacity_pacing: true\n  machines:\n    - {name: apollo, label: server, color: orange}\n",
        std::path::Path::new("config.yml"),
    ).unwrap();
    let editor = EditorParseOptions {
        agents: Some(&config),
        ..sase_editor_options()
    };
    for (raw, payload) in [
        ("Fix %sase:AuTo", ""),
        ("Fix %sase:auto  #plan", " #plan"),
        ("Fix\r\n  %sase:AUTO #plan\r\n", "#plan"),
        ("Fix\n```sase @AuTo\n#plan\n```", "#plan"),
        ("Fix\n```sase @auto\n```", ""),
        ("@work+ex %sase:auto", ""),
        ("Fix %sase: auto #plan", "auto #plan"),
    ] {
        let expected = if raw.contains("%sase: ") {
            SaseMachine::Unnamed
        } else {
            SaseMachine::Auto
        };
        let parsed = parse_capture_text_with_options(
            raw,
            None,
            None,
            &editor.unforced_capture(),
        )
        .unwrap_or_else(|error| panic!("{raw}: {error}"));
        let set = parsed.sase_block.set().unwrap();
        assert_eq!(set.machine, expected, "{raw}");
        assert_eq!(set.payload, payload, "{raw}");
        let live = parse_for_editor_with(raw, &editor);
        assert!(live.diagnostics.is_empty(), "{raw}: {:?}", live.diagnostics);
        assert!(!live.items[0].needs.contains(&Need::SasePayload), "{raw}");
        assert_eq!(
            live.items[0].sase_block.set().unwrap().machine,
            expected,
            "{raw}"
        );
    }
    for raw in ["Fix %sase:auto", "Fix\n```sase @AUTO\n```"] {
        let error = exec_sase_coded(raw).expect_err(raw);
        assert_eq!(error.code, Some("capacity_pacing_off"));
        assert!(error.message.contains("agents.capacity_pacing"));
    }
}
