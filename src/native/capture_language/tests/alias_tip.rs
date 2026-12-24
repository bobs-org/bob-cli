//! The typing-tip reverse check: positive rows, a negative corpus, and the
//! fixture coverage that keeps every alias id classified and exercised.

use std::collections::BTreeSet;

use super::*;

/// One forward fixture per alias id: typing the unshifted key at the end of
/// `raw` fires exactly that alias. Every positive fixture also runs the
/// reverse check through `assert_alias_applied`.
const FORWARD_FIXTURES: &[(&str, AliasId)] = &[
    ("Buy milk .", AliasId::RouteAfterText),
    (".", AliasId::RouteItemStart),
    ("/", AliasId::HashItemStart),
    ("Buy milk /", AliasId::HashMenu),
    ("Buy milk \\", AliasId::DirectiveMenu),
    ("\\", AliasId::DirectiveMenu),
    ("@errands.", AliasId::BlockIdAfterRoute),
    ("@errands;", AliasId::LinkAfterRoute),
    (";", AliasId::TaskLinkItem),
    ("@cash^goog-exit@\n- .", AliasId::MoveBulletCaret),
    ("@cash:goog-exit@\n- ;", AliasId::MoveBulletColon),
    ("Buy milk %o;", AliasId::TaskTagColon),
    ("%o;", AliasId::TaskTagColon),
    ("@cash,", AliasId::ParentTask),
    ("Buy milk ,", AliasId::ParentTask),
    ("Fix it =", AliasId::Relation),
    ("@home .", AliasId::Dependency),
    ("Buy milk ;", AliasId::BlockedTask),
    // Untipped ids still need a stamped forward fixture.
    ("Fix it ~=", AliasId::RelationFlip),
    ("Fix it ~~=", AliasId::RelationFlip),
    ("@cash^goog-exit@\n- ^.", AliasId::MoveChoice),
    ("@cash+goog-exit,", AliasId::NextParent),
    ("Create task < @cash+line,", AliasId::NextParent),
    ("x=2-", AliasId::PastSegment),
    ("x=build1.", AliasId::PastSegment),
    ("x\n- .", AliasId::WorkLogStar),
    ("xx", AliasId::CloseComplete),
    ("xs", AliasId::ClosePark),
];

#[test]
fn every_alias_id_has_a_stamped_forward_fixture() {
    let mut seen = BTreeSet::new();
    for (raw, id) in FORWARD_FIXTURES {
        let rewrite = rewrite_draft(raw, Some(raw.len()));
        assert_eq!(assert_alias_applied(raw, &rewrite), *id, "{raw:?}");
        seen.insert(id.code());
    }
    // `record_ref` needs a record policy, so its forward fixture runs with
    // an album policy instead of the default no-policy rewrite, and its tip
    // is proved with the same policy (the default no-policy tip would prove
    // `parent_task` instead).
    {
        let policy = test_record_policy();
        let policies = RewritePolicies {
            notebook: None,
            record: Some(&policy),
            task_tags: None,
        };
        let raw = "@eat/nagi\n- note ,";
        let rewrite = rewrite_draft_with(raw, Some(raw.len()), policies);
        assert_eq!(
            rewrite.rule,
            Some(RewriteRule::ExpandSigilAlias),
            "{raw:?}"
        );
        let stamp = rewrite.alias.as_ref().expect("record_ref stamp");
        assert_eq!(stamp.id, AliasId::RecordRef, "{raw:?}");
        let cursor = rewrite.cursor.expect("record_ref cursor");
        let tip = sigil_alias_tip_with(&rewrite.text, cursor, policies)
            .expect("record_ref tip");
        assert_eq!(tip.id, AliasId::RecordRef, "{raw:?}");
        assert_eq!(tip.sigil, '+', "{raw:?}");
        assert!(tip.keys.contains(&",".to_string()), "{raw:?}: {tip:?}");
        assert_eq!(tip.range, (cursor - 1, cursor), "{raw:?}");
        seen.insert(AliasId::RecordRef.code());
    }
    for id in AliasId::ALL {
        assert!(seen.contains(id.code()), "no forward fixture for {id:?}");
    }
}

fn test_record_policy() -> RecordRoutePolicy {
    RecordRoutePolicy::absent().insert_route(
        "eat".to_owned(),
        PerRouteDecision::AlbumValid {
            record_type: crate::native::records::schema::RecordType {
                id: "restaurant".to_string(),
                dir: "eat".to_string(),
                label: "Restaurant".to_string(),
                emoji: None,
                parent: None,
                dated_notes: false,
                fields: Vec::new(),
                legacy: Vec::new(),
            },
            album: AlbumRouteMeta {
                stem: "eat".to_string(),
                title: "Eat".to_string(),
                owner: None,
                breadcrumb: Vec::new(),
            },
        },
    )
}

#[test]
fn alias_id_codes_are_unique_snake_case_wire_spellings() {
    let codes: BTreeSet<&str> =
        AliasId::ALL.iter().map(|id| id.code()).collect();
    assert_eq!(codes.len(), AliasId::ALL.len());
    for code in codes {
        assert!(
            code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{code}"
        );
    }
}

#[test]
fn the_tipped_classification_matches_the_v1_lessons() {
    let tipped: BTreeSet<&str> = AliasId::ALL
        .iter()
        .filter(|id| id.tipped())
        .map(|id| id.code())
        .collect();
    assert_eq!(
        tipped,
        BTreeSet::from([
            "route_after_text",
            "route_item_start",
            "hash_menu",
            "hash_item_start",
            "directive_menu",
            "block_id_after_route",
            "link_after_route",
            "task_link_item",
            "move_bullet_caret",
            "move_bullet_colon",
            "task_tag_colon",
            "parent_task",
            "record_ref",
            "relation",
            "dependency",
            "blocked_task",
        ])
    );
}

fn tip_at_end(raw: &str) -> Option<SigilAliasTip> {
    sigil_alias_tip_with(raw, raw.len(), RewritePolicies::default())
}

#[test]
fn sigil_alias_tip_proves_each_positive_row() {
    for (raw, id, keys, sigil, position) in [
        (
            "Buy milk @",
            AliasId::RouteAfterText,
            &["."][..],
            '@',
            Some("after a word"),
        ),
        (
            "- [ ] Buy @",
            AliasId::RouteAfterText,
            &["."],
            '@',
            Some("after a word"),
        ),
        (
            "@errands^",
            AliasId::BlockIdAfterRoute,
            &["."],
            '^',
            Some("right after a route"),
        ),
        (
            "@errands:",
            AliasId::LinkAfterRoute,
            &[";"],
            ':',
            Some("right after a route"),
        ),
        (
            ":",
            AliasId::TaskLinkItem,
            &[";"],
            ':',
            Some("at an item start"),
        ),
        (
            "@cash^goog-exit@\n- ^",
            AliasId::MoveBulletCaret,
            &["."],
            '^',
            Some("on a move bullet"),
        ),
        (
            "@cash:goog-exit@\n- :",
            AliasId::MoveBulletColon,
            &[";"],
            ':',
            Some("on a move bullet"),
        ),
        (
            "Buy milk %o:",
            AliasId::TaskTagColon,
            &[";"],
            ':',
            Some("right after %o"),
        ),
        (
            "@cash+",
            AliasId::ParentTask,
            &[","],
            '+',
            Some("right after a route"),
        ),
        (
            "Buy milk +",
            AliasId::ParentTask,
            &[","],
            '+',
            Some("after a word"),
        ),
        (
            "Buy milk #",
            AliasId::HashMenu,
            &["/"],
            '#',
            Some("after a word"),
        ),
        (
            "#",
            AliasId::HashItemStart,
            &["/"],
            '#',
            Some("at an item start"),
        ),
        (
            "Buy milk\n\n#",
            AliasId::HashItemStart,
            &["/"],
            '#',
            Some("at an item start"),
        ),
        (
            "@",
            AliasId::RouteItemStart,
            &["."],
            '@',
            Some("at an item start"),
        ),
        (
            "Buy milk\n\n@",
            AliasId::RouteItemStart,
            &["."],
            '@',
            Some("at an item start"),
        ),
        (
            "@errands#",
            AliasId::HashMenu,
            &["/"],
            '#',
            Some("right after a route"),
        ),
        (
            "Buy milk %",
            AliasId::DirectiveMenu,
            &["\\"],
            '%',
            Some("after a word"),
        ),
        (
            "x foo %",
            AliasId::DirectiveMenu,
            &["\\"],
            '%',
            Some("after a word"),
        ),
        (
            "%",
            AliasId::DirectiveMenu,
            &["\\"],
            '%',
            Some("at an item start"),
        ),
        (
            "Buy milk\n\n%",
            AliasId::DirectiveMenu,
            &["\\"],
            '%',
            Some("at an item start"),
        ),
        ("Buy milk\n%", AliasId::DirectiveMenu, &["\\"], '%', None),
        ("Buy milk\n- %", AliasId::DirectiveMenu, &["\\"], '%', None),
        (
            "Fix it ~",
            AliasId::Relation,
            &["="],
            '~',
            Some("after a word"),
        ),
        (
            "@home &",
            AliasId::Dependency,
            &["."],
            '&',
            Some("once routed"),
        ),
        (
            "@sase Buy milk &",
            AliasId::Dependency,
            &["."],
            '&',
            Some("once routed"),
        ),
        (
            "Buy milk @foo:bar &",
            AliasId::Dependency,
            &["."],
            '&',
            Some("once routed"),
        ),
        (
            "Buy milk *",
            AliasId::BlockedTask,
            &[";"],
            '*',
            Some("after a word"),
        ),
    ] {
        let tip = tip_at_end(raw).unwrap_or_else(|| panic!("{raw:?}: no tip"));
        assert_eq!(tip.id, id, "{raw:?}");
        assert_eq!(tip.keys, keys, "{raw:?}");
        assert_eq!(tip.sigil, sigil, "{raw:?}");
        assert_eq!(tip.position, position, "{raw:?}");
        assert_eq!(tip.range, (raw.len() - 1, raw.len()), "{raw:?}");
    }
}

#[test]
fn work_log_star_does_not_offer_a_typing_tip() {
    assert!(tip_at_end("x\n- *").is_none());
}

#[test]
fn item_start_at_teaches_dot_not_backslash() {
    let tip = tip_at_end("@").expect("item-start @ tip");
    assert_eq!(tip.id, AliasId::RouteItemStart);
    assert_eq!(tip.keys, ["."]);
    assert_eq!(tip.position, Some("at an item start"));
    let later = tip_at_end("Buy milk\n\n@").expect("later-item @ tip");
    assert_eq!(later.id, AliasId::RouteItemStart);
    assert_eq!(later.keys, ["."]);
}

#[test]
fn sigil_alias_tip_keeps_only_the_keys_the_forward_rewrite_accepts() {
    // `/` stays literal inside a `=` split and a wikilink note path, and
    // neither is an item start: no key would have typed `#` there, so no tip.
    for raw in ["=*fix#", "=#", "[[folder#"] {
        assert!(tip_at_end(raw).is_none(), "{raw:?}");
    }
}

#[test]
fn sigil_alias_tip_uses_the_forward_pipeline_for_a_spaced_next_parent() {
    // The glued `@cash+goog-exit,` -> ` +` next-parent alias is untipped, but
    // typing `,` after the existing space is the ordinary `parent_task`
    // alias, so the reverse check proves that true lesson instead.
    let tip = tip_at_end("@cash+goog-exit +").expect("parent task tip");
    assert_eq!(tip.id, AliasId::ParentTask);
    assert_eq!(tip.keys, [","]);
    assert_eq!(tip.position, Some("after a word"));
}

#[test]
fn sigil_alias_tip_reports_utf8_byte_offsets() {
    let raw = "Caf\u{e9} run @";
    let tip = tip_at_end(raw).expect("utf-8 tip");
    assert_eq!(tip.id, AliasId::RouteAfterText);
    assert_eq!(raw.len(), 11);
    assert_eq!(tip.range, (10, 11));
    assert!(raw.is_char_boundary(tip.range.0));
    assert!(raw.is_char_boundary(tip.range.1));

    let multi = "\u{1f680} \u{e9} @";
    assert_eq!(tip_at_end(multi).expect("emoji tip").range.1, multi.len());
}

#[test]
fn sigil_alias_tip_only_looks_at_the_sigil_ending_at_the_cursor() {
    // A later line does not matter, but text after the sigil on its own line
    // is not something the forward alias fires on, so nothing is taught.
    let raw = "Buy milk @\nlater";
    let cursor = "Buy milk @".len();
    let tip = sigil_alias_tip_with(raw, cursor, RewritePolicies::default())
        .expect("tip before a later line");
    assert_eq!(tip.id, AliasId::RouteAfterText);
    assert_eq!(tip.range, (cursor - 1, cursor));
    assert!(sigil_alias_tip_with(
        "Buy milk @ later",
        cursor,
        RewritePolicies::default()
    )
    .is_none());
    assert!(
        sigil_alias_tip_with(raw, raw.len(), RewritePolicies::default())
            .is_none()
    );
    assert!(sigil_alias_tip_with(raw, 0, RewritePolicies::default()).is_none());
    assert!(
        sigil_alias_tip_with("Buy milk @", 99, RewritePolicies::default())
            .is_none()
    );
    // A cursor inside a multi-byte character is not a boundary.
    assert!(
        sigil_alias_tip_with("caf\u{e9}", 4, RewritePolicies::default())
            .is_none()
    );
}

#[test]
fn sigil_alias_tip_stays_silent_for_the_negative_corpus() {
    for (raw, cursor) in [
        ("- @", 3),
        ("- [ ] @", 7),
        ("@cash Buy milk @", 16),
        ("foo@", 4),
        ("Buy `x @", 8),
        ("See [[note @", 12),
        ("Buy milk\n#", 10),
        ("foo \\%", 6),
        ("=/", 2),
        ("[[folder/", 9),
        ("Buy #\"foo bar #", 15),
        ("Fix it ~~", 9),
        ("@cash^goog-exit@\n- ^^", 21),
        ("*", 1),
        ("!", 1),
        ("x*", 2),
        ("x!", 2),
        ("x=2~", 4),
        ("Buy milk &", 10),
        ("Buy milk @foo:bar @", 19),
        ("Buy milk .", 10),
        ("Buy milk", 8),
        // A `:` that is not the `%o:` prefix teaches nothing.
        ("Buy milk %o:ag:", 15),
        ("Buy milk \\%o:", 13),
        ("Buy milk 50%o:", 14),
        ("Buy milk %oa:", 13),
        // A template draft never rewrites, so it never teaches.
        ("Do work @file:{0}^ %t\n\nrow", "Do work @file:{0}^".len()),
    ] {
        assert!(raw.len() >= cursor, "{raw:?}");
        assert!(
            sigil_alias_tip_with(raw, cursor, RewritePolicies::default())
                .is_none(),
            "{raw:?}"
        );
    }
}

#[test]
fn sigil_alias_tip_covers_a_separated_type_title_suffix() {
    let raw = "# stranded title";
    let cursor = 1;
    let tip = sigil_alias_tip_with(raw, cursor, RewritePolicies::default())
        .expect(
            "the item-start slash remains available before a separated title",
        );
    assert_eq!(tip.id, AliasId::HashItemStart);
    assert_eq!(tip.range, (0, 1));
    assert_eq!(tip.keys, ["/"]);

    let mut typed = raw.to_string();
    typed.replace_range(tip.range.0..tip.range.1, &tip.keys[0]);
    let rewrite = rewrite_draft(&typed, Some(cursor));
    assert_eq!(rewrite.rule, Some(RewriteRule::ExpandSigilAlias));
    assert_eq!(rewrite.text, raw);
    assert_eq!(rewrite.cursor, Some(cursor));
}

#[test]
fn sigil_alias_tip_agrees_with_the_forward_rewrite_for_every_prefix() {
    // Whatever bob teaches must really work: swapping the first proved key in
    // and rewriting yields the draft again, byte for byte.
    for raw in [
        "Buy milk @",
        "@errands^",
        "@errands:",
        ":",
        "@cash+",
        "Buy milk #",
        "#",
        "@",
        "Buy milk\n\n@",
        "Buy milk %",
        "%",
        "Buy milk\n- %",
        "Fix it ~",
        "@home &",
        "Buy milk *",
        "@cash^goog-exit@\n- ^",
        "Buy milk %o:",
    ] {
        let tip = tip_at_end(raw).unwrap_or_else(|| panic!("{raw:?}: no tip"));
        let mut typed = raw.to_string();
        typed.replace_range(tip.range.0..tip.range.1, &tip.keys[0]);
        let rewrite = rewrite_draft(&typed, Some(raw.len()));
        assert_eq!(
            rewrite.rule,
            Some(RewriteRule::ExpandSigilAlias),
            "{raw:?}"
        );
        assert_eq!(rewrite.text, raw, "{raw:?}");
        assert_eq!(rewrite.cursor, Some(raw.len()), "{raw:?}");
    }
}

#[test]
fn sigil_alias_tip_stays_silent_for_an_album_hash() {
    let policy = RecordRoutePolicy::absent().insert_route(
        "eat".to_owned(),
        PerRouteDecision::AlbumValid {
            record_type: crate::native::records::schema::RecordType {
                id: "restaurant".to_string(),
                dir: "eat".to_string(),
                label: "Restaurant".to_string(),
                emoji: None,
                parent: None,
                dated_notes: false,
                fields: Vec::new(),
                legacy: Vec::new(),
            },
            album: AlbumRouteMeta {
                stem: "eat".to_string(),
                title: "Eat".to_string(),
                owner: None,
                breadcrumb: Vec::new(),
            },
        },
    );
    let policies = RewritePolicies {
        notebook: None,
        record: Some(&policy),
        task_tags: None,
    };
    assert!(
        sigil_alias_tip_with("@eat#", 5, policies).is_none(),
        "album @eat# must not teach /"
    );
    let tip = sigil_alias_tip_with("@dev#", 5, policies)
        .expect("non-album @dev# still teaches /");
    assert_eq!(tip.id, AliasId::HashMenu);
    assert_eq!(tip.keys, ["/"]);
}

#[test]
fn sigil_alias_tip_teaches_the_task_tag_colon_before_the_title() {
    let tip =
        sigil_alias_tip_with("%o: Buy milk", 3, RewritePolicies::default())
            .expect("leading %o: tip");
    assert_eq!(tip.id, AliasId::TaskTagColon);
    assert_eq!(tip.keys, [";"]);
    assert_eq!(tip.range, (2, 3));
    assert_eq!(tip.position, Some("right after %o"));
}
