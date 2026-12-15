# Prose fixtures

`heading_words.json` is the single source of truth for how bob reads a
heading's words (`heading_words` in `src/native/prose/sections.rs`). Album
sections match note headings by these words, so every place that pairs a
heading with a section choice must agree with it byte for byte. bob-plugins
copies the file unchanged and asserts its own heading words against it; a
behavior change edits bob-cli first.

Cases are `{name, input, words}`. They cover section numbers, apostrophes
(`'`, `’`, `ʼ`), markdown links, footnotes, wikilinks with and without
aliases, a trailing `^block-id`, inline code and emphasis, emoji with
U+FE0F, keycap digits, an NFKC-only ligature (kept, since bob uses NFC),
non-Latin letters and combining marks, case mapping, and empty results.
