//! Shared lexical ownership for `%z<when>` completion.

use super::*;

#[test]
fn snooze_completion_uses_whole_token_range_in_both_marker_orders() {
    for raw in ["Fix sink @home %z19", "%z19 Fix sink @home"] {
        let token_start = raw.find("%z").expect("marker");
        let token_end = raw[token_start..]
            .find(' ')
            .map_or(raw.len(), |space| token_start + space);
        let field = field(raw, token_end).expect("snooze completion");
        assert_eq!(field.context, CompletionContext::Snooze, "{raw}");
        assert_eq!(field.query, "19", "{raw}");
        assert_eq!(field.replacement, (token_start, token_end), "{raw}");
    }
}

#[test]
fn snooze_completion_keeps_utf8_offsets_and_accepts_an_empty_value() {
    let raw = "Réparer évier @home %z";
    let completion = field(raw, raw.len()).expect("bare snooze value");
    let token_start = raw.find("%z").expect("marker");
    assert_eq!(completion.context, CompletionContext::Snooze);
    assert_eq!(completion.query, "");
    assert_eq!(completion.replacement, (token_start, raw.len()));

    let raw = "Réparer évier @home %z15";
    let completion = field(raw, raw.len()).expect("partial value");
    assert_eq!(completion.context, CompletionContext::Snooze);
    assert_eq!(completion.query, "15");
    assert_eq!(completion.replacement, (raw.find("%z").unwrap(), raw.len()));
}

#[test]
fn embedded_literals_and_child_prose_do_not_claim_snooze_completion() {
    for raw in [
        "Read https://example.com/%z19",
        "Read `%z19`",
        "Read `https://example.com/%z19`",
    ] {
        assert_ne!(
            field(raw, raw.len()).map(|field| field.context),
            Some(CompletionContext::Snooze),
            "{raw}"
        );
    }

    let raw = "Parent task\n- child prose %z19";
    let field = field(raw, raw.len());
    assert_ne!(
        field.map(|field| field.context),
        Some(CompletionContext::Snooze)
    );
}
