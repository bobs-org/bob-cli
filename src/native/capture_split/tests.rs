use std::{collections::BTreeSet, path::Path};

use proptest::prelude::*;

use super::*;
use crate::native::{capture_parse::DraftReading, style::Styler};

/// Marks the caret in a draft and in what comes back.
const CARET: char = '‸';

fn run_split(marked: &str) -> Result<Split, Refusal> {
    let caret = marked.find(CARET).expect("a caret");
    let text = marked.replace(CARET, "");
    split(
        &text,
        caret,
        &ParseConfig::built_in(),
        Path::new("/nowhere"),
    )
}

fn marked(text: &str, cursor: usize) -> String {
    format!("{}{CARET}{}", &text[..cursor], &text[cursor..])
}

/// The two drafts of a split, each with its caret.
fn parts(draft: &str) -> (String, String) {
    let split = run_split(draft)
        .unwrap_or_else(|refusal| panic!("{draft:?} refused: {refusal:?}"));
    let rest = split.rest.expect("more than one item");
    (
        marked(&split.text, split.cursor),
        marked(&rest.text, rest.cursor),
    )
}

#[track_caller]
fn assert_parts(draft: &str, item: &str, rest: &str) {
    let found = parts(draft);
    assert_eq!(
        (found.0.as_str(), found.1.as_str()),
        (item, rest),
        "{draft:?}"
    );
}

#[track_caller]
fn assert_refused(draft: &str, code: Code, message: &str) {
    let refusal = match run_split(draft) {
        Err(refusal) => refusal,
        Ok(split) => panic!("{draft:?} split: {split:?}"),
    };
    assert_eq!(
        (refusal.code, refusal.message.as_str()),
        (code, message),
        "{draft:?}"
    );
}

#[test]
fn the_middle_item_leaves_with_one_blank_run() {
    let draft = "Buy milk @errands\n\nCall the b‸ank about the wire @cash %p1\n- ask for the reference number\n\nFix the bike @+";
    let split = run_split(draft).expect("splits");
    assert_eq!((split.count, split.context), (3, 0));
    assert_eq!(
        split.chosen,
        Chosen {
            index: 2,
            range: 19..88
        }
    );
    assert_parts(
        draft,
        "Call the b‸ank about the wire @cash %p1\n- ask for the reference number",
        "Buy milk @errands\n\nFix the bike @+‸",
    );
}

#[test]
fn the_first_and_last_items_leave_clean_edges() {
    assert_parts("O‸ne\n\nTwo\n\nThree\n", "O‸ne", "Two‸\n\nThree\n");
    assert_parts("One\n\nTwo\n\nThr‸ee\n", "Thr‸ee", "One\n\nTwo‸\n");
    assert_parts("One\n\n\nTw‸o\n\nThree", "Tw‸o", "One\n\n\nThree‸");
}

#[test]
fn one_item_passes_through_untouched() {
    for draft in [
        "  Buy milk‸ \n\n",
        "@@work\n‸\nBuy milk\n",
        "@@wo‸rk\nBuy milk",
        "@home\n- Buy‸ milk",
        "Buy {0} %t\n\n‸eggs",
    ] {
        let split = run_split(draft).expect("passes through");
        assert_eq!(marked(&split.text, split.cursor), draft);
        assert_eq!((split.count, split.context), (1, 0));
        assert_eq!(split.rest, None);
    }
}

#[test]
fn a_caret_between_items_means_the_one_above() {
    assert_parts("One\n‸\nTwo", "One‸", "Two‸");
    assert_parts("One\n\n\n‸\nTwo\n\nThree", "One‸", "Two‸\n\nThree");
    assert_parts("One\n\nTwo\n‸", "Two‸", "One‸\n");
    assert_parts("‸\nOne\n\nTwo", "‸One", "\nTwo‸");
}

#[test]
fn a_declaration_goes_along_and_stays() {
    assert_parts("@@work\n\nO‸ne\n\nTwo", "@@work\nO‸ne", "@@work\n\nTwo‸");
    assert_eq!(run_split("@@work\n\nO‸ne\n\nTwo").unwrap().context, 7);
}

#[test]
fn a_declaration_inside_the_item_is_repeated_for_the_rest() {
    assert_parts("O‸ne @@work\n\nTwo", "O‸ne @@work", "@@work\nTwo‸");
    assert_parts(
        "One\n@@work\n- chi‸ld\n\nTwo",
        "One\n@@work\n- chi‸ld",
        "@@work\nTwo‸",
    );
}

#[test]
fn a_list_bullet_takes_its_header() {
    assert_parts(
        "@home\n- One\n- T‸wo\n\t- detail\n- Three",
        "@home\n- T‸wo\n\t- detail",
        "@home\n- One\n- Three‸",
    );
    assert_parts(
        "Zero\n\n@home#Ideas\n- O‸ne\n\nTwo",
        "@home#Ideas\n- O‸ne",
        "Zero\n\nTwo‸",
    );
    assert_parts(
        "@@work\n\n@home\n- O‸ne\n- Two",
        "@@work\n@home\n- O‸ne",
        "@@work\n\n@home\n- Two‸",
    );
}

#[test]
fn another_lists_empty_bullets_are_untouched() {
    assert_parts(
        "@home\n- O‸ne\n@work\n- \n- Two",
        "@home\n- O‸ne",
        "@work\n- \n- Two‸",
    );
}

#[test]
fn links_and_operators_leave_alone() {
    assert_parts(
        "https://a.example/x\nhttps://b.exa‸mple/y\nhttps://c.example/z",
        "https://b.exa‸mple/y",
        "https://a.example/x\nhttps://c.example/z‸",
    );
    assert_parts("‸+2 x", "‸+2", "x‸");
    // At the start of the next token the caret is on that token.
    assert_eq!(
        run_split("+2 ‸x").map_err(|it| it.code),
        Err(Code::Order),
        "closing before the shift would swap them"
    );
    assert_parts("+2‸ x\n\nBuy milk", "+2‸", "x‸\n\nBuy milk");
}

#[test]
fn a_template_row_takes_the_template() {
    assert_parts(
        "Buy {0} from {1} %t\n- soon\n\nmilk shop\n\"green e‸ggs\" farm\ntea shop",
        "Buy {0} from {1} %t\n- soon\n\n\"green e‸ggs\" farm",
        "Buy {0} from {1} %t\n- soon\n\nmilk shop\ntea shop‸",
    );
    assert_eq!(
        run_split("Buy {0} %t\n\nm‸ilk\neggs").unwrap().count,
        2,
        "only rows count"
    );
}

#[test]
fn template_values_on_one_line_have_distinct_ranges() {
    assert_parts(
        "Buy {0} %t\n\nmilk ‸ \"green eggs\" tea",
        "Buy {0} %t\n\nmilk‸",
        "Buy {0} %t\n\n\"green eggs\"‸ tea",
    );
    assert_parts(
        "Buy {0} %t\n\nmilk  ‸\"green eggs\" tea",
        "Buy {0} %t\n\n‸\"green eggs\"",
        "Buy {0} %t\n\nmilk  tea‸",
    );
}

#[test]
fn shared_lines_are_not_items() {
    assert_refused(
        "@@wo‸rk\n\nOne\n\nTwo",
        Code::NoItem,
        "That line says where captures go. Move the caret to a capture.",
    );
    assert_refused(
        "One\n@@wo‸rk\n- child\n\nTwo",
        Code::NoItem,
        "That line says where captures go. Move the caret to a capture.",
    );
    assert_refused(
        "@ho‸me\n- One\n- Two",
        Code::NoItem,
        "That line heads a list. Move the caret to one of its bullets.",
    );
    assert_refused(
        "Buy {0}‸ %t\n\nmilk\neggs",
        Code::NoItem,
        "That is the template. Move the caret to one of its rows.",
    );
    assert_refused(
        "Buy {0}‸ %t",
        Code::NoItem,
        "This template has no rows to capture yet.",
    );
    assert_refused(
        "@@work‸",
        Code::NoItem,
        "There is no capture in this draft yet.",
    );
}

#[test]
fn a_lone_header_is_an_item() {
    assert_parts("One\n\n@ho‸me", "@ho‸me", "One‸");
}

#[test]
fn every_other_byte_stays_as_typed() {
    assert_parts(
        "@@work\r\n\r\nCafé 🍏\r\n- naïve‸\r\n\r\n  Zwei  \r\n\r\n",
        "@@work\r\nCafé 🍏\r\n- naïve‸",
        "@@work\r\n\r\n  Zwei  ‸\r\n\r\n",
    );
}

#[test]
fn a_sase_block_travels_whole() {
    assert_parts(
        "Fix it @work:fix\n```sase\n#plan\n\nlong‸ prompt\n```\n\nTwo",
        "Fix it @work:fix\n```sase\n#plan\n\nlong‸ prompt\n```",
        "Two‸",
    );
}

#[test]
fn a_sase_line_travels_whole() {
    assert_parts(
        "Fix it @work\n  %sase: #plan lo‸ng prompt\n\nTwo",
        "Fix it @work\n  %sase: #plan lo‸ng prompt",
        "Two‸",
    );
    assert_parts(
        "Fix i‸t @work\n  %sase: mention [[work#^b]]\n\nBuild @work^b",
        "Fix i‸t @work\n  %sase: mention [[work#^b]]",
        "Build @work^b‸",
    );
    // The recipe's line number changes in both drafts.
    assert_parts(
        "One\n\nTwo\n\nFix i‸t @work\n- a note\n  %sase: #plan",
        "Fix i‸t @work\n- a note\n  %sase: #plan",
        "One\n\nTwo‸",
    );
    assert_parts(
        "O‸ne\n\nFix it @work\n  %sase: #plan",
        "O‸ne",
        "Fix it @work\n  %sase: #plan‸",
    );
    assert_parts(
        "One\n\nFix i‸t @work %sase: #plan\n\nTwo",
        "Fix i‸t @work %sase: #plan",
        "One\n\nTwo‸",
    );
    assert_parts(
        "@home\n- One\n- T‸wo\n\t%sase: #plan\n- Three\n\t%sase: #fix",
        "@home\n- T‸wo\n\t%sase: #plan",
        "@home\n- One\n- Three\n\t%sase: #fix‸",
    );
}

#[test]
fn a_task_for_several_routes_counts_once() {
    assert_parts(
        "One\n\nCal‸l Ann @home @work\n\nTwo",
        "Cal‸l Ann @home @work",
        "One\n\nTwo‸",
    );
}

#[test]
fn an_unfinished_neighbour_or_item_still_splits() {
    assert_parts("O‸ne\n\nTwo @work+", "O‸ne", "Two @work+‸");
    assert_parts("One\n\nTwo @work+‸", "Two @work+‸", "One‸");
}

#[test]
fn items_that_name_each_other_stay_together() {
    let one = "Capture both together.";
    for (draft, why) in [
        ("Buy th‸e tire\n\nFix the bike &-", "“Fix the bike” waits on this one (&-)."),
        ("Buy the tire\n\nFix th‸e bike &-", "This one waits on “Buy the tire” (&-)."),
        ("Bui‸ld it @work^b\n\nShip it &^b", "“Ship it” waits on this one (&^b)."),
        ("Bui‸ld it\n\nShip it *-", "This one waits on “Ship it” (*-)."),
        ("Build it\n\nShip‸ it *-", "“Build it” waits on this one (*-)."),
        ("Bui‸ld it\n\nShip it ~-", "“Ship it” links to this one (~-)."),
        ("Build it\n\nShip‸ it ~~-", "This one links to “Build it” (~~-)."),
        (
            "Bui‸ld @work^build\n\nDeploy &work:build",
            "“Deploy” uses work:build, which this one creates.",
        ),
        (
            "Build @work^build\n\nDepl‸oy &work:build",
            "This one uses work:build, which “Build” creates.",
        ),
        (
            "Bui‸ld @work^build\n\nSee [[work#^build]] later",
            "“See [[work#^build]] later” uses work:build, which this one creates.",
        ),
        (
            "Pla‸n it @bob^trip@\n\nPack @bob_trip",
            "“Pack” uses bob_trip, which this one creates.",
        ),
    ] {
        assert_refused(draft, Code::Linked, &format!("{why} {one}"));
    }
}

#[test]
fn renumbered_survivors_keep_their_bindings() {
    assert_parts(
        "O‸ne\n\nBuild @work^b\n\nShip &^b",
        "O‸ne",
        "Build @work^b‸\n\nShip &^b",
    );
    assert_parts(
        "Build @work^b\n\nE‸lse\n\nShip &^b",
        "E‸lse",
        "Build @work^b\n\nShip &^b‸",
    );
}

#[test]
fn a_ledger_read_and_change_cannot_cross_even_with_an_unfinished_item() {
    for item in [
        "@work:fix",
        "@work+fix!",
        "@work",
        "Notes %n",
        "Fix @work:fix=x",
        "+2",
        "=",
    ] {
        for draft in [
            format!("x2\n\nUnfinished @work+\n\n‸{item}"),
            format!("{item}\n\nx2‸\n\nUnfinished @work+"),
        ] {
            assert_eq!(
                run_split(&draft).unwrap_err().code,
                Code::Order,
                "{draft:?}"
            );
        }
    }
}

#[test]
fn an_item_never_overtakes_a_change_it_shares() {
    assert_refused(
        "+2\n\nx‸",
        Code::Order,
        "Capture “+2” first: both may change today's Pomodoros.",
    );
    assert_refused(
        "Fix it ~work:foo|dup\n\nCall A‸nn &work:foo",
        Code::Order,
        "Capture “Fix it” first: both use work:foo.",
    );
    assert_refused(
        "@inbox\n\nBuy m‸ilk @inbox",
        Code::Order,
        "Capture “@inbox” first: one pulls tasks from inbox.",
    );
    assert_refused(
        "x=5\n\nx=1‸0",
        Code::Order,
        "This one is part of a run of x= sessions. Capture the run together.",
    );
    // What runs first anyway can go first.
    assert_parts("+‸2\n\nx", "+‸2", "x‸");
    // A plain task and the ledger never meet.
    assert_parts("x\n\nBuy m‸ilk", "Buy m‸ilk", "x‸");
}

#[test]
fn an_agent_task_cannot_cross_a_pomodoro_change() {
    let items = [
        ("@work^ship Sh‸ip it %o:agent", "Ship it"),
        ("@work^ship Sh‸ip it %o:AGENT", "Ship it"),
        ("@work^ship Sh‸ip it #agent", "Ship it #agent"),
        ("@work^ship Sh‸ip it\n- ask #agent", "Ship it"),
        ("@work+sh‸ip %o:agent", "@work+ship %o:agent"),
    ];
    for (marked, title) in items {
        let plain = marked.replace(CARET, "");
        assert_refused(
            &format!("=fix\n\n{marked}"),
            Code::Order,
            "Capture “=fix” first: both may change today's Pomodoros.",
        );
        assert_refused(
            &format!("{plain}\n\n=f‸ix"),
            Code::Order,
            &format!(
                "Capture “{title}” first: both may change today's Pomodoros."
            ),
        );
        // The upper item of either pair runs first anyway.
        assert_parts(
            &format!("=f‸ix\n\n{plain}"),
            "=f‸ix",
            &format!("{plain}‸"),
        );
        assert_parts(&format!("{marked}\n\n=fix"), marked, "=fix‸");
    }

    // Non-agent tags and SASE blocks on an existing task do not touch
    // Pomodoros, so they still split across a Pomodoro change.
    assert_parts("=fix\n\n@work+sh‸ip %o:off", "@work+sh‸ip %o:off", "=fix‸");
    assert_parts(
        "=fix\n\n@work+sh‸ip %sase: #plan",
        "@work+sh‸ip %sase: #plan",
        "=fix‸",
    );

    // Two agent items can still split: only their link order can differ.
    assert_parts(
        "@work^one One %o:agent\n\n@work^two T‸wo #agent",
        "@work^two T‸wo #agent",
        "@work^one One %o:agent‸",
    );
    assert_parts(
        "@work+one %o:agent\n\n@work+t‸wo %o:agent",
        "@work+t‸wo %o:agent",
        "@work+one %o:agent‸",
    );

    // An agent item beside plain text splits either way.
    assert_parts(
        "Buy milk\n\n@work^ship Sh‸ip it %o:agent",
        "@work^ship Sh‸ip it %o:agent",
        "Buy milk‸",
    );
    assert_parts(
        "@work^ship Ship it %o:agent\n\nBuy m‸ilk",
        "Buy m‸ilk",
        "@work^ship Ship it %o:agent‸",
    );
}

/// Sending the chosen item first would swap two changes to today.
#[track_caller]
fn assert_swaps_today(draft: &str) {
    let refusal = match run_split(draft) {
        Err(refusal) => refusal,
        Ok(split) => panic!("{draft:?} split: {split:?}"),
    };
    assert_eq!(refusal.code, Code::Order, "{draft:?}: {refusal:?}");
    assert!(
        refusal
            .message
            .ends_with(" first: both may change today's Pomodoros."),
        "{draft:?}: {refusal:?}"
    );
}

/// The second item of each order of a pair, with the caret at its end.
fn both_orders(one: &str, two: &str) -> [String; 2] {
    [
        format!("{one}\n\n{two}{CARET}"),
        format!("{two}\n\n{one}{CARET}"),
    ]
}

#[test]
fn a_capture_that_only_adds_to_today_leaves_in_any_order() {
    assert_parts(
        "foo @sase:foo\n\nbar @sase:bar ‸",
        "bar @sase:bar ‸",
        "foo @sase:foo‸",
    );
    assert_parts(
        "Fix the bike @+\n\nbar @sase:bar‸",
        "bar @sase:bar‸",
        "Fix the bike @+‸",
    );
    for add in [
        "Build @work:build",
        "Build @work:build #fix",
        "Build @work:build &work:prep",
        "Notes %n",
        "Trip @work:trip@",
        "Trip @work^trip@\n- Buy tickets :buy",
        "Later @work^later %z1500",
        "@work^ship Ship #agent",
        "Fix the bike @+",
        "Fix it @work:",
    ] {
        for draft in both_orders(add, "bar @sase:bar") {
            if let Err(refusal) = run_split(&draft) {
                panic!("{draft:?} refused: {refusal:?}");
            }
        }
        for draft in both_orders(add, "x2") {
            assert_swaps_today(&draft);
        }
    }
}

#[test]
fn a_change_to_today_never_trades_places_with_an_add() {
    for change in [
        // Sessions.
        "x",
        "x2",
        "=",
        "=fix",
        "+2",
        "++2",
        "=/fix",
        "=*fix#work",
        "x=5",
        "foo @work:foo=",
        "foo @work:foo=x",
        "^work:other=x2",
        // Tasks that exist already, and named destinations.
        "@work+fix",
        "@work+fix!",
        "@work+fix #fix",
        "@work+fix &work:prep",
        "!work:fix",
        "@work:fix",
        "^work:fix",
        "@work:fix %z1500",
        "@work:fix!",
        "Build @work:build#fix",
        "Note @work+fix #fix",
        "Note @work+fix &work:prep",
        "Note @work+fix @work+prep #fix",
        "Trip @work^trip@#fix\n- Buy tickets :buy",
        "Trip @work^trip@\n- :buy",
        "Trip @work^trip@\n- ^buy",
        "Trip @work^trip@\n- ^^",
        "Trip @work^trip@\n- :",
        "@work+foo > @home",
        "Title @work:new < @work+old",
        "@work",
        "Build *work:old",
        "Build ~work:old|dup",
        // Unfinished or wrong.
        "@",
        "x9q",
        "x *",
        "=fix~",
        "foo @work:foo=x1,",
        "Wait @work+fix*",
        "Note @work+fix #fix %",
        "Note @work+fix @work+prep &work:other %",
        "Build *",
        "Build ~work:old|",
    ] {
        for draft in both_orders(change, "bar @sase:bar") {
            assert_swaps_today(&draft);
        }
    }
}

#[test]
fn an_add_stays_put_while_a_later_item_can_tell_the_order() {
    let draft = "foo @sase:foo\n\nbar @sase:bar";
    let taking = |title: &str, below: &str| {
        format!("{draft}\n\n{below}").replacen(
            title,
            &format!("{title}{CARET}"),
            1,
        )
    };
    for reader in ["x!1", "=~2", "=", "other @work:other=x!1"] {
        for below in [reader.to_string(), format!("Buy milk\n\n{reader}")] {
            assert_refused(
                &taking("bar @sase:bar", &below),
                Code::Order,
                "Capture “foo” first: both may change today's Pomodoros.",
            );
            assert_parts(
                &taking("foo @sase:foo", &below),
                "foo @sase:foo‸",
                &format!("bar @sase:bar‸\n\n{below}"),
            );
        }
        // Nothing that reaches today is overtaken here.
        assert_parts(
            &format!("Buy milk\n\nbar @sase:bar‸\n\n{reader}"),
            "bar @sase:bar‸",
            &format!("Buy milk\n\n{reader}‸"),
        );
    }
    assert_parts(
        &taking("bar @sase:bar", "other @work:other"),
        "bar @sase:bar‸",
        "foo @sase:foo\n\nother @work:other‸",
    );
}

#[test]
fn a_plain_note_shares_its_task_but_not_today() {
    for draft in both_orders("@work:fix", "More @work+fix") {
        let refusal = run_split(&draft).unwrap_err();
        assert_eq!(refusal.code, Code::Order, "{draft:?}");
        assert!(
            refusal.message.ends_with("first: both use work:fix."),
            "{draft:?}: {refusal:?}"
        );
    }
    for draft in both_orders("More @work+fix", "x2") {
        if let Err(refusal) = run_split(&draft) {
            panic!("{draft:?} refused: {refusal:?}");
        }
    }
}

#[test]
fn a_close_that_holds_another_operator_is_refused() {
    assert_refused(
        "‸x =\n- 1 wired it",
        Code::NotExact,
        "This capture wraps around another one. Capture the whole draft.",
    );
}

#[test]
fn a_task_that_would_become_a_jump_is_refused() {
    for draft in ["@bob^p‸rj\n\nBuy milk", "Buy m‸ilk\n\n@bob^prj"] {
        let refusal = run_split(draft).expect_err("one side jumps");
        assert_eq!(refusal.code, Code::NotExact, "{draft:?}");
        assert!(refusal.message.ends_with("Capture the whole draft."));
        assert!(refusal.chosen.is_some());
    }
}

#[test]
fn replies_keep_their_shape() {
    let split = run_split("One\n\nT‸wo").unwrap();
    assert_eq!(
        cli::split_json(&split),
        serde_json::json!({
            "ok": true,
            "schema_version": 1,
            "grammar": crate::native::capture_language::GRAMMAR_REVISION,
            "count": 2,
            "item": {
                "index": 2,
                "range": { "start": 5, "end": 8 },
                "context": 0,
                "text": "Two",
                "cursor": 1,
            },
            "rest": { "text": "One", "cursor": 3, "count": 1 },
        })
    );
    assert_eq!(
        cli::human(&split, &Styler::plain()),
        "Item 2 of 2\nTwo\n\nRest\nOne\n"
    );
    let alone = run_split("O‸ne").unwrap();
    assert!(cli::split_json(&alone)["rest"].is_null());
    let refusal = run_split("@@w‸ork\nOne\n\nTwo").unwrap_err();
    let json = cli::refusal_json(&refusal);
    assert_eq!(json["ok"], false);
    assert_eq!(json["code"], "split_no_item");
    assert_eq!(json["count"], 2);
    assert!(json["item"].is_null());
}

/// What an item is, read without the proof under test.
fn meaning(reading: &DraftReading) -> Vec<(String, String, Option<String>)> {
    reading
        .items
        .iter()
        .map(|item| {
            let item = &item.as_ref().expect("an expandable row").parse;
            (
                format!("{:?}", item.mode),
                item.body.clone(),
                item.route.clone(),
            )
        })
        .collect()
}

fn check_split(text: &str, caret: usize, split: &Split) {
    let Some(rest) = &split.rest else {
        assert_eq!((split.count, split.text.as_str()), (1, text));
        assert_eq!(split.cursor, caret);
        return;
    };
    let context = &split.text[..split.context];
    assert_eq!(
        &split.text[split.context..],
        &text[split.chosen.range.clone()]
    );
    for line in context.lines() {
        assert!(text.contains(line), "{context:?} was typed");
    }
    assert!(split.text.is_char_boundary(split.cursor));
    assert!(split.cursor >= split.context);
    assert!(rest.text.is_char_boundary(rest.cursor));

    // Rebuild the input from both outputs, adding back the exact separators
    // and the list header when it left with the last bullet.
    let mut back =
        vec![(split.chosen.range.clone(), &split.text[split.context..])];
    for (range, at) in rest.pieces.kept() {
        // An inline global declaration can be copied to the rest as well.
        if !split.chosen.range.contains(&range.start) {
            back.push((range.clone(), &rest.text[*at..*at + range.len()]));
        }
    }
    back.sort_by_key(|(range, _)| range.start);
    let mut rebuilt = String::new();
    for (range, bytes) in back {
        let gap = &text[rebuilt.len()..range.start];
        for line in gap.lines() {
            assert!(
                line.trim().is_empty()
                    || context.lines().any(|kept| kept == line),
                "{line:?} vanished from {text:?}"
            );
        }
        rebuilt.push_str(gap);
        rebuilt.push_str(bytes);
    }
    let tail = &text[rebuilt.len()..];
    assert_eq!(tail.trim(), "");
    rebuilt.push_str(tail);
    assert_eq!(rebuilt, text);

    let read = |draft: &str| {
        meaning(&DraftReading::new(
            draft,
            &ParseConfig::built_in(),
            Path::new("/nowhere"),
        ))
    };
    let mut whole = read(text);
    let taken = whole.remove(split.chosen.index - 1);
    assert_eq!(read(&split.text), [taken], "{text:?}");
    assert_eq!(read(&rest.text), whole, "{text:?}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn any_split_gives_back_every_byte_and_meaning(
        lead in proptest::sample::select(vec!["", "@@work\n\n", "@@work\n", "\n"]),
        items in proptest::collection::vec(
            proptest::sample::select(vec![
                "Buy milk", "Call Ann @cash %p1", "Ship it &-", "Fix 🍏 @work^fix",
                "Test it &work:fix", "@home\n- One\n- Two\n\t- deep", "@home",
                "+2 x", "x\n- 1 wired it", "x =", "= ", "x=5", "@work:fix #bug",
                "https://a.example/x\nhttps://b.example/y", "Café\n- naïve\n\t- ça",
                "Plan @@home", "Unfinished @work+", "@bob^prj", "Later %s2 ~-",
                "One\n@@home\n- child", "@home#Ideas\n- \n- Three",
            ]),
            1..5,
        ),
        joins in proptest::collection::vec(
            proptest::sample::select(vec!["\n\n", "\n\n", "\r\n\r\n", "\n\n\n", "\n"]),
            5,
        ),
    ) {
        let text: String = std::iter::once(lead)
            .chain(items.iter().zip(&joins).flat_map(|(item, join)| [*item, *join]))
            .collect();
        let config = ParseConfig::built_in();
        let vault = Path::new("/nowhere");
        let mut checked = BTreeSet::new();
        for caret in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
            if let Ok(split) = split(&text, caret, &config, vault) {
                let range = &split.chosen.range;
                let expected_cursor = if split.rest.is_some() {
                    split.context + caret.clamp(range.start, range.end) - range.start
                } else {
                    caret
                };
                prop_assert_eq!(split.cursor, expected_cursor);
                // The proof runs at every caret. Reconstruct the bytes and
                // independently parse the results once per distinct pair.
                if checked.insert((split.chosen.index, split.text.clone(), split.rest.as_ref().map(|r| r.text.clone()))) {
                    check_split(&text, caret, &split);
                }
            }
        }
    }
}
