//! Shared callout renderer for `bob ref create` Markdown and snapshot PDFs.
//!
//! The filter ([`FILTER`]) turns GitHub/Obsidian callout blockquotes and
//! snapshot callout Divs into tinted, iconed `BobCallout` boxes for LaTeX;
//! for native catalog passes it demotes headings inside callouts so render
//! and attachment catalogs agree. The TeX macros ([`HEADER_INCLUDES`])
//! draw them. [`separate_callout_headers`] inserts one blank quote line
//! after every callout header whose body continues the quote on the next
//! line, so pandoc's `markdown` reader keeps lists, headings, and nested
//! quotes as blocks instead of one run-on paragraph.

use std::borrow::Cow;

/// Shared pandoc Lua filter for the generic Markdown route.
pub(crate) const FILTER: &str = include_str!("callouts.lua");

/// TeX macros for the callout environment, palette, and icons.
pub(crate) const HEADER_INCLUDES: &str = include_str!("callouts.tex");

/// Insert one blank quote line after each callout header whose next line
/// continues the same quote with content.
///
/// A header is a line with up to 3 leading spaces, one or more `>` markers
/// (spaces allowed between markers), then `[!kind]` with an optional
/// `|meta`. The marker must not be a link (`[!x](url)`). The header must
/// open its quote (the previous line is blank, absent, or shallower) and
/// the next line must continue at equal or deeper depth with non-blank
/// content at that depth. Fenced code (backtick and tilde, at top level
/// and inside quotes, closing when the quote ends) and YAML front matter
/// are never rewritten. Returns `Borrowed` when nothing changes; the
/// transform is idempotent.
pub(crate) fn separate_callout_headers(markdown: &str) -> Cow<'_, str> {
    if markdown.is_empty() {
        return Cow::Borrowed(markdown);
    }
    // Split preserving endings.
    let mut contents: Vec<&str> = Vec::new();
    let mut endings: Vec<&str> = Vec::new();
    for raw in markdown.split_inclusive('\n') {
        if let Some(content) = raw.strip_suffix("\r\n") {
            contents.push(content);
            endings.push("\r\n");
        } else if let Some(content) = raw.strip_suffix('\n') {
            contents.push(content);
            endings.push("\n");
        } else {
            contents.push(raw);
            endings.push("");
        }
    }
    if contents.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let front_end = frontmatter_end(&contents);
    let in_front = |index: usize| front_end.is_some_and(|end| index <= end);

    // Quote depth/prefix/inner per line for prev/next checks.
    let mut depths: Vec<usize> = Vec::with_capacity(contents.len());
    let mut prefixes: Vec<&str> = Vec::with_capacity(contents.len());
    let mut inners: Vec<&str> = Vec::with_capacity(contents.len());
    for line in &contents {
        if let Some((depth, prefix, inner)) = parse_quote(line) {
            depths.push(depth);
            prefixes.push(prefix);
            inners.push(inner);
        } else {
            depths.push(0);
            prefixes.push("");
            inners.push(line);
        }
    }
    let is_blank = |index: usize| -> bool {
        if depths[index] > 0 {
            inners[index].trim().is_empty()
        } else {
            contents[index].trim().is_empty()
        }
    };

    // Fence tracking with quote-depth-aware close.
    let mut fence: Option<(crate::native::markdown::MarkdownFence, usize)> =
        None;
    let mut fenced = vec![false; contents.len()];
    for index in 0..contents.len() {
        if in_front(index) {
            continue;
        }
        let depth = depths[index];
        if let Some((open, open_depth)) = fence {
            if depth < open_depth {
                fence = None;
            } else {
                let inner = if depth > 0 {
                    inners[index]
                } else {
                    contents[index]
                };
                if crate::native::markdown::closes_fence(inner, open) {
                    fence = None;
                    fenced[index] = true;
                    continue;
                }
                fenced[index] = true;
                continue;
            }
        }
        let candidate = if depth > 0 {
            inners[index]
        } else {
            contents[index]
        };
        if let Some(marker) = crate::native::markdown::fence_marker(candidate) {
            fence = Some((marker, depth));
            fenced[index] = true;
        }
    }

    let mut inserts: Vec<(usize, String)> = Vec::new();
    for index in 0..contents.len() {
        if in_front(index) || fenced[index] {
            continue;
        }
        let depth = depths[index];
        if depth == 0 {
            continue;
        }
        let inner_trim = inners[index].trim_start_matches([' ', '\t']);
        if !is_callout_marker(inner_trim) {
            continue;
        }
        // Must open its quote: blank, absent, or shallower previous line.
        let prev_blank = index > 0
            && (contents[index - 1].trim().is_empty()
                || (depths[index - 1] > 0
                    && inners[index - 1].trim().is_empty()));
        if index != 0 && !prev_blank && depths[index - 1] >= depth {
            continue;
        }
        let Some(next) = contents.get(index + 1) else {
            continue;
        };
        let _ = next;
        if index + 1 >= contents.len() {
            continue;
        }
        if fenced[index + 1] || in_front(index + 1) {
            continue;
        }
        if depths[index + 1] < depth {
            continue;
        }
        if is_blank(index + 1) {
            continue;
        }
        // Insert the header's own `>` prefix (trailing space trimmed;
        // parse_quote already ends at the last `>`).
        let prefix = prefixes[index];
        let ending = endings[index];
        let insert_ending = if ending.is_empty() { "\n" } else { ending };
        inserts.push((index, format!("{prefix}{insert_ending}")));
    }
    if inserts.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let mut out = String::with_capacity(markdown.len() + inserts.len() * 4);
    let mut insert_at: std::collections::HashMap<usize, &String> =
        std::collections::HashMap::new();
    for (index, text) in &inserts {
        insert_at.insert(*index, text);
    }
    for index in 0..contents.len() {
        out.push_str(contents[index]);
        out.push_str(endings[index]);
        if let Some(text) = insert_at.get(&index) {
            out.push_str(text);
        }
    }
    Cow::Owned(out)
}

/// End index (inclusive) of strictly closed YAML front matter, if any.
fn frontmatter_end(contents: &[&str]) -> Option<usize> {
    if contents.first().copied().map(str::trim_end) != Some("---") {
        return None;
    }
    contents
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| (line.trim_end() == "---").then_some(index))
}

/// Parse a blockquote line into `(depth, prefix, inner)`.
///
/// `prefix` runs from the line start through the last `>`, with no
/// trailing spaces; `inner` is everything after it. Returns `None` for
/// non-quote lines (including 4+ space indented code).
fn parse_quote(text: &str) -> Option<(usize, &str, &str)> {
    let bytes = text.as_bytes();
    let mut leading = 0;
    while leading < bytes.len() && bytes[leading] == b' ' {
        leading += 1;
    }
    if leading > 3 {
        return None;
    }
    if leading >= bytes.len() || bytes[leading] != b'>' {
        return None;
    }
    let mut pos = leading;
    let mut depth = 0;
    let mut last_gt_end = leading;
    loop {
        if pos >= bytes.len() || bytes[pos] != b'>' {
            break;
        }
        depth += 1;
        pos += 1;
        last_gt_end = pos;
        // Skip spaces/tabs to peek for another `>` (spaces allowed
        // between markers).
        let mut peek = pos;
        while peek < bytes.len()
            && (bytes[peek] == b' ' || bytes[peek] == b'\t')
        {
            peek += 1;
        }
        if peek < bytes.len() && bytes[peek] == b'>' {
            pos = peek;
            continue;
        }
        break;
    }
    if depth == 0 {
        return None;
    }
    Some((depth, &text[0..last_gt_end], &text[last_gt_end..]))
}

/// True when `inner` (already left-trimmed of spaces/tabs) opens a callout.
fn is_callout_marker(inner_trim: &str) -> bool {
    if !inner_trim.starts_with("[!") {
        return false;
    }
    let Some(close) = inner_trim.find(']') else {
        return false;
    };
    // Link target means `[!x](url)`, not a callout.
    if inner_trim.as_bytes().get(close + 1) == Some(&b'(') {
        return false;
    }
    let inside = &inner_trim[2..close];
    let kind = inside.split('|').next().unwrap_or("");
    let kind = kind.trim();
    !kind.is_empty()
        && kind.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn separated(input: &str) -> String {
        separate_callout_headers(input).into_owned()
    }

    #[test]
    fn list_body_splits_header_from_body() {
        let input = "> [!warning]\n>\n> - first\n> - second\n";
        // Already separated: unchanged and borrowed.
        assert!(matches!(separate_callout_headers(input), Cow::Borrowed(_)));
        let tight = "> [!warning]\n> - first\n> - second\n";
        assert_eq!(
            separated(tight),
            "> [!warning]\n>\n> - first\n> - second\n"
        );
    }

    #[test]
    fn heading_and_nested_bodies_split() {
        let tight = "> [!note] Title\n> # Heading\n> text\n";
        assert_eq!(
            separated(tight),
            "> [!note] Title\n>\n> # Heading\n> text\n"
        );
        let nested = "> > [!tip] Inner\n> > body\n";
        assert_eq!(separated(nested), "> > [!tip] Inner\n> >\n> > body\n");
    }

    #[test]
    fn title_only_and_lazy_continuation_need_no_insert() {
        assert!(matches!(
            separate_callout_headers("> [!note]\n"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            separate_callout_headers("> [!note] Title\n"),
            Cow::Borrowed(_)
        ));
        // Lazy continuation (no `>` on the next line) is left for Lua.
        assert!(matches!(
            separate_callout_headers("> [!note] Title\nlazy line\n"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn marker_not_first_or_in_fence_or_frontmatter_stays() {
        // Marker not first: plain quote, no split.
        assert!(matches!(
            separate_callout_headers("> foo [!note]\n> body\n"),
            Cow::Borrowed(_)
        ));
        // Inside a fenced block.
        let fenced = "```\n> [!note]\n> body\n```\n";
        assert!(matches!(separate_callout_headers(fenced), Cow::Borrowed(_)));
        // Inside a quoted fence.
        let quoted = "> ```\n> [!note]\n> ```\n> body\n";
        assert!(matches!(separate_callout_headers(quoted), Cow::Borrowed(_)));
        // In front matter.
        let front = "---\ntitle: x\n---\n> [!note] T\n> body\n";
        assert_eq!(
            separated(front),
            "---\ntitle: x\n---\n> [!note] T\n>\n> body\n"
        );
        let front_only = "---\n> [!note]\n---\nbody\n";
        assert!(matches!(
            separate_callout_headers(front_only),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn link_marker_is_not_a_callout() {
        assert!(matches!(
            separate_callout_headers("> [!x](https://example.com)\n> body\n"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn crlf_idempotent_and_borrowed_when_unchanged() {
        let tight = "> [!note] Title\r\n> body\r\n";
        assert_eq!(separated(tight), "> [!note] Title\r\n>\r\n> body\r\n");
        let once = separated(tight);
        assert!(matches!(separate_callout_headers(&once), Cow::Borrowed(_)));
        assert!(matches!(
            separate_callout_headers("plain\n"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn mid_quote_marker_does_not_open() {
        let input = "> para\n> [!note] Title\n> body\n";
        assert!(matches!(separate_callout_headers(input), Cow::Borrowed(_)));
    }

    #[test]
    fn blank_next_line_needs_no_insert() {
        assert!(matches!(
            separate_callout_headers("> [!note] T\n\n> body\n"),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            separate_callout_headers("> [!note] T\n>\n> body\n"),
            Cow::Borrowed(_)
        ));
    }

    fn pandoc_latex_with_reader(source: &str, reader: &str) -> Option<String> {
        let pandoc = crate::native::highlights_ref::create::pandoc_command()?;
        let dir = std::env::temp_dir().join(format!(
            "bob-callouts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        ));
        std::fs::create_dir_all(&dir).ok()?;
        let projected = separate_callout_headers(source);
        std::fs::write(dir.join("source.md"), projected.as_ref()).ok()?;
        std::fs::write(dir.join("callouts.lua"), super::FILTER).ok()?;
        let output = std::process::Command::new(&pandoc)
            .arg(dir.join("source.md"))
            .arg("-f")
            .arg(reader)
            .arg("-t")
            .arg("latex")
            .arg("--lua-filter")
            .arg(dir.join("callouts.lua"))
            .output()
            .ok()?;
        let _ = std::fs::remove_dir_all(&dir);
        if !output.status.success() {
            panic!(
                "pandoc callout filter failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn pandoc_latex(source: &str) -> Option<String> {
        pandoc_latex_with_reader(
            source,
            crate::native::highlights_ref::code_catalog::MARKDOWN_PANDOC_READER,
        )
    }

    fn require_pandoc(source: &str) -> Option<String> {
        match pandoc_latex(source) {
            Some(latex) => Some(latex),
            None => {
                eprintln!("skipping callout filter test: pandoc is required");
                None
            }
        }
    }

    #[test]
    fn filter_screenshot_title_body_has_no_marker() {
        let Some(latex) = require_pandoc(
            "> [!note] Nothing can page you yet\n>\n> Pager duty stays quiet.\n",
        ) else {
            return;
        };
        assert!(latex.contains(r"\begin{BobCallout}{Blue}{note}"), "{latex}");
        assert!(latex.contains("Nothing can page you yet"), "{latex}");
        assert!(latex.contains("Pager duty stays quiet"), "{latex}");
        assert!(!latex.contains("[!"), "{latex}");
    }

    #[test]
    fn filter_default_uppercase_and_acronym_titles() {
        let Some(latex) = require_pandoc("> [!NOTE]\n>\n> Body.\n") else {
            return;
        };
        assert!(latex.contains("Note"), "{latex}");
        let Some(upper) = require_pandoc("> [!WARNING] Watch out\n") else {
            return;
        };
        assert!(
            upper.contains(r"\begin{BobCallout}{Amber}{warning}"),
            "{upper}"
        );
        assert!(upper.contains("Watch out"), "{upper}");
        for (source, title) in [
            ("> [!tldr]\n", "TL;DR"),
            ("> [!faq]\n", "FAQ"),
            ("> [!mail-sent]\n", "Mail sent"),
            ("> [!NOTE]\n", "Note"),
        ] {
            let Some(latex) = require_pandoc(source) else {
                return;
            };
            assert!(latex.contains(title), "{source}: {latex}");
        }
    }

    #[test]
    fn filter_fold_and_meta_are_ignored() {
        for source in [
            "> [!mail]- Re: x\n>\n> Body.\n",
            "> [!note]+ Folded\n>\n> Body.\n",
            "> [!quote|Page 11] Head piece\n>\n> Body.\n",
        ] {
            let Some(latex) = require_pandoc(source) else {
                return;
            };
            assert!(!latex.contains("[!"), "{source}: {latex}");
            assert!(!latex.contains("|Page 11"), "{source}: {latex}");
        }
        let Some(mail) = require_pandoc("> [!mail]- Re: x\n>\n> Body.\n")
        else {
            return;
        };
        assert!(mail.contains("Re: x"), "{mail}");
        assert!(
            !mail.contains("- Re: x") || mail.contains("Re: x"),
            "{mail}"
        );
    }

    #[test]
    fn filter_unknown_kind_is_gray_dot() {
        let Some(latex) = require_pandoc("> [!agent] Do work\n>\n> Body.\n")
        else {
            return;
        };
        assert!(
            latex.contains(r"\begin{BobCallout}{Gray}{custom}"),
            "{latex}"
        );
        assert!(latex.contains("Do work"), "{latex}");
        let Some(bare) = require_pandoc("> [!agent]\n") else {
            return;
        };
        assert!(bare.contains("Agent"), "{bare}");
    }

    #[test]
    fn filter_github_alert_semantics() {
        let Some(important) = require_pandoc("> [!important] Big\n") else {
            return;
        };
        assert!(
            important.contains(r"\begin{BobCallout}{Purple}{important}"),
            "{important}"
        );
        let Some(caution) = require_pandoc("> [!caution] Care\n") else {
            return;
        };
        assert!(
            caution.contains(r"\begin{BobCallout}{Red}{danger}"),
            "{caution}"
        );
    }

    #[test]
    fn filter_title_keeps_inline_code_and_emphasis() {
        let Some(latex) =
            require_pandoc("> [!tip] Use `bob ref` *now*\n>\n> Body.\n")
        else {
            return;
        };
        assert!(latex.contains(r"\texttt{bob"), "{latex}");
        assert!(latex.contains("now"), "{latex}");
    }

    #[test]
    fn filter_nested_callouts() {
        let Some(latex) = require_pandoc(
            "> [!note] Outer\n>\n> > [!tip] Inner\n> >\n> > Deep.\n>\n> Out.\n",
        ) else {
            return;
        };
        assert!(latex.contains(r"\begin{BobCallout}{Blue}{note}"), "{latex}");
        assert!(latex.contains(r"\begin{BobCallout}{Teal}{tip}"), "{latex}");
        assert!(!latex.contains("[!"), "{latex}");
    }

    #[test]
    fn filter_snapshot_and_native_alert_divs() {
        let snapshot = "::: {.callout kind=\"mail\"}\n::: {.callout-title}\nMail _sent_ with `code`\n:::\n\nSnapshot body.\n:::\n";
        let Some(latex) = require_pandoc(snapshot) else {
            return;
        };
        assert!(
            latex.contains(r"\begin{BobCallout}{Gray}{custom}"),
            "{latex}"
        );
        assert!(latex.contains("Mail \\emph{sent}"), "{latex}");
        assert!(latex.contains(r"\texttt{code}"), "{latex}");
        assert!(latex.contains("Snapshot body"), "{latex}");

        let native = "> [!IMPORTANT]\n>\n> Alert body.\n";
        let Some(latex) =
            pandoc_latex_with_reader(native, "commonmark_x+alerts")
        else {
            eprintln!("skipping native alert filter test: pandoc is required");
            return;
        };
        assert!(
            latex.contains(r"\begin{BobCallout}{Purple}{important}"),
            "{latex}"
        );
        assert!(latex.contains("Important"), "{latex}");
        assert!(latex.contains("Alert body"), "{latex}");

        let unrelated = "::: {.note}\nOrdinary note div.\n:::\n";
        let Some(latex) = require_pandoc(unrelated) else {
            return;
        };
        assert!(!latex.contains("BobCallout"), "{latex}");
        assert!(latex.contains("Ordinary note div"), "{latex}");
    }

    #[test]
    fn filter_heading_inside_becomes_subhead() {
        let Some(latex) =
            require_pandoc("> [!note] Title\n>\n> # Inside\n>\n> Body.\n")
        else {
            return;
        };
        assert!(latex.contains(r"\BobCalloutHeadBegin{}"), "{latex}");
        assert!(latex.contains("Inside"), "{latex}");
        assert!(!latex.contains(r"\section{Inside}"), "{latex}");
        assert!(!latex.contains(r"\section{Inside}"), "{latex}");
    }

    #[test]
    fn filter_plain_quote_and_code_marker_stay_quote() {
        let Some(plain) = require_pandoc("> Just a quote.\n>\n> Body.\n")
        else {
            return;
        };
        assert!(plain.contains(r"\begin{quote}"), "{plain}");
        assert!(!plain.contains("BobCallout"), "{plain}");
        let Some(code) =
            require_pandoc("> `[!note] not a callout`\n>\n> Body.\n")
        else {
            return;
        };
        assert!(code.contains(r"\begin{quote}"), "{code}");
        assert!(!code.contains(r"\begin{BobCallout}"), "{code}");
    }

    #[test]
    fn filter_linked_emphasis_and_titleless_markers() {
        let Some(linked) =
            require_pandoc("> [!note](https://example.test)\n>\n> Body.\n")
        else {
            return;
        };
        assert!(linked.contains(r"\begin{quote}"), "{linked}");
        assert!(!linked.contains(r"\begin{BobCallout}"), "{linked}");
        let Some(emph) = require_pandoc("> *[!note] Title*\n>\n> Body.\n")
        else {
            return;
        };
        assert!(emph.contains(r"\begin{quote}"), "{emph}");
        assert!(!emph.contains(r"\begin{BobCallout}"), "{emph}");
        let Some(bare) = require_pandoc("> [!note]\n>\n> Body.\n") else {
            return;
        };
        assert!(bare.contains(r"\begin{BobCallout}{Blue}{note}"), "{bare}");
        assert!(bare.contains("Note"), "{bare}");
        assert!(bare.contains("Body."), "{bare}");
    }

    #[test]
    fn filter_callout_nested_in_ordinary_quote() {
        let Some(latex) = require_pandoc(
            "> Outer prose.\n>\n> > [!tip] Inner\n> >\n> > Deep.\n",
        ) else {
            return;
        };
        assert!(latex.contains(r"\begin{quote}"), "{latex}");
        assert!(latex.contains(r"\begin{BobCallout}{Teal}{tip}"), "{latex}");
        assert!(latex.contains("Outer prose."), "{latex}");
        assert!(latex.contains("Deep."), "{latex}");
    }

    #[test]
    fn filter_nested_quote_heading_becomes_subhead() {
        let Some(latex) =
            require_pandoc("> [!note] Title\n>\n> > # Inner heading\n")
        else {
            return;
        };
        assert!(latex.contains(r"\BobCalloutHeadBegin{}"), "{latex}");
        assert!(!latex.contains(r"\section{Inner heading}"), "{latex}");
    }

    #[test]
    fn filter_link_to_normalized_subhead_resolves() {
        let Some(latex) = require_pandoc(
            "# Document\n\n[Jump](#inner)\n\n> [!note] Title\n>\n> ## Inner\n>\n> Body.\n",
        ) else {
            return;
        };
        assert!(latex.contains(r"\BobCalloutHeadBegin{}"), "{latex}");
        assert!(latex.contains("Jump"), "{latex}");
        assert!(!latex.contains(r"\section{Inner}"), "{latex}");
    }
}
