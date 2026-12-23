//! `%c[N][!]*`: read the clipboard while the draft is still being typed.
//!
//! `capture-rewrite --expand-clip` is the only caller. The star is stripped
//! and the live `%c` left behind must be a site that capture accepts; only
//! then is the clipboard read, once. Plain text becomes ordinary bullets when
//! the edited draft is proved to write the same rows as the live `%c` would.
//! Anything else is saved as a pin, and the star becomes that pin's name.
//!
//! Nothing here plans a capture or opens a note beyond the routes the draft
//! names, so it is cheap enough to run on a keystroke.

use super::*;
use crate::native::capture_clip::{ClipPinStore, ClipPlanError, PinContents};
use crate::native::capture_editor_policies::EditorPolicies;
use crate::native::capture_language::{
    clip_placement::{editor_clip_anchor, line_error_at},
    question_answer::{answer_targets, in_answer_bullets, QuestionPolicy},
    split_physical_lines, AuthoredDepth, ClipAnchor, ClipToken, DraftRewrite,
    EditorItemParse, EditorMode, EditorParse, EditorParseOptions, Need,
    RawLine, RewriteRule, Severity, SpanKind, TextEdit,
};
use crate::native::capture_links;
use crate::native::gmail::ids::find_gmail_urls;
use crate::native::questions::draft::question_policy_for_draft;
use std::ops::Range;

/// More clipboard text than this stays out of the draft.
const MAX_BULLET_CHARACTERS: usize = 2000;
const RETRY: &str = "Retype the star to try again.";

/// Why a star was left as typed. `notices` say what happened and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipExpandRefusal {
    pub(crate) code: &'static str,
    pub(crate) notices: Vec<String>,
}

impl ClipExpandRefusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            notices: vec![message.into()],
        }
    }

    fn with_remedy(mut self, remedy: &str) -> Self {
        self.notices.push(remedy.to_string());
        self
    }
}

/// Expand the `%c[N][!]*` that ends at `cursor`. `Ok(None)` when the text
/// there is not such a site, so nothing was read; `Err` when it is one but
/// can't be expanded, which leaves the draft as typed.
pub(crate) fn expand_clip(
    raw: &str,
    cursor: usize,
    bob_dir: &Path,
) -> Result<Option<DraftRewrite>, ClipExpandRefusal> {
    let Some(star) = StarToken::ending_at(raw, cursor) else {
        return Ok(None);
    };
    let live = star.live_draft(raw);
    let questions = questions_for(&star, &live.text, bob_dir);
    let policies = EditorPolicies::load(bob_dir, &live.text)
        .with_questions(questions.clone());
    let parse = live.parse(&policies.options());
    let Some(site) = Site::of(&live, &parse, &policies)? else {
        return Ok(None);
    };
    let contents = read_clip(&star.request)?;
    let expansion =
        as_bullets(raw, &star, &live, &site, &contents).filter(|bullets| {
            // Clipboard text can name a route or hold a URL that the typed
            // draft doesn't, so the proof's policies must cover both.
            let wider =
                EditorPolicies::may_read_more(&bullets.draft.text, &live.text)
                    .then(|| {
                        let both =
                            format!("{}\n\n{}", live.text, bullets.draft.text);
                        EditorPolicies::load(bob_dir, &both)
                            .with_questions(questions)
                    });
            let policies = wider.as_ref().unwrap_or(&policies);
            bullets.is_proved(&live, &site, &contents, policies)
        });
    let expansion = match expansion {
        Some(bullets) => bullets,
        None => as_pin(raw, &star, &live, &site, contents, &policies)?,
    };
    Ok(Some(expansion.into_rewrite(raw)))
}

/// Which `!note:block-id` tasks with bullets to take as questions.
///
/// Beside an answer that is all of them: under any other task, capture refuses
/// the live and the expanded draft alike, so the vault need not say which it
/// is. In the bullets themselves it decides why the star is refused.
fn questions_for(
    star: &StarToken,
    live: &str,
    bob_dir: &Path,
) -> QuestionPolicy {
    if in_answer_bullets(live, star.range.start) {
        question_policy_for_draft(bob_dir, live)
    } else {
        QuestionPolicy::new(answer_targets(live))
    }
}

/// A whole `%c[N][!]*` in the typed draft.
struct StarToken {
    range: Range<usize>,
    /// What the token asks for without its star.
    request: ClipRequest,
}

impl StarToken {
    fn ending_at(raw: &str, cursor: usize) -> Option<Self> {
        let (before, after) = (raw.get(..cursor)?, raw.get(cursor..)?);
        if after.starts_with(|next: char| !next.is_whitespace()) {
            return None;
        }
        let start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| ch.is_whitespace())
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        match capture_language::parse_clip_token(&before[start..])? {
            ClipToken::Complete(request) if request.is_pending() => {
                Some(Self {
                    range: start..cursor,
                    request: request.without_star(),
                })
            }
            _ => None,
        }
    }

    /// The draft as it would read had the star never been typed.
    fn live_draft(&self, raw: &str) -> Draft {
        let token = self.range.start..self.range.end - 1;
        let mut text = raw.to_string();
        text.remove(token.end);
        Draft {
            text,
            token: Some(token),
        }
    }
}

/// One version of the draft, and its clip token for the site being expanded.
struct Draft {
    text: String,
    token: Option<Range<usize>>,
}

impl Draft {
    fn parse(&self, options: &EditorParseOptions<'_>) -> EditorParse {
        capture_language::parse_for_editor_with(&self.text, options)
    }

    fn line_at(&self, at: usize) -> Option<RawLine<'_>> {
        split_physical_lines(&self.text)
            .into_iter()
            .find(|line| line.start <= at && at <= line.end)
    }

    fn is_token(&self, start: usize, end: usize) -> bool {
        self.token
            .as_ref()
            .is_some_and(|token| token.start == start && token.end == end)
    }

    /// The item and wire anchor that own this draft's token.
    fn owner<'p>(
        &self,
        parse: &'p EditorParse,
    ) -> Option<(&'p EditorItemParse, ClipAnchor)> {
        let token = self.token.as_ref()?;
        let item = parse.items.iter().find(|item| {
            item.spans.iter().any(|span| {
                span.kind == SpanKind::Directive
                    && self.is_token(span.start, span.end)
            })
        })?;
        Some((item, editor_clip_anchor(item, token.start, token.end)))
    }
}

/// Where the bullets of one site belong among its item's own bullets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SitePlace {
    /// After every bullet of the item.
    Parent,
    /// After the subtree of the bullet at this index.
    Child(usize),
    /// In place of the bullet at this index.
    Slot(usize),
}

/// The accepted clip site behind the star, read from the live draft.
struct Site {
    item: usize,
    place: SitePlace,
    /// Level of the site's own bullets.
    depth: AuthoredDepth,
    anchor: ClipAnchor,
    /// The live draft offset that new sibling lines follow.
    insert_at: usize,
}

impl Site {
    /// `Ok(None)` when the grammar keeps the token as text. A site that takes
    /// no `%c` refuses with the sentence that `%c` itself gets there.
    fn of(
        live: &Draft,
        parse: &EditorParse,
        policies: &EditorPolicies,
    ) -> Result<Option<Self>, ClipExpandRefusal> {
        let token = live.token.clone().expect("the live draft has its token");
        let Some((item, anchor)) = live.owner(parse) else {
            // Some lines take no clip token at all, and say so about it.
            let refusal = parse.diagnostics.iter().find(|diagnostic| {
                diagnostic.severity == Severity::Error
                    && diagnostic.range == Some((token.start, token.end))
            });
            return match refusal {
                Some(error) => Err(ClipExpandRefusal::new(
                    error.code,
                    error.message.clone(),
                )),
                None => Ok(None),
            };
        };
        let Some(line) = live.line_at(token.start) else {
            return Ok(None);
        };
        if capture_language::template::analyze_for_capture(
            &live.text,
            Some(&policies.record),
        )
        .directive
        .is_some()
        {
            return Err(ClipExpandRefusal::new(
                "template_clipboard",
                capture_language::clip_placement::template_clip_error(),
            ));
        }
        let open = capture_language::open_before(&live.text, token.start);
        if open.link || open.code {
            return Err(ClipExpandRefusal::new(
                "clip_in_open_text",
                format!(
                    "Close the {} before the star, then retype it.",
                    if open.link { "`[[` link" } else { "code span" }
                ),
            ));
        }
        if let Some(error) = line_error_at(
            item,
            (token.start, token.end),
            (line.start, line.end),
        ) {
            return Err(ClipExpandRefusal::new(
                error.code,
                error.message.clone(),
            ));
        }
        let child = item.sub_bullets.iter().position(|bullet| {
            bullet.clip.is_some()
                && bullet.source.as_ref().is_some_and(|source| {
                    source.start <= token.start && token.end <= source.end
                })
        });
        let (place, depth, insert_at) = match child {
            Some(index) => {
                let bullet = &item.sub_bullets[index];
                if bullet.slot {
                    (SitePlace::Slot(index), bullet.depth, line.end)
                } else {
                    let below = AuthoredDepth::from_level(
                        bullet.depth.level().saturating_add(1),
                    )
                    .unwrap_or(bullet.depth);
                    let last = item.sub_bullets
                        [index..subtree_end(&item.sub_bullets, index)]
                        .last()
                        .and_then(|bullet| bullet.source.as_ref())
                        .map_or(line.end, |source| source.end);
                    (SitePlace::Child(index), below, last)
                }
            }
            None => {
                let last = split_physical_lines(&live.text)
                    .get(item.line_start.saturating_sub(1)..)
                    .unwrap_or_default()
                    .iter()
                    .take((item.line_end + 1).saturating_sub(item.line_start))
                    .rev()
                    .find(|line| !line.text.trim().is_empty())
                    .map_or(line.end, |line| line.end);
                (SitePlace::Parent, AuthoredDepth::FIRST, last)
            }
        };
        Ok(Some(Self {
            item: item.index,
            place,
            depth,
            anchor,
            insert_at,
        }))
    }
}

/// The index after the last bullet nested below `bullets[index]`.
fn subtree_end(bullets: &[AuthoredSubBullet], index: usize) -> usize {
    let level = bullets[index].depth.level();
    bullets[index + 1..]
        .iter()
        .position(|bullet| bullet.depth.level() <= level)
        .map_or(bullets.len(), |after| index + 1 + after)
}

/// Read the clipboard once for one site, exactly as capture would.
fn read_clip(request: &ClipRequest) -> Result<PinContents, ClipExpandRefusal> {
    let live = match capture_clip::read_clipboard() {
        Ok(text) => text,
        Err(error) if error == capture_clip::CLIPBOARD_EMPTY => {
            return Err(ClipExpandRefusal::new(
                "clipboard_empty",
                "Clipboard empty. Copy text and retype the star.",
            ));
        }
        Err(error) => {
            return Err(ClipExpandRefusal::new("clipboard_unavailable", error)
                .with_remedy(RETRY));
        }
    };
    let count = request.count().unwrap_or(1);
    let contents = if count == 1 {
        PinContents::of_current(&live, request.as_file)
    } else {
        let history =
            capture_clip::read_clipboard_history_with_current(live, count)
                .map_err(|error| {
                    ClipExpandRefusal::new(
                        error.code.unwrap_or("clipboard_unavailable"),
                        error.message,
                    )
                    .with_remedy(RETRY)
                })?;
        PinContents::of_history(&history, request.as_file)
    };
    contents.map_err(|error: ClipPlanError| {
        ClipExpandRefusal::new(
            error.capture_code().unwrap_or("clip_unusable"),
            error.message(),
        )
        .with_remedy(RETRY)
    })
}

/// One finished edit of the typed draft.
struct Expansion {
    edit: TextEdit,
    summary: String,
    /// The edited draft, with its clip token when one remains.
    draft: Draft,
    /// The texts of the bullets it added, in order.
    bullets: Vec<String>,
}

impl Expansion {
    fn new(raw: &str, edit: TextEdit, summary: String) -> Self {
        let text = capture_language::apply_text_edits(
            raw,
            std::slice::from_ref(&edit),
        );
        Self {
            edit,
            summary,
            draft: Draft { text, token: None },
            bullets: Vec::new(),
        }
    }

    fn into_rewrite(self, raw: &str) -> DraftRewrite {
        debug_assert!(self.draft.text != raw);
        DraftRewrite {
            rule: Some(RewriteRule::ExpandClip),
            cursor: Some(self.edit.start + self.edit.replacement.len()),
            text: self.draft.text,
            edits: vec![self.edit],
            summary: Some(self.summary),
            notices: Vec::new(),
            alias: None,
        }
    }

    /// Whether these bullets say, and write, exactly what the live site does.
    fn is_proved(
        &self,
        live: &Draft,
        site: &Site,
        contents: &PinContents,
        policies: &EditorPolicies,
    ) -> bool {
        // Capture shortens a Gmail link it knows in a bullet, never in a clip.
        if self
            .bullets
            .iter()
            .any(|text| !find_gmail_urls(text).is_empty())
        {
            return false;
        }
        let options = policies.options();
        let expected = Meaning::of(live, &live.parse(&options)).with_bullets(
            site.item,
            site.place,
            site.depth,
            &self.bullets,
        );
        expected == Meaning::of(&self.draft, &self.draft.parse(&options))
            && stays_plain(&self.bullets, &options)
            && writes_the_same_rows(
                live,
                &self.draft,
                site,
                contents,
                &policies.capture_options(),
            )
    }
}

/// Whether `texts` are plain bullets below any task. `[ ] item` is text below
/// a note but a requirement below a task, and the draft can still change.
fn stays_plain(texts: &[String], options: &EditorParseOptions<'_>) -> bool {
    let mut bare = Draft {
        text: "Task".to_string(),
        token: None,
    };
    let expected = Meaning::of(&bare, &bare.parse(options)).with_bullets(
        0,
        SitePlace::Parent,
        AuthoredDepth::FIRST,
        texts,
    );
    for text in texts {
        bare.text.push_str("\n- ");
        bare.text.push_str(text);
    }
    expected == Meaning::of(&bare, &bare.parse(options))
}

/// Draw the clip as bullets below its anchor, or in its slot. `None` when the
/// clip is not short plain text.
fn as_bullets(
    raw: &str,
    star: &StarToken,
    live: &Draft,
    site: &Site,
    contents: &PinContents,
) -> Option<Expansion> {
    let bullets = contents.plain_lines()?;
    let characters = bullets
        .iter()
        .map(|text| text.chars().count())
        .sum::<usize>();
    if characters > MAX_BULLET_CHARACTERS {
        return None;
    }
    let eol = capture_language::preferred_eol(raw);
    let line = live.line_at(star.range.start)?;
    let prefix = match site.place {
        // A slot keeps its own marker.
        SitePlace::Slot(_) => raw[line.start..star.range.start].to_string(),
        _ => format!("{}- ", "  ".repeat(usize::from(site.depth.level()) - 1)),
    };
    let rows = bullets
        .iter()
        .map(|text| format!("{prefix}{text}"))
        .collect::<Vec<_>>()
        .join(eol);
    let edit = if matches!(site.place, SitePlace::Slot(_)) {
        TextEdit {
            start: star.range.start,
            end: site.insert_at + 1,
            replacement: rows[prefix.len()..].to_string(),
        }
    } else {
        // Every later offset in the typed draft is one star further on.
        let insert_at = site.insert_at + 1;
        let removed = with_separator(raw, line.start, &star.range);
        TextEdit {
            start: removed.start,
            end: insert_at,
            replacement: format!(
                "{}{eol}{rows}",
                raw.get(removed.end..insert_at)?
            ),
        }
    };
    let noun = if bullets.len() == 1 {
        "bullet"
    } else {
        "bullets"
    };
    let summary = format!("Added {} {noun} from the clipboard", bullets.len());
    Some(Expansion {
        bullets,
        ..Expansion::new(raw, edit, summary)
    })
}

/// The token plus one adjoining space: the one before it when text comes
/// first on its line, otherwise the one after.
fn with_separator(
    raw: &str,
    line_start: usize,
    token: &Range<usize>,
) -> Range<usize> {
    let before = &raw[line_start..token.start];
    let body = before
        .trim_start()
        .trim_start_matches(['-', '*', '+'])
        .trim();
    let space = |ch: &char| matches!(ch, ' ' | '\t');
    if !body.is_empty()
        && before.chars().next_back().as_ref().is_some_and(space)
    {
        return token.start - 1..token.end;
    }
    let after = raw[token.end..].chars().next();
    token.start..token.end + usize::from(after.as_ref().is_some_and(space))
}

/// Save the clip and name it where the star was typed.
fn as_pin(
    raw: &str,
    star: &StarToken,
    live: &Draft,
    site: &Site,
    contents: PinContents,
    policies: &EditorPolicies,
) -> Result<Expansion, ClipExpandRefusal> {
    let unsaved = |error: String| {
        ClipExpandRefusal::new("clip_not_saved", error).with_remedy(RETRY)
    };
    let name = contents
        .name()
        .map_err(|error| unsaved(error.to_string()))?;
    let token = ClipRequest::pinned(name.clone())
        .with_as_file(contents.as_file)
        .token();
    let start = star.range.start;
    let mut expansion = Expansion::new(
        raw,
        TextEdit {
            start,
            end: star.range.end,
            replacement: token.clone(),
        },
        format!("Saved the clip as `{token}`"),
    );
    expansion.draft.token = Some(start..start + token.len());
    let options = policies.options();
    let parse = expansion.draft.parse(&options);
    let same_owner =
        expansion.draft.owner(&parse).is_some_and(|(item, anchor)| {
            item.index == site.item && anchor == site.anchor
        });
    if !same_owner
        || Meaning::of(live, &live.parse(&options))
            != Meaning::of(&expansion.draft, &parse)
    {
        return Err(ClipExpandRefusal::new(
            "clip_not_placed",
            format!(
                "`{}` can't be expanded here. Remove the star to read the clipboard at capture.",
                star.request.clone().pending().token()
            ),
        ));
    }
    ClipPinStore::open()
        .save(contents, chrono::Utc::now(), raw)
        .map_err(|error| unsaved(error.to_string()))?;
    Ok(expansion)
}

/// Everything a draft says to capture, without where it says it. The expanded
/// site's own token is left out, so two spellings of one draft compare equal.
#[derive(Debug, PartialEq)]
struct Meaning {
    spans: Vec<(SpanKind, String)>,
    links: Vec<(SpanKind, String)>,
    diagnostics: Vec<(Severity, &'static str, String, Option<String>)>,
    global: Option<(EditorMode, Option<String>, Vec<Need>)>,
    items: Vec<ItemMeaning>,
}

#[derive(Debug, PartialEq)]
struct ItemMeaning {
    mode: EditorMode,
    body: String,
    route: Option<String>,
    section: Option<String>,
    block_id: Option<String>,
    needs: Vec<Need>,
    list: Option<(String, Option<String>, usize, usize)>,
    spans: Vec<(SpanKind, String)>,
    bullets: Vec<AuthoredSubBullet>,
}

impl Meaning {
    fn of(draft: &Draft, parse: &EditorParse) -> Self {
        let text = |start: usize, end: usize| {
            draft.text.get(start..end).unwrap_or_default().to_string()
        };
        let spans = |spans: &[capture_language::Span]| {
            spans
                .iter()
                .filter(|span| !draft.is_token(span.start, span.end))
                .map(|span| (span.kind, text(span.start, span.end)))
                .collect::<Vec<_>>()
        };
        Self {
            spans: spans(&parse.spans),
            links: spans(&capture_links::wikilink_spans(&draft.text)),
            diagnostics: parse
                .diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.severity,
                        diagnostic.code,
                        diagnostic.message.clone(),
                        diagnostic.range.map(|(start, end)| text(start, end)),
                    )
                })
                .collect(),
            global: parse.global_destination.as_ref().map(|global| {
                (global.mode, global.route.clone(), global.needs.clone())
            }),
            items: parse
                .items
                .iter()
                .map(|item| ItemMeaning {
                    mode: item.mode,
                    body: item.body.clone(),
                    route: item.route.clone(),
                    section: item.section.clone(),
                    block_id: item.block_id.clone(),
                    needs: item.needs.clone(),
                    list: item.list.as_ref().map(|list| {
                        (
                            list.route.clone(),
                            list.section.clone(),
                            list.position,
                            list.count,
                        )
                    }),
                    spans: spans(&item.spans),
                    bullets: item
                        .sub_bullets
                        .iter()
                        .map(|bullet| draft.placeless(bullet))
                        .collect(),
                })
                .collect(),
        }
    }

    /// This draft with `texts` as plain bullets at `place` in its item `item`.
    fn with_bullets(
        mut self,
        item: usize,
        place: SitePlace,
        depth: AuthoredDepth,
        texts: &[String],
    ) -> Self {
        let Some(item) = self.items.get_mut(item) else {
            return self;
        };
        let replaced = match place {
            SitePlace::Parent => item.bullets.len()..item.bullets.len(),
            SitePlace::Child(index) => {
                let end = subtree_end(&item.bullets, index);
                end..end
            }
            SitePlace::Slot(index) => index..index + 1,
        };
        item.bullets.splice(
            replaced,
            texts
                .iter()
                .map(|text| AuthoredSubBullet::new(text.clone(), depth)),
        );
        self
    }
}

impl Draft {
    /// `bullet` without its position, or the clip request of this site.
    fn placeless(&self, bullet: &AuthoredSubBullet) -> AuthoredSubBullet {
        let owns_token = self.token.as_ref().is_some_and(|token| {
            bullet.source.as_ref().is_some_and(|source| {
                source.start <= token.start && token.end <= source.end
            })
        });
        AuthoredSubBullet {
            source: None,
            clip: bullet.clip.clone().filter(|_| !owns_token),
            ..bullet.clone()
        }
    }
}

/// Whether capture assembles the same child rows for every item of both
/// drafts. The live site gets the clip's planned rows, and every other site a
/// row that marks its place.
fn writes_the_same_rows(
    live: &Draft,
    expanded: &Draft,
    site: &Site,
    contents: &PinContents,
    options: &CaptureParseOptions<'_>,
) -> bool {
    let parse = |draft: &Draft| {
        capture_language::parse_capture_draft_with_options_coded(
            &draft.text,
            None,
            None,
            options,
        )
        .ok()
        .map(|draft| draft.items)
    };
    let (Some(live_items), Some(expanded_items)) =
        (parse(live), parse(expanded))
    else {
        return false;
    };
    let rows = |draft: &Draft, items: &[ParsedCaptureItem]| {
        let mut others = 0usize;
        items
            .iter()
            .map(|item| {
                child_row_texts(&item.parsed, |owner, indent, style| {
                    if item.index == site.item && draft.owns(owner, item) {
                        return contents
                            .plain_rows(indent, style)
                            .unwrap_or_default();
                    }
                    others += 1;
                    vec![format!("{indent}\u{0}{others}")]
                })
                .ok()
            })
            .collect::<Option<Vec<_>>>()
    };
    live_items.len() == expanded_items.len()
        && live_items
            .iter()
            .zip(&expanded_items)
            .filter(|(item, _)| item.index == site.item)
            .all(|(before, after)| {
                takes_plain_bullets(before)
                    && before.parsed.kind == after.parsed.kind
                    && before.parsed.route == after.parsed.route
                    && before.parsed.body == after.parsed.body
            })
        && match (rows(live, &live_items), rows(expanded, &expanded_items)) {
            (Some(before), Some(after)) => before == after,
            _ => false,
        }
}

impl Draft {
    /// Whether this draft's token is the site `owner` of `item`.
    fn owns(&self, owner: ClipSiteOwner, item: &ParsedCaptureItem) -> bool {
        let Some(token) = &self.token else {
            return false;
        };
        let holder =
            item.parsed
                .sub_bullets
                .iter()
                .enumerate()
                .find(|(_, bullet)| {
                    bullet.clip.is_some()
                        && bullet.source.as_ref().is_some_and(|source| {
                            source.start <= token.start
                                && token.end <= source.end
                        })
                });
        match (owner, holder) {
            (ClipSiteOwner::Parent, None) => true,
            (ClipSiteOwner::Child { ordinal }, Some((index, bullet))) => {
                child_site_ordinal(index, bullet) == ordinal
            }
            _ => false,
        }
    }
}

/// A new task, or a note bullet with text, whose own children are plain
/// notes. Its writer puts an authored bullet and a clipboard row through the
/// same steps; other writers stamp, number, or file them apart.
fn takes_plain_bullets(item: &ParsedCaptureItem) -> bool {
    let parsed = &item.parsed;
    matches!(
        parsed.kind,
        CaptureKind::Task
            | CaptureKind::TaskWithBlockId { .. }
            | CaptureKind::Bullet { .. }
    ) && !parsed.body.trim().is_empty()
        && item.list.is_none()
        && parsed.merge_in.is_none()
        && parsed.sase_block.is_no_edit()
        && parsed.sub_bullets.iter().all(|bullet| {
            let plain = AuthoredSubBullet {
                source: bullet.source.clone(),
                clip: bullet.clip.clone(),
                slot: bullet.slot,
                ..AuthoredSubBullet::new(bullet.body.clone(), bullet.depth)
            };
            plain == *bullet
        })
}

#[cfg(test)]
mod tests;
