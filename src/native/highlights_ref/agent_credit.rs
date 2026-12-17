//! Page-one credits for agent-attributed Markdown renders.

use crate::native::agent_producer::AgentProducer;

/// TeX definitions that render the agent pill after `\maketitle`.
pub(crate) const HEADER_INCLUDES: &str = include_str!("agent_credit.tex");

const DISPLAY_LIMIT: usize = 44;
const ANNOTATION_NAME: &str = "BobAgentCredit";

/// Dynamic TeX definitions for one validated producer. A missing producer
/// adds no TeX at all, preserving the unattributed render byte-for-byte.
pub(crate) fn definitions(producer: Option<&AgentProducer>) -> Option<String> {
    let producer = producer?;
    let display_name = middle_elide(&producer.name, DISPLAY_LIMIT);
    let mut tex = format!(
        "\\def\\BobAgentDisplayName{{{}}}\n",
        escape_tex_text(&display_name)
    );
    match &producer.url {
        Some(url) => {
            tex.push_str(&format!(
                "\\def\\BobAgentHasUrl{{1}}\n\\def\\BobAgentUriHex{{{}}}\n\\def\\BobAgentContentsHex{{{}}}\n",
                hex(url.as_bytes()),
                hex(format!("Open SASE agent {} on {}", producer.name, url).as_bytes()),
            ));
        }
        None => tex.push_str("\\def\\BobAgentHasUrl{0}\n"),
    }
    Some(tex)
}

pub(crate) fn annotation_name() -> &'static str {
    ANNOTATION_NAME
}

fn middle_elide(value: &str, limit: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= limit {
        return value.to_string();
    }
    let left = (limit - 1) / 2;
    let right = limit - left - 1;
    format!(
        "{}…{}",
        chars[..left].iter().collect::<String>(),
        chars[chars.len() - right..].iter().collect::<String>()
    )
}

fn escape_tex_text(value: &str) -> String {
    value.replace('_', r"\_")
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02X}").expect("writing to String cannot fail");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn producer(name: &str, url: Option<&str>) -> AgentProducer {
        AgentProducer::validate(name, url).expect("valid producer")
    }

    #[test]
    fn definitions_escape_display_and_hex_encode_url_and_annotation_text() {
        let p = producer(
            "Lead_Name+X",
            Some("https://example.com/agents/a%2Fb?q=1&mode=2#fragment"),
        );
        let tex = definitions(Some(&p)).expect("producer definitions");
        assert!(tex.contains(r"\def\BobAgentDisplayName{Lead\_Name+X}"));
        assert!(tex.contains(&hex(p.url.as_deref().expect("URL").as_bytes())));
        assert!(tex.contains(&hex(
            b"Open SASE agent Lead_Name+X on https://example.com/agents/a%2Fb?q=1&mode=2#fragment"
        )));
        assert!(!tex.contains("%2F"));
        assert!(!tex.contains("#fragment"));
    }

    #[test]
    fn long_names_are_middle_elided_to_the_display_limit() {
        let name = "a".repeat(20) + &"b".repeat(44);
        let p = producer(&name, None);
        let tex = definitions(Some(&p)).expect("producer definitions");
        let shown = tex
            .split("\\def\\BobAgentDisplayName{")
            .nth(1)
            .expect("display macro")
            .split('}')
            .next()
            .expect("display name");
        assert_eq!(shown.chars().count(), DISPLAY_LIMIT);
        assert!(shown.starts_with(&"a".repeat(20)));
        assert!(shown.contains('…'));
        assert!(shown.ends_with(&"b".repeat(22)));
    }
}
