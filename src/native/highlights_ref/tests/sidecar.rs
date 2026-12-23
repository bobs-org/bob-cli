//! Sidecar parse/render, assets, and text cleanup tests.
use super::*;

#[test]
fn sidecar_parser_extracts_image_annotations_and_leaves_non_images_as_notes() {
    let annotations = parse_sidecar_markdown(
        "\
## Page 7

![Figure 1](assets/figure.png)

Comment: Compare this figure with the appendix.
- #task Follow up on the figure.

---

![Diagram](assets/one.svg)
![Table](assets/two.webp)

---

![Not an image](assets/paper.pdf)
",
    );

    assert_eq!(annotations.len(), 4);
    assert_eq!(annotations[0].kind, SidecarAnnotationKind::Image);
    assert_eq!(
        annotations[0]
            .image
            .as_ref()
            .map(|image| image.target.as_str()),
        Some("assets/figure.png")
    );
    assert_eq!(
        annotations[0]
            .image
            .as_ref()
            .and_then(|image| image.alt_text.as_deref()),
        Some("Figure 1")
    );
    assert_eq!(
        annotations[0].comment.as_deref(),
        Some(
            "Compare this figure with the appendix.\n- #task Follow up on the figure."
        )
    );
    assert_eq!(annotations[1].kind, SidecarAnnotationKind::Image);
    assert_eq!(annotations[2].kind, SidecarAnnotationKind::Image);
    assert_eq!(annotations[3].kind, SidecarAnnotationKind::StandaloneNote);
    assert_eq!(annotations[3].text, "![Not an image](assets/paper.pdf)");
}

#[test]
fn render_sidecar_highlights_renders_image_assets_and_tasks() {
    let bob_dir = temp_bob_dir("image-render");
    let sidecar_path = bob_dir.join("lib/books/figures.textbundle/text.md");
    let asset_path =
        bob_dir.join("lib/books/figures.textbundle/assets/figure.png");
    write_test_file(&asset_path, "synthetic image bytes");
    let annotations = parse_sidecar_markdown(
        "\
## Page 4

- status: wip
- parent: obsidian

---

![Figure](assets/figure.png)

Comment: Compare this figure.
- #task Revisit this figure.
",
    );
    let sidecar = super::SidecarInput {
        path: sidecar_path,
        annotations,
    };
    let config = test_config_for_bob_dir(bob_dir.to_path_buf());
    let pdf = bob_dir.join("lib/books/figures.pdf");
    let ref_note = bob_dir.join("ref/books/figures.md");
    let note = super::ParsedNote::empty();

    let rendered = super::render_sidecar_highlights(
        &config, &pdf, &ref_note, &note, &sidecar, false,
    )
    .expect("render image selection");

    assert_eq!(rendered.count, 1);
    assert_eq!(rendered.image_count, 1);
    assert_eq!(rendered.image_assets.len(), 1);
    let image_asset = &rendered.image_assets[0];
    assert_eq!(image_asset.action, super::ImageAssetAction::Copy);
    assert_eq!(image_asset.source_path, asset_path);
    assert_eq!(
        image_asset.vault_relative_dest_path.parent(),
        Some(Path::new("ref/books/figures.assets"))
    );
    assert!(
        rendered.content.contains(&format!(
            "> [!quote] Image ![[{}]]\n",
            super::display_path(&image_asset.vault_relative_dest_path)
        )),
        "{}",
        rendered.content
    );
    assert!(
        rendered
            .content
            .contains("> > [!note] Comment Compare this figure."),
        "{}",
        rendered.content
    );
    assert!(
        rendered
            .content
            .contains(&format!("^{}\n", image_asset.block_id)),
        "{}",
        rendered.content
    );

    let candidates = super::annotation_task_candidates(
        &config,
        &ref_note,
        &pdf,
        Some(&sidecar),
        Some(&rendered),
        false,
    )
    .expect("extract image comment task");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].task_text, "#task Revisit this figure.");
    assert_eq!(candidates[0].source_block_id, image_asset.block_id);
}

#[test]
fn image_block_id_is_stable_across_asset_renames() {
    let bob_dir = temp_bob_dir("image-id");
    let config = test_config_for_bob_dir(bob_dir.to_path_buf());
    let pdf = bob_dir.join("lib/books/figures.pdf");
    let ref_note = bob_dir.join("ref/books/figures.md");
    let note = super::ParsedNote::empty();

    let first_sidecar_path = bob_dir.join("lib/books/first.textbundle/text.md");
    write_test_file(
        &bob_dir.join("lib/books/first.textbundle/assets/a.png"),
        "same image bytes",
    );
    let first_sidecar = super::SidecarInput {
        path: first_sidecar_path,
        annotations: parse_sidecar_markdown(
            "## Page 1\n\n![A](assets/a.png)\n",
        ),
    };
    let second_sidecar_path =
        bob_dir.join("lib/books/second.textbundle/text.md");
    write_test_file(
        &bob_dir.join("lib/books/second.textbundle/assets/renamed.png"),
        "same image bytes",
    );
    let second_sidecar = super::SidecarInput {
        path: second_sidecar_path,
        annotations: parse_sidecar_markdown(
            "## Page 1\n\n![A](assets/renamed.png)\n",
        ),
    };

    let first = super::render_sidecar_highlights(
        &config,
        &pdf,
        &ref_note,
        &note,
        &first_sidecar,
        false,
    )
    .expect("render first image sidecar");
    let second = super::render_sidecar_highlights(
        &config,
        &pdf,
        &ref_note,
        &note,
        &second_sidecar,
        false,
    )
    .expect("render renamed image sidecar");

    assert_eq!(
        first.image_assets[0].block_id,
        second.image_assets[0].block_id
    );
    assert_eq!(
        first.image_assets[0].vault_relative_dest_path,
        second.image_assets[0].vault_relative_dest_path
    );
}

#[test]
fn missing_image_asset_error_points_at_textbundle_export() {
    let bob_dir = temp_bob_dir("image-missing");
    let config = test_config_for_bob_dir(bob_dir.to_path_buf());
    let pdf = bob_dir.join("lib/books/missing.pdf");
    let ref_note = bob_dir.join("ref/books/missing.md");
    let sidecar = super::SidecarInput {
        path: bob_dir.join("lib/books/missing.textbundle/text.md"),
        annotations: parse_sidecar_markdown(
            "## Page 1\n\n![Missing](assets/missing.png)\n",
        ),
    };

    let error = super::render_sidecar_highlights(
        &config,
        &pdf,
        &ref_note,
        &super::ParsedNote::empty(),
        &sidecar,
        false,
    )
    .expect_err("missing image asset should fail planning");
    assert!(
        error.to_string().contains("image asset not found")
            && error.to_string().contains("TextBundle"),
        "{error}"
    );
}

#[test]
fn pdf_text_artifact_cleanup_normalizes_extraction_noise() {
    assert_eq!(
        super::clean_pdf_text_artifacts(
            "A\u{00a0}\u{2007}\u{202f}B\t\tC \u{fb00}\u{fb01}\u{fb02}\u{fb03}\u{fb04}\u{fb05}\u{fb06}\u{00ad}\u{200b}\u{feff}"
        ),
        "A B C fffiflffifflftst"
    );
}

#[test]
fn beautify_annotation_text_reflows_and_dehyphenates() {
    assert_eq!(
        super::beautify_annotation_text(
            "\
Confusing latency and through-
put leads to mis-sized capa-
city plans for Marie-
Curie and soft\u{00ad}
ware.

Next paragraph keeps a
blank line.
"
        ),
        "\
Confusing latency and throughput leads to mis-sized capacity plans for Marie-Curie and software.

Next paragraph keeps a blank line."
    );
}

#[test]
fn beautify_annotation_text_preserves_list_structure() {
    assert_eq!(
        super::beautify_annotation_text(
            "\
- #task Follow the first wrapped
  continuation line.
* Keep the second item
wrapped too.
+ Plain plus item.
"
        ),
        "\
- #task Follow the first wrapped continuation line.
* Keep the second item wrapped too.
+ Plain plus item."
    );
}

#[test]
fn rendered_annotation_blocks_do_not_include_source_task_anchors() {
    let annotations = parse_sidecar_markdown(
        "\
## Page 2

- status: wip
- parent: obsidian

---

> Quote with a task comment.

- #task Review the contradiction.
- #task Review the contradiction.
- Ordinary comment bullet.

---

Note:
- #task Follow up on the standalone note.
- [x] #task Preserve accepted source checkboxes.
- Untagged standalone bullet.
",
    );
    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations,
    };
    let config = test_config();
    let pdf = Path::new("/tmp/bob/lib/example.pdf");
    let ref_note = Path::new("/tmp/bob/ref/example.md");
    let note = super::ParsedNote::empty();

    let rendered = super::render_sidecar_highlights(
        &config, pdf, ref_note, &note, &sidecar, false,
    )
    .expect("render annotation blocks");

    assert_eq!(super::generated_block_ids(&rendered.content).len(), 2);
    assert!(!rendered.content.contains(" ^ht-"), "{}", rendered.content);
    let review_lines = rendered
        .content
        .lines()
        .filter(|line| line.contains("#task Review the contradiction."))
        .collect::<Vec<_>>();
    assert_eq!(review_lines.len(), 2, "{}", rendered.content);
    assert_eq!(
        review_lines
            .iter()
            .filter(|line| line.contains(" ^ht-"))
            .count(),
        0,
        "{}",
        rendered.content
    );
    assert!(
        rendered
            .content
            .contains("> [!note] - #task Follow up on the standalone note.\n"),
        "{}",
        rendered.content
    );
    assert!(
        rendered
            .content
            .contains("> - Untagged standalone bullet.\n"),
        "{}",
        rendered.content
    );
}

#[test]
fn render_sidecar_highlights_beautifies_callout_text() {
    let annotations = parse_sidecar_markdown(
        "\
## Page 2

- status: wip
- parent: obsidian

---

> Confusing latency and through-
> put leads to mis-sized capa-
> city plans with \u{fb01}les.

Comment: Compare this with SLO notes.
",
    );
    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations,
    };
    let config = test_config();
    let pdf = Path::new("/tmp/bob/lib/example.pdf");
    let ref_note = Path::new("/tmp/bob/ref/example.md");
    let note = super::ParsedNote::empty();

    let rendered = super::render_sidecar_highlights(
        &config, pdf, ref_note, &note, &sidecar, false,
    )
    .expect("render beautified annotation block");

    assert!(
        rendered.content.contains(
            "> [!quote] Confusing latency and throughput leads to mis-sized capacity plans with files.\n"
        ),
        "{}",
        rendered.content
    );
    assert!(
        rendered
            .content
            .contains("> > [!note] Comment Compare this with SLO notes.\n"),
        "{}",
        rendered.content
    );
    assert_eq!(super::generated_block_ids(&rendered.content).len(), 1);
}

#[test]
fn annotation_block_id_is_stable_across_space_wrapping() {
    let config = test_config();
    let pdf = Path::new("/tmp/bob/lib/example.pdf");
    let mut first = super::SidecarAnnotation {
        kind: SidecarAnnotationKind::Highlight,
        page_label: Some("Page 2".to_string()),
        page_index: None,
        linked_page_style: true,
        text: "Stable quoted text continues across\nphysical lines."
            .to_string(),
        section_heading: None,
        comment_section_heading: None,
        comment: None,
        task_source: None,
        image: None,
        order: 0,
        ordinal_on_page: 0,
    };
    let mut second = first.clone();
    second.text =
        "Stable quoted text\ncontinues across physical lines.".to_string();

    assert_eq!(
        super::annotation_block_id(&config, pdf, &first),
        super::annotation_block_id(&config, pdf, &second)
    );

    first.comment = Some("Comment changes do not affect IDs.".to_string());
    assert_eq!(
        super::annotation_block_id(&config, pdf, &first),
        super::annotation_block_id(&config, pdf, &second)
    );
}

#[test]
fn sidecar_page_heading_extracts_linked_page_label() {
    assert_eq!(
        sidecar_page_heading(
            "#### [Page 1](highlights://highlights-ref-sync#page=1)"
        )
        .as_deref(),
        Some("Page 1")
    );
    assert_eq!(sidecar_page_heading("## p. 12").as_deref(), Some("p. 12"));
    assert_eq!(sidecar_page_heading("# Systems Performance"), None);
    assert_eq!(sidecar_page_heading("##### 2026-06-03:"), None);
    assert!(is_annotation_date_header("##### 2026-06-03:"));
    assert!(is_annotation_date_header("##### 2026-06-03"));
    assert!(!is_annotation_date_header("# Set default agent"));
    assert!(!is_annotation_date_header(
        "#### [Page 1](highlights://quote-heading#page=1)"
    ));
    assert!(is_quote_continuation_line("# Set default agent"));
    assert!(is_quote_continuation_line("# should start with <?xml"));
    assert!(!is_quote_continuation_line("##### 2026-06-03:"));
    assert!(!is_quote_continuation_line(
        "#### [Page 8](highlights://quote-heading#page=8)"
    ));
    assert!(!is_quote_continuation_line("Comment: revised comment"));
    assert!(!is_quote_continuation_line("- status: wip"));
}

#[test]
fn marker_content_decoder_preserves_pdfdoc_line_separators() {
    let contents = lopdf::Object::String(
        b"- status: wip\n- parent: obsidian\r\n- title: Obsidian Docs\r"
            .to_vec(),
        lopdf::StringFormat::Literal,
    );

    assert_eq!(
        decode_marker_contents(&contents)
            .expect("decode literal marker contents"),
        "- status: wip\n- parent: obsidian\n- title: Obsidian Docs\n"
    );
}

#[test]
fn linked_sidecar_parser_keeps_wrapped_quotes_and_marker_mirror() {
    let annotations = parse_sidecar_markdown(
        "\
# Highlights Reference Note Sync

#### [Page 1](highlights://highlights-ref-sync#page=1)

##### 2026-06-03:

> Highlights Reference Note Sync

- status: wip
- parent: obsidian

***

#### [Page 2](highlights://highlights-ref-sync#page=2)

##### 2026-06-03:

> It only writes the PDF marker when frontmatter is the selected
source and --write-pdf is supplied.

***

#### [Page 6](highlights://highlights-ref-sync#page=6)

##### 2026-06-03:

> Comment: Compare this with SLO notes.

Some note...

***
",
    );

    assert_eq!(annotations.len(), 3);
    assert!(is_sidecar_marker_mirror(&annotations[0]));
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 1"));
    assert!(annotations[0].linked_page_style);
    assert_eq!(
        annotations[0].comment.as_deref(),
        Some("- status: wip\n- parent: obsidian")
    );

    assert_eq!(annotations[1].kind, SidecarAnnotationKind::Highlight);
    assert_eq!(annotations[1].page_label.as_deref(), Some("Page 2"));
    assert!(annotations[1].linked_page_style);
    assert_eq!(
        annotations[1].text,
        "It only writes the PDF marker when frontmatter is the selected\nsource and --write-pdf is supplied."
    );
    assert_eq!(annotations[1].comment, None);

    assert_eq!(annotations[2].page_label.as_deref(), Some("Page 6"));
    assert_eq!(annotations[2].text, "Comment: Compare this with SLO notes.");
    assert_eq!(annotations[2].comment.as_deref(), Some("Some note..."));
}

#[test]
fn linked_sidecar_parser_strips_comment_bullet_markers() {
    let annotations = parse_sidecar_markdown(
        "\
# Highlights Reference Note Sync

#### [Page 2](highlights://highlights-ref-sync#page=2)

##### 2026-06-03:

> A determinism contract keeps replayable tool calls stable.

- Support sase tool call replay?

***

#### [Page 3](highlights://highlights-ref-sync#page=3)

##### 2026-06-03:

> Multi-line bullet comments stay multiline.

- Preserve the first comment line.
- Preserve the second comment line.

***
",
    );

    assert_eq!(annotations.len(), 2);
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 2"));
    assert_eq!(
        annotations[0].text,
        "A determinism contract keeps replayable tool calls stable."
    );
    assert_eq!(
        annotations[0].comment.as_deref(),
        Some("Support sase tool call replay?")
    );

    assert_eq!(annotations[1].page_label.as_deref(), Some("Page 3"));
    assert_eq!(
        annotations[1].text,
        "Multi-line bullet comments stay multiline."
    );
    assert_eq!(
        annotations[1].comment.as_deref(),
        Some(
            "Preserve the first comment line.\nPreserve the second comment line."
        )
    );
}

#[test]
fn setext_preamble_yields_no_annotations_and_keeps_genuine_ids_stable() {
    // The bob-cli-4r shape: a setext title plus an author line with a `---`
    // underline before the first page heading. The preamble is never an
    // annotation, and the genuine blocks render byte-identically with and
    // without it (no page-ordinal or ID shift).
    let with_preamble = "\
Memory Systems for AI Agents | Steve Kinney
=====================================================

Steve Kinney
---

#### [Page 1](highlights://steve_kinney_agent_memory#page=1)

##### 2026-06-03:

- status: wip
- parent: memory_ref
- url: https://stevekinney.com/writing/agent-memory-systems

***

#### [Page 2](highlights://steve_kinney_agent_memory#page=2)

##### 2026-06-03:

> A genuine highlight worth keeping.

Comment: Keep this.
";
    let without_preamble = with_preamble
        .lines()
        .skip_while(|line| super::sidecar_page_heading_details(line).is_none())
        .collect::<Vec<_>>()
        .join("\n");

    let preamble_annotations = super::parse_sidecar_markdown(with_preamble);
    assert_eq!(preamble_annotations.len(), 2);
    assert!(
        preamble_annotations
            .iter()
            .all(|annotation| annotation.page_label.is_some()),
        "preamble must not parse as an annotation: {preamble_annotations:?}"
    );
    assert!(
        !preamble_annotations
            .iter()
            .any(|annotation| annotation.text.contains("Steve Kinney")),
        "{preamble_annotations:?}"
    );

    let config = super::test_config();
    let pdf = Path::new("/tmp/bob/lib/example.pdf");
    let ref_note = Path::new("/tmp/bob/ref/example.md");
    let render = |contents: &str| {
        let sidecar = super::SidecarInput {
            path: PathBuf::from("example.md"),
            annotations: super::parse_sidecar_markdown(contents),
        };
        super::render_sidecar_highlights(
            &config,
            pdf,
            ref_note,
            &super::ParsedNote::empty(),
            &sidecar,
            false,
        )
        .expect("render preamble sidecar")
    };
    let with_rendered = render(with_preamble);
    let without_rendered = render(&without_preamble);

    assert_eq!(with_rendered.count, 1);
    assert_eq!(with_rendered.content, without_rendered.content);
    assert_eq!(
        with_rendered.block_ids_by_annotation_order,
        without_rendered.block_ids_by_annotation_order
    );
    assert!(
        with_rendered
            .content
            .contains("A genuine highlight worth keeping."),
        "{}",
        with_rendered.content
    );
    assert!(
        !with_rendered.content.contains("[!note] - status:"),
        "marker mirror must not render: {}",
        with_rendered.content
    );
}

#[test]
fn sidecar_without_page_headings_has_no_preamble() {
    let annotations = super::parse_sidecar_markdown(
        "\
# Empty Highlights Sidecar

This placeholder reserves the sidecar fixture path for later parser tests.
",
    );

    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].page_label, None);
}

#[test]
fn leaked_mirror_and_preamble_blocks_drop_silently_while_genuine_tombstones() {
    let note = super::ParsedNote {
        frontmatter: Vec::new(),
        body: "\
# Example

- [/] #task #ref [[lib/example.pdf]] #hide ^ref

## Highlights

<!-- highlights:begin -->

> [!note] - status: wip
> - parent: memory_ref
> - url: https://example.com/old

^h-aaaabbbbcccc

> [!quote] Preamble relic from an old export.

^h-111122223333

### Page 1

> [!quote] A genuine highlight.

^h-ddddeeeeffff

<!-- highlights:end -->
"
        .to_string(),
        original: None,
    };
    // The new sidecar carries only the marker mirror, so nothing renders:
    // the leaked mirror and the preamble relic vanish without tombstones,
    // while the genuinely lost highlight still tombstones.
    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations: super::parse_sidecar_markdown(
            "## Page 1\n\n- status: wip\n- parent: memory_ref\n",
        ),
    };
    let config = super::test_config();
    let rendered = super::render_sidecar_highlights(
        &config,
        Path::new("/tmp/bob/lib/example.pdf"),
        Path::new("/tmp/bob/ref/example.md"),
        &note,
        &sidecar,
        false,
    )
    .expect("render against leaked region");

    assert_eq!(rendered.count, 0);
    assert!(
        !rendered.content.contains("^h-aaaabbbbcccc"),
        "leaked mirror must drop without a tombstone: {}",
        rendered.content
    );
    assert!(
        !rendered.content.contains("^h-111122223333"),
        "preamble relic must drop without a tombstone: {}",
        rendered.content
    );
    assert!(
        rendered.content.contains("### Removed highlights")
            && rendered.content.contains("^h-ddddeeeeffff"),
        "genuinely lost highlight must still tombstone: {}",
        rendered.content
    );
}

const QUOTE_HEADING_SIDECAR: &str = include_str!(
    "../../../../tests/fixtures/highlights_ref/quote_heading_sidecar.md"
);

#[test]
fn linked_sidecar_keeps_heading_shaped_quote_wrap() {
    let annotations = parse_sidecar_markdown(QUOTE_HEADING_SIDECAR);
    assert_eq!(annotations.len(), 6);

    assert!(annotations[0].linked_page_style);
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 8"));
    assert!(
        annotations[0].text.contains("# Set default agent"),
        "{}",
        annotations[0].text
    );
    assert!(
        annotations[0].text.contains("gt config default-agent"),
        "{}",
        annotations[0].text
    );
    assert!(
        annotations[0].text.contains("claude-glm"),
        "{}",
        annotations[0].text
    );
    assert_eq!(annotations[0].comment, None);

    assert_eq!(annotations[1].page_label.as_deref(), Some("Page 4"));
    assert!(
        annotations[1].text.contains("# should start with <?xml"),
        "{}",
        annotations[1].text
    );
    assert!(
        annotations[1].text.contains("… <rss"),
        "{}",
        annotations[1].text
    );
    assert_eq!(annotations[1].comment, None);

    assert_eq!(annotations[2].page_label.as_deref(), Some("Page 2"));
    assert_eq!(
        annotations[2].text,
        "Stable quoted text stays in the quote."
    );
    assert_eq!(
        annotations[2].comment.as_deref(),
        Some("This unlabeled comment follows a blank line.")
    );

    assert_eq!(annotations[3].page_label.as_deref(), Some("Page 6"));
    assert_eq!(annotations[3].text, "First page quote stays here.");
    assert_eq!(annotations[3].comment, None);

    assert_eq!(annotations[4].page_label.as_deref(), Some("Page 7"));
    assert_eq!(annotations[4].text, "Next page quote is a new annotation.");
    assert_eq!(annotations[4].comment, None);

    assert_eq!(annotations[5].page_label.as_deref(), Some("Page 9"));
    assert_eq!(annotations[5].text, "Quote before a date header.");
    assert!(
        !annotations[5].text.contains("2026-06-04"),
        "{}",
        annotations[5].text
    );
    assert_eq!(
        annotations[5].comment.as_deref(),
        Some("Later comment after the date header.")
    );
}

#[test]
fn linked_sidecar_heading_shaped_wrap_renders_inside_quote() {
    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations: parse_sidecar_markdown(QUOTE_HEADING_SIDECAR),
    };
    let rendered = super::render_sidecar_highlights(
        &test_config(),
        Path::new("/tmp/bob/lib/example.pdf"),
        Path::new("/tmp/bob/ref/example.md"),
        &super::ParsedNote::empty(),
        &sidecar,
        false,
    )
    .expect("render heading-shaped quote wrap");

    assert!(
        rendered.content.contains("# Set default agent"),
        "{}",
        rendered.content
    );
    assert!(
        rendered.content.contains("# should start with <?xml"),
        "{}",
        rendered.content
    );
    assert!(
        !rendered
            .content
            .contains("[!note] Comment gt config default-agent"),
        "heading-shaped wrap must not become a Comment: {}",
        rendered.content
    );
    assert!(
        !rendered.content.contains("[!note] Comment > … <rss")
            && !rendered.content.contains("[!note] Comment … <rss"),
        "heading-shaped wrap must not promote the rest of the quote: {}",
        rendered.content
    );
    assert!(
        rendered.content.contains(
            "> > [!note] Comment This unlabeled comment follows a blank line."
        ),
        "{}",
        rendered.content
    );
}

#[test]
fn sidecar_quote_continuation_does_not_capture_labeled_comment() {
    let annotations = parse_sidecar_markdown(
        "\
## Page 3

> Stable quoted text.
Comment: revised comment
",
    );

    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].text, "Stable quoted text.");
    assert_eq!(annotations[0].comment.as_deref(), Some("revised comment"));
}

#[test]
fn simple_sidecar_unlabeled_text_after_quote_remains_comment() {
    let annotations = parse_sidecar_markdown(
        "\
## Page 3

> Stable quoted text.
Unlabeled comment
",
    );

    assert_eq!(annotations.len(), 1);
    assert!(!annotations[0].linked_page_style);
    assert_eq!(annotations[0].text, "Stable quoted text.");
    assert_eq!(annotations[0].comment.as_deref(), Some("Unlabeled comment"));
}

fn render_return_link_fixture(
    contents: &str,
    strip_return_links: bool,
) -> super::RenderedHighlights {
    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations: parse_sidecar_markdown(contents),
    };
    let config = test_config();
    super::render_sidecar_highlights(
        &config,
        Path::new("/tmp/bob/lib/example.pdf"),
        Path::new("/tmp/bob/ref/example.md"),
        &super::ParsedNote::empty(),
        &sidecar,
        strip_return_links,
    )
    .expect("render return-link fixture")
}

#[test]
fn return_link_glyphs_strip_only_from_highlights_when_flagged() {
    let contents = "\
## Page 2

> grows about 2–3 tasks a day (What I verifiedᵈ, row 12)

---

> see the rankingᵃᵈ.

Comment: keep the ᵈ tag in comments.

---

> aspirated pʰ
";
    let plain = render_return_link_fixture(contents, false).content;
    assert!(
        plain.contains(
            "> [!quote] grows about 2–3 tasks a day (What I verifiedᵈ, row 12)"
        ),
        "{plain}"
    );
    assert!(plain.contains("> [!quote] see the rankingᵃᵈ."), "{plain}");
    assert!(plain.contains("> [!quote] aspirated pʰ"), "{plain}");

    let stripped = render_return_link_fixture(contents, true).content;
    assert!(
        stripped.contains(
            "> [!quote] grows about 2–3 tasks a day (What I verified, row 12)"
        ),
        "{stripped}"
    );
    assert!(
        stripped.contains("> [!quote] see the ranking."),
        "{stripped}"
    );
    assert!(
        stripped.contains("> > [!note] Comment keep the ᵈ tag in comments."),
        "comments are the user's own words and stay untouched: {stripped}"
    );
    assert!(!stripped.contains("What I verifiedᵈ"), "{stripped}");
    assert!(stripped.contains("> [!quote] aspirated p"), "{stripped}");
}

const COLOR_GROUPED_SIDECAR: &str = include_str!(
    "../../../../tests/fixtures/highlights_ref/color_grouped_sidecar.md"
);

#[test]
fn color_grouped_title_prefixed_marker_is_excluded() {
    let annotations = parse_sidecar_markdown(COLOR_GROUPED_SIDECAR);
    assert_eq!(annotations.len(), 3, "{annotations:?}");
    assert!(
        annotations
            .iter()
            .all(|annotation| annotation.page_label.is_none()),
        "color groups stay page-less: {annotations:?}"
    );
    assert!(
        is_sidecar_marker_mirror(&annotations[0]),
        "title-prefixed marker must be excluded: {:?}",
        annotations[0]
    );
    assert_eq!(annotations[1].kind, SidecarAnnotationKind::Highlight);
    assert_eq!(annotations[1].text, "A genuine highlight.");
    assert_eq!(
        annotations[1].comment.as_deref(),
        Some("A genuine comment.")
    );
    assert_eq!(annotations[2].kind, SidecarAnnotationKind::StandaloneNote);
    assert_eq!(annotations[2].text, "A genuine standalone note.");

    let sidecar = super::SidecarInput {
        path: PathBuf::from("example.md"),
        annotations,
    };
    let rendered = super::render_sidecar_highlights(
        &test_config(),
        Path::new("/tmp/bob/lib/example.pdf"),
        Path::new("/tmp/bob/ref/example.md"),
        &super::ParsedNote::empty(),
        &sidecar,
        false,
    )
    .expect("render color-grouped sidecar");
    assert_eq!(rendered.count, 2, "{}", rendered.content);
    assert!(
        rendered.content.contains("A genuine highlight."),
        "{}",
        rendered.content
    );
    assert!(
        rendered.content.contains("A genuine standalone note."),
        "{}",
        rendered.content
    );
    assert!(
        !rendered.content.contains("remote_sase_agents_consolidated"),
        "marker title must not render: {}",
        rendered.content
    );
    assert!(
        !rendered.content.contains("[!note] - status:"),
        "marker mirror must not render: {}",
        rendered.content
    );
    assert!(
        !rendered.content.contains("### "),
        "color groups render without page headings: {}",
        rendered.content
    );
}

#[test]
fn linked_quote_hard_wrap_starting_with_hash_stays_quote_text() {
    // bob-cli-ba (gates): the bare `# Set default agent` wrap line is quote
    // text, not a heading to filter, and the rest of the quote is not a
    // Comment. Fixture mirrors
    // ~/bob/lib/docs/gastown_readme.textbundle/text.markdown page 8.
    let annotations = parse_sidecar_markdown(
        "\
#### [Page 8](highlights://gastown_readme#page=8)

##### 2026-06-15:

> # Set custom agent command
gt config agent set claude-glm
> \"claude-glm --model glm-4\"
gt config agent set codex-low \"codex
> --thinking low\"
# Set default agent
gt config default-agent
> claude-glm
",
    );

    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].kind, SidecarAnnotationKind::Highlight);
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 8"));
    assert!(
        annotations[0].text.contains("# Set default agent"),
        "hard-wrapped `# ` line must stay quote text: {:?}",
        annotations[0].text
    );
    assert!(
        annotations[0].text.contains("gt config default-agent"),
        "quote remainder must stay quote text: {:?}",
        annotations[0].text
    );
    assert_eq!(annotations[0].comment, None);
}

#[test]
fn linked_quote_hard_wrap_with_xml_lead_stays_quote_text() {
    // bob-cli-ba (gates): the bare `# should start with <?xml` wrap line is
    // quote text. Fixture mirrors
    // ~/bob/lib/chat/sase_listen_antennapod_setup.md page 4.
    let annotations = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://sase_listen_antennapod_setup#page=4)

##### 2026-10-03:

> tailscale serve statuscurl -fsS \"$FEED_URL\" | head -c 200# :443
> → sase_gateway:8443/<token> → feed dir
# should start with <?xml
> … <rss
",
    );

    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].kind, SidecarAnnotationKind::Highlight);
    assert!(
        annotations[0].text.contains("# should start with <?xml"),
        "hard-wrapped `# ` line must stay quote text: {:?}",
        annotations[0].text
    );
    assert_eq!(annotations[0].comment, None);
}

#[test]
fn linked_quote_continuation_stops_at_annotation_date_header() {
    // A Highlights annotation-date header directly after a quote line never
    // continues the quote; it is filtered as a heading and starts no comment.
    let annotations = parse_sidecar_markdown(
        "\
#### [Page 2](highlights://example#page=2)

> Quoted text.
##### 2026-10-03:
",
    );

    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].text, "Quoted text.");
    assert_eq!(annotations[0].comment, None);
}

#[test]
fn linked_sidecar_level_one_sticky_is_not_a_page_break() {
    // Gates: in a `####`-paged sidecar the level-1 `# P values` sticky stays
    // in its chunk instead of splitting the page stream.
    let annotations = parse_sidecar_markdown(
        "\
#### [Page 1](highlights://example#page=1)

##### 2026-06-03:

> A highlight on page one.

---

# P values

The sticky text.

---

#### [Page 2](highlights://example#page=2)

##### 2026-06-03:

> A highlight on page two.
",
    );

    assert_eq!(annotations.len(), 3);
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 1"));
    assert_eq!(annotations[1].kind, SidecarAnnotationKind::StandaloneNote);
    assert_eq!(
        annotations[1].page_label.as_deref(),
        Some("Page 1"),
        "level-1 page-shaped sticky must not split the page stream: {annotations:?}"
    );
    assert!(annotations[1].text.contains("The sticky text."));
    assert_eq!(annotations[2].page_label.as_deref(), Some("Page 2"));
}

#[test]
fn simple_sidecar_level_one_stickies_are_not_page_breaks() {
    // Gates: in a `##`-paged sidecar the level-1 `# Page turners` and
    // `# Page layout` stickies stay in their chunks.
    let annotations = parse_sidecar_markdown(
        "\
## Page 1

> A highlight on page one.

---

# Page turners

Sticky about page turners.

---

# Page layout

Sticky about page layout.

---

## Page 2

> A highlight on page two.
",
    );

    assert_eq!(annotations.len(), 4);
    assert_eq!(annotations[0].page_label.as_deref(), Some("Page 1"));
    for sticky in &annotations[1..3] {
        assert_eq!(sticky.kind, SidecarAnnotationKind::StandaloneNote);
        assert_eq!(
            sticky.page_label.as_deref(),
            Some("Page 1"),
            "level-1 page-shaped sticky must not split the page stream: {annotations:?}"
        );
    }
    assert!(annotations[1].text.contains("page turners"));
    assert!(annotations[2].text.contains("page layout"));
    assert_eq!(annotations[3].page_label.as_deref(), Some("Page 2"));
}

#[test]
fn linked_page_headings_split_after_a_simple_marker_page() {
    // A linked `[Page N](highlights://…)` heading is a page break at any
    // level, even after a simple `## Page 1` marker page. A level-1
    // `# P values` sticky still stays in its chunk.
    let annotations = parse_sidecar_markdown(
        "\
## Page 1

- status: wip

---

#### [Page 11](highlights://example#page=11)

> Quote on page eleven.

---

# P values

The sticky text.

---

#### [Page 12](highlights://example#page=12)

> Quote on page twelve.
",
    );

    assert_eq!(annotations.len(), 4, "{annotations:?}");
    let labels: Vec<_> = annotations
        .iter()
        .map(|annotation| annotation.page_label.as_deref())
        .collect();
    assert_eq!(
        labels,
        [
            Some("Page 1"),
            Some("Page 11"),
            Some("Page 11"),
            Some("Page 12")
        ],
        "{annotations:?}"
    );
    assert_eq!(annotations[2].kind, SidecarAnnotationKind::StandaloneNote);
    assert!(
        annotations[2].text.contains("The sticky text."),
        "sticky stays in its chunk: {annotations:?}"
    );
}

#[test]
fn comment_first_line_hash_declares_for_highlights_and_images() {
    // A highlight comment whose first line is `# Name` declares; the stored
    // comment escapes it to `\# Name` but the heading is recorded.
    let highlights = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://example#page=4)

##### 2026-10-24:

> A quote.

# what is it
",
    );
    assert_eq!(highlights.len(), 1);
    assert_eq!(
        highlights[0].comment_section_heading.as_deref(),
        Some("what is it")
    );
    assert_eq!(highlights[0].comment.as_deref(), Some("\\# what is it"));

    // `Comment:` label prefix still declares.
    let labeled = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://example#page=4)

##### 2026-10-24:

> A quote.

Comment: # what is it
",
    );
    assert_eq!(
        labeled[0].comment_section_heading.as_deref(),
        Some("what is it")
    );

    // A user-typed `\# Name` first line never declares.
    let escaped = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://example#page=4)

##### 2026-10-24:

> A quote.

\\# what is it
",
    );
    assert_eq!(escaped[0].comment_section_heading, None);
    assert_eq!(escaped[0].comment.as_deref(), Some("\\# what is it"));

    // A `#` line after the first comment line never declares.
    let later = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://example#page=4)

##### 2026-10-24:

> A quote.

A note

# what is it
",
    );
    assert_eq!(later[0].comment_section_heading, None);
    assert!(later[0]
        .comment
        .as_deref()
        .unwrap_or_default()
        .contains("\\# what is it"));

    // Images declare the same way.
    let images = parse_sidecar_markdown(
        "\
#### [Page 4](highlights://example#page=4)

![Figure](assets/figure.png)

# what is it
",
    );
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].kind, SidecarAnnotationKind::Image);
    assert_eq!(
        images[0].comment_section_heading.as_deref(),
        Some("what is it")
    );
}

const COLOR_GROUPED_QUOTE_SIDECAR: &str = include_str!(
    "../../../../tests/fixtures/highlights_ref/color_grouped_quote_sidecar.md"
);

#[test]
fn color_grouped_quote_hard_wrap_stays_quote_text() {
    // bob-cli-bf: color-grouped exports use the same hard-wrap shape as
    // linked-page exports, so bare wrap lines stay in the quote and only the
    // blank-line-separated remark becomes the Comment.
    let annotations = parse_sidecar_markdown(COLOR_GROUPED_QUOTE_SIDECAR);
    assert_eq!(annotations.len(), 3, "{annotations:?}");
    assert!(
        annotations
            .iter()
            .all(|annotation| annotation.page_label.is_none()),
        "color groups stay page-less: {annotations:?}"
    );
    assert!(
        annotations
            .iter()
            .all(|annotation| !annotation.linked_page_style),
        "color groups are never linked-page style: {annotations:?}"
    );

    let quote = &annotations[0];
    assert_eq!(quote.kind, SidecarAnnotationKind::Highlight);
    assert!(
        quote.text.contains("Execution host first."),
        "quote head must stay: {:?}",
        quote.text
    );
    assert!(
        quote.text.contains("existing SASE mobile gateway there."),
        "bare wrap line must stay quote text: {:?}",
        quote.text
    );
    assert!(
        quote.text.contains("machines submit and monitor work as"),
        "resumed `>` line must stay quote text without its marker: {:?}",
        quote.text
    );
    assert!(
        !quote.text.contains('>'),
        "resumed lines must strip `>`: {:?}",
        quote.text
    );
    assert!(
        quote.text.contains("new\ncode.") || quote.text.contains("new code."),
        "tail wrap lines must stay quote text: {:?}",
        quote.text
    );
    assert_eq!(
        quote.comment.as_deref(),
        Some(
            "sase already seems to support launching an agent on remote machine B from local machine A?"
        ),
        "only the blank-line-separated remark is the comment: {quote:?}"
    );

    assert_eq!(annotations[1].kind, SidecarAnnotationKind::Highlight);
    assert_eq!(annotations[1].text, "A genuine highlight.");
    assert_eq!(
        annotations[1].comment.as_deref(),
        Some("A genuine comment.")
    );
    assert_eq!(annotations[2].kind, SidecarAnnotationKind::StandaloneNote);
    assert_eq!(annotations[2].text, "A genuine standalone note.");
}

#[test]
fn color_grouped_quote_continuation_stops_at_boundaries() {
    // Every ba boundary still ends the quote in color-grouped sidecars.
    for (tail, expected_text, expected_comment) in [
        (
            "Comment: revised comment",
            "Stable quoted text.",
            Some("revised comment"),
        ),
        (
            "Note: revised note",
            "Stable quoted text.",
            Some("revised note"),
        ),
        ("- status: wip", "Stable quoted text.", Some("status: wip")),
        ("##### 2026-06-04:", "Stable quoted text.", None),
        ("#### Yellow", "Stable quoted text.", None),
    ] {
        let contents = format!(
            "#### Yellow\n\n##### 2026-06-06:\n\n> Stable quoted text.\n{tail}\n"
        );
        let annotations = parse_sidecar_markdown(&contents);
        assert_eq!(annotations.len(), 1, "{tail}: {annotations:?}");
        assert_eq!(annotations[0].text, expected_text, "{tail}");
        assert_eq!(
            annotations[0].comment.as_deref(),
            expected_comment,
            "{tail}"
        );
    }
}

#[test]
fn return_link_strip_keeps_block_ids_stable() {
    let contents = "\
## Page 2

> grows about 2–3 tasks a day (What I verifiedᵈ, row 12)

---

> 1.4 What I verified ↩ p. 2ᵈ Text continues
";
    let plain = render_return_link_fixture(contents, false);
    let stripped = render_return_link_fixture(contents, true);
    assert_eq!(
        plain.block_ids_by_annotation_order,
        stripped.block_ids_by_annotation_order
    );
    assert!(
        stripped
            .content
            .contains("> [!quote] 1.4 What I verified Text continues"),
        "{}",
        stripped.content
    );
    assert!(!stripped.content.contains('↩'), "{}", stripped.content);
}
