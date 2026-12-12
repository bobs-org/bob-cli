//! Page-safe code blocks for `bob ref create` Markdown and snapshot PDFs.
//!
//! fvextra typesets each wrapped source line as one unbreakable box, so a
//! long line at the foot of a page ran off the paper. The TeX macros
//! ([`HEADER_INCLUDES`]) put every wrapped row in the vertical list as its
//! own box instead: a page can end between any two rows, a token longer
//! than a row wraps, and a block nested in a callout, quote, table cell, or
//! footnote paints its tint row by row so the outer box can split. The
//! code-break filter in `create.rs` labels unlabelled blocks `text`, so
//! pandoc sends them through the same environment.
//!
//! Both render paths load the header after `callouts::HEADER_INCLUDES`,
//! which loads `framed`. It needs fvextra 1.5 or newer; older copies keep
//! the plain `Highlighting` setup from `create::PANDOC_HEADER_INCLUDES`.

/// TeX macros that let `Highlighting` blocks break between wrapped rows.
pub(crate) const HEADER_INCLUDES: &str = include_str!("code_blocks.tex");

/// Page geometry checks shared by the generic and snapshot render tests.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::Path;
    use std::process::Command;

    /// One word from `pdftotext -bbox`, in points from the page's top left.
    #[derive(Debug, Clone)]
    pub(crate) struct BboxWord {
        pub(crate) text: String,
        pub(crate) x_min: f64,
        pub(crate) x_max: f64,
        pub(crate) y_min: f64,
        pub(crate) y_max: f64,
    }

    /// The box body text may occupy on every page, in points.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct TextArea {
        pub(crate) left: f64,
        pub(crate) right: f64,
        pub(crate) top: f64,
        pub(crate) bottom: f64,
    }

    impl TextArea {
        /// `pdftotext` boxes use the font's full ascent and descent, which
        /// reach slightly past the strut of a first or last row.
        const SLACK_PT: f64 = 2.0;

        fn contains(self, word: &BboxWord) -> bool {
            word.x_min >= self.left - Self::SLACK_PT
                && word.x_max <= self.right + Self::SLACK_PT
                && word.y_min >= self.top - Self::SLACK_PT
                && word.y_max <= self.bottom + Self::SLACK_PT
        }
    }

    fn decode_entities(text: &str) -> String {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    }

    /// Every word on one page, in reading order, with its box.
    pub(crate) fn bbox_words(pdf: &Path, page: u32) -> Vec<BboxWord> {
        let output = Command::new("pdftotext")
            .arg("-bbox")
            .arg("-f")
            .arg(page.to_string())
            .arg("-l")
            .arg(page.to_string())
            .arg(pdf)
            .arg("-")
            .output()
            .expect("run pdftotext -bbox");
        assert!(output.status.success(), "{output:?}");
        let xml = String::from_utf8_lossy(&output.stdout).into_owned();
        let mut out = Vec::new();
        let mut rest = xml.as_str();
        while let Some(start) = rest.find("<word ") {
            rest = &rest[start + "<word ".len()..];
            let Some(end_tag) = rest.find('>') else {
                break;
            };
            let attrs = &rest[..end_tag];
            rest = &rest[end_tag + 1..];
            let Some(close) = rest.find("</word>") else {
                break;
            };
            let text = decode_entities(&rest[..close]);
            rest = &rest[close + "</word>".len()..];
            let edge = |name: &str| {
                attrs.split_whitespace().find_map(|attr| {
                    attr.strip_prefix(name)?
                        .strip_prefix("=\"")?
                        .strip_suffix('"')?
                        .parse::<f64>()
                        .ok()
                })
            };
            if let (Some(x_min), Some(x_max), Some(y_min), Some(y_max)) =
                (edge("xMin"), edge("xMax"), edge("yMin"), edge("yMax"))
            {
                out.push(BboxWord {
                    text,
                    x_min,
                    x_max,
                    y_min,
                    y_max,
                });
            }
        }
        out
    }

    /// Assert that every code block in `codes` is printed whole inside the
    /// text area.
    ///
    /// Plain `pdftotext` also prints text that fell off the paper, so this
    /// joins only the words whose boxes lie inside `area` (without wrap
    /// markers and spaces) and looks for each block in that text.
    pub(crate) fn assert_code_inside_text_area(
        pdf: &Path,
        area: TextArea,
        codes: &[(&str, &str)],
    ) {
        let pages = lopdf::Document::load(pdf)
            .expect("load rendered PDF")
            .get_pages()
            .len() as u32;
        let mut inside = String::new();
        let mut outside = Vec::new();
        for page in 1..=pages {
            for word in bbox_words(pdf, page) {
                if area.contains(&word) {
                    inside.extend(word.text.chars().filter(|c| *c != '↪'));
                } else {
                    outside.push((page, word));
                }
            }
        }
        for (name, code) in codes {
            let packed: String = code.split_whitespace().collect();
            assert!(!packed.is_empty(), "{name}: empty expectation");
            if inside.contains(&packed) {
                continue;
            }
            let lost = code
                .split_whitespace()
                .filter(|token| !inside.contains(*token))
                .take(5)
                .collect::<Vec<_>>();
            outside.truncate(12);
            panic!(
                "{name}: code is not whole inside {area:?}; \
                 missing tokens {lost:?}; words outside: {outside:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HEADER_INCLUDES;

    #[test]
    fn header_falls_back_when_fvextra_is_older_than_1_5() {
        let guard = HEADER_INCLUDES
            .find(r"\@ifpackagelater{fvextra}{2022/11/30}")
            .expect("fvextra version guard");
        let redefinition = HEADER_INCLUDES
            .find(r"\DefineVerbatimEnvironment{Highlighting}")
            .expect("Highlighting redefinition");
        assert!(guard < redefinition, "redefinition sits behind the guard");
        assert!(
            !HEADER_INCLUDES.contains(r"\usepackage"),
            "the header adds no packages"
        );
    }

    #[test]
    fn code_anchors_are_legal_between_table_rows() {
        // longtable redefines \nopagebreak as \noalign, which is an error
        // inside a cell, so a code block in a table cell aborted the render.
        let anchors = super::super::code_catalog::HEADER_INCLUDES;
        assert!(!anchors.contains(r"\nopagebreak"), "{anchors}");
        assert_eq!(anchors.matches(r"\penalty\@M").count(), 2, "{anchors}");
    }
}
