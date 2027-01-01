use std::{
    ffi::OsString,
    io::{self, IsTerminal, Read},
    iter,
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;

use super::{
    capture::clip_expand,
    capture_editor_policies::EditorPolicies,
    capture_flag_guard,
    capture_language::{
        self, AliasStamp, DraftRewrite, RewritePolicies, RewriteRule,
        SaseAutoFill, SigilAliasTip, TextEdit,
    },
    env as bob_env,
    style::Styler,
};

const COMMAND_NAME: &str = "bob capture-rewrite";

/// Bump only for a breaking change to the JSON object below; new optional
/// fields keep version 1.
const SCHEMA_VERSION: u32 = 1;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    if let Some(hit) = capture_flag_guard::find_unknown_flag(
        &args,
        &capture_flag_guard::capture_rewrite_spec(),
    ) {
        let message =
            capture_flag_guard::unexpected_argument_message(&hit.flag);
        if hit.format_json {
            return print_error(&message, OutputFormat::Json);
        }
        return print_clap_error(
            command.error(clap::error::ErrorKind::UnknownArgument, message),
        );
    }
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let cursor = matches.get_one::<usize>("cursor").copied();
    let raw_text = match raw_text_from_matches(&matches) {
        Ok(raw_text) => raw_text,
        Err(error) => return print_error(&error, output_format),
    };
    if capture_language::normalize_task_text(&raw_text).is_empty() {
        return print_error(&missing_text_error(), output_format);
    }
    if let Some(position) = cursor
        && (position > raw_text.len() || !raw_text.is_char_boundary(position))
    {
        return print_error(
            "--cursor must be a UTF-8 byte boundary within TEXT",
            output_format,
        );
    }

    let result = match cursor {
        Some(position) if matches.get_flag("expand_clip") => {
            CaptureRewriteResult::expand_clip(raw_text, position)
        }
        _ => CaptureRewriteResult::new(raw_text, cursor),
    };
    print_success(&result, output_format);
    0
}

fn missing_text_error() -> String {
    capture_language::missing_text_error()
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Apply the capture grammar's automatic draft rewrites")
        .long_about(
            "Apply the capture grammar's editor typing assists to TEXT and \
report the resulting edits, cursor, and a human summary.\n\n\
The command takes no --bob-dir, and without -C/--expand-clip it is \
read-only: every rewrite is purely \
lexical except bounded route-policy reads. When the byte before --cursor is `/` \
at a first-level bullet start (`- /`), it reads notebook route frontmatter \
from the configured vault (BOB_DIR) to decide whether `- /` becomes `- #`. \
When the byte before --cursor is `/` or `#` glued to a single-`@` route \
(`@eat/`), it reads that one album head to decide whether `/` stays literal. \
When the cursor follows the space in an authored dash-bullet `- [ ` start, it \
reads notebook route metadata, and record route metadata when applicable, so \
the shared capture resolver can decide whether the marker is a requirement. \
When the cursor ends a lone-star bullet body (`- *`, or `- **` with the \
caret between the pair), it reads the same route metadata so the shared \
editor parser can decide whether that position admits a drawer container. \
When the byte before --cursor is `,` or `+` and the draft has a record \
route (`@album/stem`), it reads that album's head so a comma on record-note \
text aliases `+` as `record_ref` and a typed `+` teaches the `record_ref` \
tip. When an exact `%sa` ends at --cursor where the marker could expand, it \
reads the config and the notes the draft's routes name, exactly as the \
`capture-complete` menu does. \
Every other rewrite never opens the vault and never touches the filesystem, \
and only -C/--expand-clip reads the clipboard. The rules are described below.\n\n\
Block-ID separator toggle (requires --cursor): typing '^' immediately after \
a complete plain '@route:id' or '@route+id', ':' after '@route^id' or \
'@route+id', or '+' after '@route:id' or '@route^id' consumes that character \
and switches the separator. Typing ':' right after a sealed '@route^id@' \
gives '@route:id@', and '^' after '@route:id@' gives '@route^id@'. A glued \
'.' after '@route:id' / '@route^id' switches between ':' and '^' \
('@route:id.' becomes '@route^id', and '@route^id.' becomes '@route:id'); \
after '@route+id' it switches to '@route^id' like '^' (a second '.' then gives \
'@route:id'), except in transfer slots, where it stays literal. A glued ',' after '@route:id' or \
'@route^id' switches to '@route+id' exactly like '+', including transfer \
and '<' source slots; after '@route+id' it still inserts ' +' for the next \
parent pick, and after a seal it stays literal. Sealed '@route:id@.' and \
'@route^id@.' also switch between the two sealed forms. A glued '.' also \
switches complete task-bullet IDs between ':id' and '^id'. For example, \
'@file:id+' becomes \
'@file+id', '@file^id+' becomes '@file+id', \
'@file+id^' becomes '@file^id', '@file+id:' becomes '@file:id', \
'@file^id@:' becomes '@file:id@', and '@file:id@^' becomes '@file^id@' \
(`switch_block_id_separator`). The caret stays just past the unchanged ID \
(and seal, when sealed). Task IDs at the end of task-list bullets and \
project-note task bullets also switch: ':id^' becomes '^id', '^id:' becomes \
':id', and a glued '.' switches between the two, including nested lines. \
Only the token ending at --cursor is examined; \
the key must sit against the ID (or seal) with no space, and it must end the token. \
Suffixes already inside the token ('#name', '=...'), '@@', '@!', standalone \
'^route:id', '&note:id', '!note:id', incomplete \
markers, same-separator repeats after a seal, '+' after a seal, and tokens the \
contextual parser does not select are left unchanged. On a `>` transfer \
line, '+' after '@route:id' or '@route^id' in a source or destination slot \
switches to '@route+id' ('@inbox:bench+ > @db' becomes '@inbox+bench > \
@db', '@a+x > @c:tid+' becomes '@a+x > @c+tid'); ':' or '^' after a \
transfer '+id' stays literal, since it would break the transfer. Without \
--cursor this \
rule is skipped rather than searching the draft.\n\n\
Relation-label pipe attach (requires --cursor): typing '|' after \
whitespace that follows a relation token deletes that whitespace, so \
'~note:id |' becomes '~note:id|'. Only the '|' token ending at --cursor \
is examined; it fires only where bob's completion grammar would open a \
'relation_label' field, so prose pipes, mid-line relations, \
already-labelled tokens, partial targets, escapes, and newlines are \
left unchanged. The caret lands just past the glued '|'. This is an editor \
assist: 'bob capture' and 'bob capture-parse' keep the literal ' |' \
text. Without --cursor this rule is skipped rather than searching the \
draft.\n\n\
Task-tag colon insertion (requires --cursor): typing lowercase 'o' \
immediately after '%' inserts ':' where the bare '%o' opens the TAGS menu, \
so 'Review %o' becomes 'Review %o:' with the caret after the colon. The bare \
token must end at --cursor and bob's completion grammar must prove the TAGS \
menu there; a caret inside '%o:hide' keeps its longer replacement, so no \
second colon is inserted. Escaped '\\%o', glued '50%o', mid-line 'Buy %o milk', \
'%off', existing suffixes, protected code spans, wikilinks, quoted names, \
fenced code, record field values, and template drafts stay literal. The rule is \
'insert_task_tag_colon', carries no alias object or tip, and runs before the \
sigil aliases below. 'bob capture' and 'bob capture-parse' keep the literal \
text. Without --cursor this rule is skipped rather than searching the \
draft.\n\n\
SASE recipe marker expansion (requires --cursor): typing lowercase 'a' \
immediately after '%s' replaces '%sa' with an indented recipe line beneath an \
eligible task's first line (using the draft's line ending and two spaces more \
than the first line's indentation), so 'Fix @work:demo %o:agent %sa' becomes \
'Fix @work:demo %o:agent \\n  %sase: ' with the caret after the space. A \
single trailing separator space is reused (the replacement ends at '%sase:' \
and the caret advances over that space). Typed alone on a line beneath the \
task, '%sa' expands in place and adds only missing indentation; typed as a \
whole child bullet ('- %sa'), the edit replaces the indentation, bullet \
prefix, and '%sa' so the bullet becomes the recipe line (never stripping a \
first-level bullet in an '@route' list). '%s' and \
'%s3' stay Schedule; '%SA', '%salt', '%sas', mid-token carets, following \
text, templates, protected code, and a second recipe or child fence stay \
literal. So does a line whose target is unfinished ('@work+', a bare '@') or \
whose route holds no recipe (a notebook, a record): '%sa' expands exactly \
where 'capture-complete' offers the '%sase:' row. The rule is 'expand_sase_directive', carries no alias object or tip, \
and runs before the other typing assists. 'bob capture' and \
'bob capture-parse' keep the literal text. Without --cursor this rule is \
skipped rather than searching the draft. With two or more 'agents.machines' \
in config, '%sa' stops at '%sase:' with no trailing space, where \
'capture-complete' lists the machines. With 'agents.capacity_pacing' on, the \
JSON also has 'fill' ('insert_at', 'text', 'cursor_after'), a second edit that \
writes 'auto' at the colon so bob picks the machine. 'text' and 'cursor' leave \
it out. On an existing task, apply it only when the preview reports the \
'existing_sase_block' state that 'fill.requires' names.\n\n\
SASE recipe separator (requires --cursor, and two or more 'agents.machines'): \
typing '#', '%', '+', or '{' right after '%sase:' inserts one space before \
it, so '%sase:#' becomes '%sase: #' and the default machine is kept. The rule \
is 'space_sase_recipe'; the recipe bytes stay as typed.\n\n\
Sigil alias (requires --cursor): typing '.' immediately after '@route' \
becomes '^', or ';' becomes ':', only where bob's completion grammar would \
open the corresponding Block ID picker. A '.' glued to a complete \
'@route:id' / '@route^id' toggles its separator instead of expanding as an \
alias. A whole-item ';' becomes ':' only \
where the Task Link picker opens. A '- .' or '- ;' first-level bullet in a \
sealed project-note item becomes '- ^' or '- :' where the Move picker would \
open, and '- ^.' becomes '- ^^'. A ';' typed right after an edge '%o' \
becomes ':' where the swapped '%o:' opens the TAGS menu at the token end \
(alias id 'task_tag_colon'), so 'Buy milk %o;' becomes 'Buy milk %o:'; a \
';' later in the token ('%o:ag;'), an escaped '\\%o;', and a glued '50%o;' \
stay literal. Typing '.' after a space or tab that \
follows body text becomes '@' wherever a bare '@' would open route completion \
and the item is not already routed. At an empty item start, '.' becomes '@' \
where the swapped '@' opens route completion; spaces or tabs may follow the \
caret. A continuation line or a '.' before existing title text stays literal. \
Other later lines of the same item stay literal. Bullet-body starts stay literal \
except for the first-level Work Log star alias below; checkbox starts, glued \
words, unclosed backtick spans, wikilinks, and positions with no route field \
stay literal. For example, 'Buy milk .' becomes 'Buy milk @', while \
'@errands.' still becomes '@errands^'. Once the item already owns a route \
marker, a spaced '.' tries '&' first and falls back to '@' only where '&' \
cannot open; otherwise a spaced '.' that does not become '@' becomes '&' \
wherever a bare '&' would open the Depends On picker. A spaced ';' that does \
not become ':' becomes '*' wherever a bare '*' would open the Blocks picker; \
both follow the same literal positions. For example, '@home .' becomes \
'@home &', 'Buy milk @foo:bar .' becomes 'Buy milk @foo:bar &', and \
'Buy milk ;' becomes 'Buy milk *'. Typing '/' becomes '#' wherever \
bob's completion grammar would open a '#' menu: task type, section, notebook \
section bullet, drawer and drawer bullet, Pomodoro name, named-start and \
past-session name, split type, merge destination, and wikilink heading. At an \
empty item start, '/' becomes '#' where the swapped '#' opens task_type; a \
space or tab immediately after the caret may precede existing title text, \
which stays in place. A '/' at the start of a continuation line, glued to a \
following word ('/usr'), or doubled stays literal. A '/' at a first-level bullet start in a \
notebook body becomes '#' exactly where the section menu opens, so '- /' \
becomes '- #'; under a notebook note it stays literal. Deciding that reads \
notebook route frontmatter from the configured vault (BOB_DIR). A '/' glued \
to a single-'@' album route stays literal ('@eat/' keeps the record route); \
a typed '#' still opens the section menu. Deciding that reads one album head \
from the configured vault. Those are the command's two bounded vault reads \
(notebook route frontmatter and one album head); '%sa' makes the same two. \
A record-note comma or '+' uses the same album-head read. A draft with no \
notebook bullet, no album-route '/' or '#', no record-route comma or '+', and \
no '%sa' reads no notes. \
A slash glued to a word, or right after another slash, stays \
literal. A '/' also stays literal where bob reads it as a field (the '=/' \
split, wikilink note paths, section and Pomodoro names); block-ID fields do \
not count. A '/' glued to a complete \
'@@route' collapses instead (see the global collapse below). A typed '/' and \
a typed '#' converge on the same menu. Typing '\\' becomes '%' wherever a bare \
'%' would open the directive menu: at either edge of an item line with only \
other markers between it and that edge, including an empty item start and an \
empty continuation line. A '\\' glued to a word ('\\word', '\\#fix'), doubled \
after another '\\', or anywhere the swapped '%' would not open that menu \
stays literal. For example, 'Buy milk \\' becomes \
'Buy milk %'. For example, '@cash,' becomes '@cash+', '@cash+goog-exit,' becomes \
'@cash+goog-exit +', and 'Buy milk ,' becomes 'Buy milk +'; '@errands.' \
and '@errands;' still become '@errands^' and '@errands:'. On record-note \
text a comma after whitespace becomes '+' with alias id 'record_ref' and \
the phrase 'on a record note'; a glued comma stays literal. Bob's completion \
grammar decides when a comma is eligible; prose and other picker contexts \
keep it literal. The aliases use the same picker behavior as the real sigils. \
Typing '=' after a \
space or tab aliases '~' only where a bare '~' would open the Links To \
relation picker. It stays literal at a line or bullet-body start, glued to a \
word, inside an unclosed backtick span, or inside a wikilink; 'Fix it =' \
becomes 'Fix it ~', while 'Fix it -' stays literal. Typing '=' after a bare \
'~' flips it to '~~' (Linked From), and '~~=' flips it back to '~' only \
where the result opens an empty Links To target. Inside x= tokens both - and \
. become ~ where the segment picker opens, for example 'x=2-' to 'x=2~' and \
'x=build1.' to 'x=build1~'. Typing a lowercase \
'x' or 's' that ends a close selection aliases '!' (complete) or '*' (park): \
'xx' becomes 'x!', 'xs' becomes 'x*', 'x=1=s' becomes 'x=1=*', and \
'@r:id=xx' becomes '@r:id=x!'. Competing wildcards ('x!s' to 'x!*') stay a \
viable prefix. The letters stay literal in past names ('x=1s'), after a \
dangling ',' or '@', on child bullets, and in prose. 'bob capture' and \
'bob capture-parse' keep the literal text. Typing '.' as the first token of a \
first-level Work Log bullet under a close that takes Work Log bullets ('x' or \
'x=') becomes '*' wherever bob's parser reads a bare '*' there as a star head: \
'x\n- .' becomes 'x\n- *'. It also fires right after the close on its own line ('x .' becomes 'x *', 'x= .' becomes 'x= *'). It stays literal on nested details, glued text, \
checkbox bullets, and link-form closes. Without --cursor this rule is \
skipped rather than searching the draft.\n\n\
Global destination collapse (requires --cursor): typing '#', '/', \
'^', '.', '+', or ',' glued to a complete '@@route' collapses it to \
'@route#', '@route^', or '@route+' respectively ('/' \
becomes '#', '.' becomes '^', ',' becomes '+'). The route must satisfy the \
route grammar, the trigger must sit at --cursor with a complete token \
boundary after it, and the collapsed form keeps the draft's other bytes. \
Bare '@@', spaced triggers, invalid routes, already-suffixed globals, \
escaped or quoted prose and code, and triggers earlier than the caret stay \
literal. The rule is 'collapse_global_destination', carries no alias object \
or tip, and runs ahead of the sigil aliases above. 'bob capture' and \
'bob capture-parse' keep the literal text. Without --cursor this rule is \
skipped rather than searching the draft.\n\n\
Relation direction toggle (requires --cursor): typing '~' or '=' immediately \
after a complete '~note:id' or '~~note:id' flips the direction and consumes \
the trigger. After a labelled relation, only '~' flips, because '=' is valid \
label text. The token must be glued to the trigger, be complete, and open a \
relation target or label in bob's completion grammar; spaced keys, protected or \
escaped tokens, partial or invalid relations, and text glued after the caret \
stay unchanged. The cursor lands just past the flipped relation, and the rule \
is 'toggle_relation_direction'. Without --cursor this rule is skipped rather \
than searching the draft.\n\n\
Requirement marker expansion (requires --cursor): when the space completes an \
authored dash-bullet start `- [ `, bob probes the draft with `[ ] ` and asks \
the shared capture resolver whether that exact marker is an admitted \
requirement. Only then does it return `- [ ] ` with the caret after the \
trailing space and rule 'expand_req_marker'. Notebook and record routes keep \
their ineligible checkbox behavior. Templates, pasted text, `bob capture`, \
and `bob capture-parse` are not rewritten. An editor client should absorb a \
typed `]` and then a space when those keys overtype the inserted marker; \
Backspace immediately after `[ ] ` should delete all four marker bytes as one \
edit, whether or not this rewrite created them.\n\n\
Drawer marker expansion (requires --cursor): when the caret ends a lone-star \
first-level bullet body (`- *`), bob probes the draft with `- **Drawer \
Probe**` plus a nested note and asks the shared editor parser whether that \
exact title is an admitted container. Only then does it return `- ****` \
with the caret parked between the pairs (`**|**`) and rule \
'expand_drawer_marker'. A closing star already supplied by editor auto-pairing \
(`- **` with the caret between the stars) expands the same way. Notebook and \
record routes keep their ineligible drawer positions literal, as do nested \
notes, route-only notebook lists, plain bullets, checkboxes, mid-line stars \
(multiplication, emphasis, the `*task` blocking sigil), and pasted text. \
Templates, `bob capture`, and `bob capture-parse` are not rewritten. An \
editor client should absorb a typed `*` that overtypes the inserted pair; \
Backspace immediately after the expansion should delete all four marker bytes \
as one edit.\n\n\
Bare '@@' absorption: typing a bare '@@' inside an item that already \
carries a local destination marker (or, absent that, when the draft already \
carries exactly one other '@@' declaration) rewrites the bare token to \
'@@<payload>', deletes the token it absorbed, and deletes every other \
declaration token in the draft, so the result always carries at most one \
declaration. Only the bare '@@' at --cursor (or, when --cursor is omitted, \
the last bare '@@' in source order) is a candidate. An item whose single \
            local marker cannot be expressed as a declaration -- '@route#Section', \
            '@route+block-id' (an existing task destination), \
            '@route+block-id#section', '@route+block-id!' (a task toggle), \
'@route^block-id', '@route:block-id', or a trailing bare '#' -- is left \
untouched with a notice explaining why; an item with more than one local \
marker is left untouched with no notice, since 'bob capture-parse' already \
reports that duplicate. Feeding a rewrite's own output back in is a no-op, \
because the claiming token is no longer bare and no longer ends in a toggle \
trigger. A whole-item `x[<N>][!<M>]` close item is never rewritten or \
absorbed, and a `@@` declaration never applies to it. A `>` transfer line \
never absorbs either: a bare `@@` on the line is left untouched with an \
`@@ cannot take a capture transfer` notice naming the destination.\n\n\
Clip expansion (requires --cursor and -C/--expand-clip): a whole '%c*', \
'%c<N>*', '%c!*', or '%c<N>!*' that ends at --cursor reads the clipboard now, \
once, instead of at capture. Plain text of up to 2,000 characters becomes \
ordinary bullets below the line the star is on, or in place of a bullet that \
holds only the star, when bob proves that they capture exactly what '%c' \
would. Anything else (a '!', copied files, text the capture grammar would \
change) is saved on this machine and the token becomes '%c:<name>'. The rule \
is 'expand_clip': one edit, a summary, and the caret after the last bullet or \
the name. -C applies no other rewrite. A star that is escaped, mid-line, or in \
code, a recipe, or a field value is text. A star where '%c' is refused reads \
nothing. When a star can't be expanded, 'changed' is false, 'notice_code' \
names the reason, and 'notices' say what to do; retype the star to try again. \
An editor client should pass -C only when the star is typed or picked from the \
'%' menu, never on paste or on every keystroke, because it reads the clipboard \
and can save a clip. To give each item in one draft its own clip, copy and \
type a star once per item, then capture them all together. An unexpanded star \
never reads the clipboard later: 'bob capture' and 'bob capture-parse' refuse \
it as 'clip_not_expanded'.\n\n\
Typing tips (requires --cursor): when nothing changed, the JSON \
'sigil_alias_tip' field says whether an unshifted alias key would have typed \
the sigil that ends at --cursor. bob proves it by swapping each candidate \
key ('.' for '@', '.' for '^' '&', ';' for ':' '*', ',' for '+', '=' for '~', '/' \
for '#', '\\' for '%') in for the sigil and running the whole rewrite; a key counts \
only when that forward rewrite yields exactly TEXT with the caret unchanged. \
The object carries the lesson 'id', the 'sigil', the preferred 'keys', the \
sigil's UTF-8 byte 'range', and an optional 'where' phrase. An explicit null \
means no tip is proved and marks a bob that reports tips; the field is \
absent without --cursor or when the draft changed. Every rewrite that fires \
the sigil alias rule also carries an 'alias' object with its 'id', 'key', \
and 'sigil'. For a typed `- #` in a notebook body the proof uses the same \
notebook read, so the tip teaches `/`. For a typed `@eat#` after an album \
route the proof uses the same album-head read, so the tip stays silent. \
For a typed '+' on record-note text the proof uses the same album-head \
read, so the tip teaches ',' with the phrase 'on a record note'. \
At an empty item start and after body text alike, a typed '#' teaches '/' and \
a typed '%' teaches '\\'. A typed '@' at an empty item start teaches '.'. Human output keeps 'no rewrite' \
and adds one dim 'tip' line.\n\n\
These assists are editor-only: 'bob capture' and 'bob capture-parse' keep \
the literal TEXT, so '@file:id^' is not silently rewritten there. SASE \
recipe payloads are opaque: a cursor inside `%sase:` or a child `sase` fence \
gets no ordinary rewrite, and payload markers cannot participate in a rewrite \
elsewhere in the draft. Only a \
missing TEXT or a bad flag is an error; every other input succeeds with \
'changed: false' when nothing needed to change. If TEXT is omitted and \
stdin is piped, it reads the complete piped stdin stream.",
        )
        .after_help(
            "Examples:\n  bob capture-rewrite -c 17 -f json -- 'Do work @file:id^'\n  bob capture-rewrite -c 17 -f json -- 'Do work @file:id.'\n  bob capture-rewrite -c 17 -f json -- 'Do work @file:id+'\n  bob capture-rewrite -c 17 -f json -- 'Do work @file^id+'\n  bob capture-rewrite -c 20 -f json -- 'Fix trip ~work:foo |'\n  bob capture-rewrite -c 9 -f json -- '@errands.'\n  bob capture-rewrite -c 8 -f json -- 'Fix it ='\n  bob capture-rewrite -c 9 -f json -- 'Fix it ~='\n  bob capture-rewrite -c 21 -f json -- 'Fix it ~tasks:target='\n  bob capture-rewrite -c 6 -f json -- '@cash,'\n  bob capture-rewrite -c 16 -f json -- '@cash+goog-exit,'\n  bob capture-rewrite -c 1 -f json -- ';'\n  bob capture-rewrite -c 1 -f json -- '\\'\n  bob capture-rewrite -c 10 -f json -- 'Buy milk \\'\n  printf '@cash^goog-exit@\\n- .' | bob capture-rewrite -c 20 -f json\n  bob capture-rewrite -c 3 -f json -- 'x .'\n  bob capture-rewrite -c 10 -f json -- 'Buy milk /'\n  bob capture-rewrite -c 10 -f json -- 'Buy milk @'\n  bob capture-rewrite -c 16 -f json -- 'Buy milk @dev @@'\n  bob capture-rewrite -- 'Called Morgan Stanley @cash+goog-exit @@'\n  bob capture-rewrite -C -c 15 -f json -- 'Fix it @dev %c*'\n  bob capture-rewrite -c 13 -f json -- '@inbox:bench+ > @db'\n  bob capture-rewrite -f json -- '@a+x > @c @@'\n  printf 'Buy milk @dev @@' | bob capture-rewrite -f json\n  printf '@@foo\\nBuy milk @@\\n' | bob capture-rewrite -f json\n  printf 'Buy milk @dev\\n- more detail @@\\n' | bob capture-rewrite -f json",
        )
        .disable_help_flag(true)
        .arg(cursor_arg())
        .arg(expand_clip_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(text_arg())
}

fn cursor_arg() -> Arg {
    Arg::new("cursor")
        .long("cursor")
        .short('c')
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .help("UTF-8 byte offset of the editor's insertion point")
}

fn expand_clip_arg() -> Arg {
    Arg::new("expand_clip")
        .long("expand-clip")
        .short('C')
        .action(ArgAction::SetTrue)
        .requires("cursor")
        .help(
            "Read the clipboard and expand the '%c*' that ends at --cursor; \
             apply no other rewrite",
        )
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn text_arg() -> Arg {
    Arg::new("text")
        .value_name("TEXT")
        .num_args(0..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(OsStringValueParser::new())
        .help(
            "Capture text; multiple args are joined with spaces; an unknown alphabetic \
             option such as `--flag` or `-z` where TEXT would begin is rejected, \
             later tokens stay literal",
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

/// Mirror `bob capture-parse`'s convention: join every TEXT argument with
/// spaces, or read the complete piped stdin stream when TEXT is omitted.
fn raw_text_from_matches(matches: &ArgMatches) -> Result<String, String> {
    if let Some(values) = matches.get_many::<OsString>("text") {
        return Ok(values
            .map(|value| value.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" "));
    }

    if io::stdin().is_terminal() {
        return Ok(String::new());
    }

    let mut text = String::new();
    io::stdin()
        .lock()
        .read_to_string(&mut text)
        .map_err(|error| format!("read stdin: {error}"))?;
    Ok(text)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CaptureRewriteResult {
    ok: bool,
    schema_version: u32,
    input: String,
    text: String,
    changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<&'static str>,
    edits: Vec<EditJson>,
    /// With capacity pacing on, `%sa` offers `auto` as its own second edit.
    /// `text` and `cursor` never include it.
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<SaseAutoFill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notices: Vec<String>,
    /// Why `--expand-clip` left a valid `%c*` token as typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    notice_code: Option<&'static str>,
    /// The forward alias that fired; present exactly on
    /// `rule: "expand_sigil_alias"` responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    alias: Option<AliasJson>,
    /// Present exactly when `--cursor` was given and nothing changed: an
    /// object when bob proves an alias for the sigil ending at the cursor,
    /// an explicit `null` otherwise. The `null` marks a bob that reports
    /// tips, so a client can tell it apart from an older bob that omits the
    /// key.
    #[serde(skip_serializing_if = "Option::is_none")]
    sigil_alias_tip: Option<Option<TipJson>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct AliasJson {
    id: &'static str,
    key: String,
    sigil: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TipJson {
    id: &'static str,
    sigil: String,
    keys: Vec<String>,
    range: SourceRange,
    #[serde(rename = "where", skip_serializing_if = "Option::is_none")]
    position: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct EditJson {
    range: SourceRange,
    replacement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct SourceRange {
    start: usize,
    end: usize,
}

impl CaptureRewriteResult {
    fn new(input: String, cursor: Option<usize>) -> Self {
        // The `%sase:` marker assists come first and are never retried below:
        // the general rewrite has no weaker form of either one.
        if let Some(position) = cursor
            && let Some((rewrite, fill)) = sase_marker_rewrite(&input, position)
        {
            return Self {
                fill,
                ..Self::from_rewrite(input, rewrite, None)
            };
        }
        if cursor.is_some_and(|at| {
            capture_language::sase_block::cursor_in_sase_block(&input, at)
        }) {
            let rewrite = capture_language::rewrite_draft_with(
                &input,
                cursor,
                RewritePolicies::default(),
            );
            return Self::from_rewrite(input, rewrite, Some(None));
        }
        // Build route policies only for the rewrites that need them:
        // notebook metadata for a section alias, a requirement-marker
        // candidate, or a drawer-marker candidate, and record metadata
        // for an album alias, a marker candidate with a record route, or
        // a record-note comma or `+`. Every other rewrite stays
        // filesystem-free.
        let req_marker_candidate = cursor.is_some_and(|position| {
            capture_language::req_marker_may_need_notebook_policy(
                &input, position,
            )
        });
        let drawer_marker_candidate = cursor.is_some_and(|position| {
            capture_language::drawer_marker_may_need_notebook_policy(
                &input, position,
            )
        });
        let notebook_store = match cursor {
            Some(position)
                if req_marker_candidate
                    || drawer_marker_candidate
                    || capture_language::bullet_sigil_may_need_notebook_policy(
                        &input, position,
                    ) =>
            {
                Some(super::capture_notebooks::notebook_policy_for_draft(
                    &bob_env::bob_dir(),
                    &input,
                ))
            }
            _ => None,
        };
        let album_alias = cursor.and_then(|position| {
            capture_language::slash_route_may_need_album_policy(
                &input, position,
            )
        });
        let record_sigil = cursor.is_some_and(|position| {
            capture_language::record_sigil_may_need_album_policy(
                &input, position,
            )
        });
        let record_store = if (req_marker_candidate || drawer_marker_candidate)
            && !capture_language::candidate_dirs(&input).is_empty()
        {
            Some(super::capture_record::record_policy_for_draft(
                &bob_env::bob_dir(),
                &input,
            ))
        } else if record_sigil
            && !capture_language::candidate_dirs(&input).is_empty()
        {
            Some(super::capture_record::record_policy_for_rewrite_draft(
                &bob_env::bob_dir(),
                &input,
            ))
        } else {
            match album_alias {
                Some(route) => Some(
                    super::capture_record::record_policy_for_rewrite_draft(
                        &bob_env::bob_dir(),
                        &format!("@{route}/"),
                    ),
                ),
                None => None,
            }
        };
        // Only `%` directives consult the tag catalog, so drafts without
        // one skip the config read.
        let task_tags = input.contains('%').then(|| {
            crate::native::config::load_task_tags_config(
                &crate::native::config::config_path(),
            )
        });
        let policies = RewritePolicies {
            notebook: notebook_store.as_ref(),
            record: record_store.as_ref(),
            task_tags: task_tags.as_ref().map(|config| &config.catalog),
        };
        let rewrite =
            capture_language::rewrite_draft_with(&input, cursor, policies);
        let sigil_alias_tip = match cursor {
            Some(position) if rewrite.rule.is_none() => Some(
                capture_language::sigil_alias_tip_with(
                    &input, position, policies,
                )
                .map(tip_json),
            ),
            _ => None,
        };
        Self::from_rewrite(input, rewrite, sigil_alias_tip)
    }

    /// Expand the `%c*` that ends at `cursor`, and nothing else.
    fn expand_clip(input: String, cursor: usize) -> Self {
        let expansion =
            clip_expand::expand_clip(&input, cursor, &bob_env::bob_dir());
        let (notices, notice_code) = match expansion {
            Ok(Some(rewrite)) => {
                return Self::from_rewrite(input, rewrite, None);
            }
            Ok(None) => (Vec::new(), None),
            Err(refusal) => (refusal.notices, Some(refusal.code)),
        };
        let unchanged =
            capture_language::unchanged_rewrite(&input, Some(cursor), notices);
        Self {
            notice_code,
            ..Self::from_rewrite(input, unchanged, Some(None))
        }
    }

    fn from_rewrite(
        input: String,
        rewrite: DraftRewrite,
        sigil_alias_tip: Option<Option<TipJson>>,
    ) -> Self {
        let changed = rewrite.rule.is_some();
        Self {
            ok: true,
            schema_version: SCHEMA_VERSION,
            input,
            text: rewrite.text,
            changed,
            cursor: rewrite.cursor,
            rule: rewrite.rule.map(RewriteRule::code),
            edits: rewrite.edits.iter().map(edit_json).collect(),
            fill: None,
            summary: rewrite.summary,
            notices: rewrite.notices,
            notice_code: None,
            alias: rewrite.alias.map(alias_json),
            sigil_alias_tip,
        }
    }
}

/// The two `%sase:` marker assists. Each lexical preflight decides whether
/// to read anything: `%sa` loads the same editor policies as the `%` menu,
/// so the two agree on every line, and a glued sigil loads the machine list.
fn sase_marker_rewrite(
    input: &str,
    position: usize,
) -> Option<(DraftRewrite, Option<SaseAutoFill>)> {
    if capture_language::sase_shortcut_preflight(input, position) {
        let policies = EditorPolicies::load(&bob_env::bob_dir(), input);
        return capture_language::expand_sase_directive(
            input,
            position,
            &policies.options(),
        );
    }
    if capture_language::sase_sigil_preflight(input, position) {
        let agents =
            super::config::load_agents_config(&super::config::config_path())
                .ok()?;
        return capture_language::space_sase_recipe(
            input,
            position,
            Some(&agents),
        )
        .map(|rewrite| (rewrite, None));
    }
    None
}

fn alias_json(stamp: AliasStamp) -> AliasJson {
    AliasJson {
        id: stamp.id.code(),
        key: stamp.key,
        sigil: stamp.sigil.to_string(),
    }
}

fn tip_json(tip: SigilAliasTip) -> TipJson {
    TipJson {
        id: tip.id.code(),
        sigil: tip.sigil.to_string(),
        keys: tip.keys,
        range: SourceRange {
            start: tip.range.0,
            end: tip.range.1,
        },
        position: tip.position,
    }
}

fn edit_json(edit: &TextEdit) -> EditJson {
    EditJson {
        range: SourceRange {
            start: edit.start,
            end: edit.end,
        },
        replacement: edit.replacement.clone(),
    }
}

fn print_success(result: &CaptureRewriteResult, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => print_human_success(result),
        OutputFormat::Json => println!("{}", success_json(result)),
    }
}

fn print_human_success(result: &CaptureRewriteResult) {
    let styler = Styler::detect();
    print_human_success_with_styler(result, &styler);
}

fn print_human_success_with_styler(
    result: &CaptureRewriteResult,
    styler: &Styler,
) {
    if !result.changed {
        println!("{}", styler.dim("no rewrite"));
        for notice in &result.notices {
            println!("  {notice}");
        }
        if let Some(Some(tip)) = &result.sigil_alias_tip {
            println!("{}", styler.dim(&tip_line(tip)));
        }
        return;
    }

    let rule = result.rule.unwrap_or("rewrite");
    println!(
        "Capture rewrite {} {}",
        styler.separator(),
        styler.cyan(rule)
    );
    println!();
    println!("  {}  {}", styler.dim("before"), result.input);
    println!("  {}  {}", styler.dim("after "), styler.green(&result.text));
    if let Some(summary) = &result.summary {
        println!();
        println!("  {summary}");
    }
    for notice in &result.notices {
        println!("  {notice}");
    }
}

/// The one dim human line for a proved tip, naming bob's first key.
fn tip_line(tip: &TipJson) -> String {
    let key = tip.keys.first().map_or("", String::as_str);
    let mut line = format!("tip  next time {key} \u{2192} {}", tip.sigil);
    if let Some(position) = tip.position {
        line.push(' ');
        line.push_str(position);
    }
    line
}

fn success_json(result: &CaptureRewriteResult) -> String {
    serde_json::to_string(result).expect("serialize capture rewrite result")
}

fn print_error(message: &str, output_format: OutputFormat) -> i32 {
    match output_format {
        OutputFormat::Human => eprintln!("{COMMAND_NAME}: {message}"),
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": message }))
        }
    }
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite(input: &str, cursor: Option<usize>) -> CaptureRewriteResult {
        CaptureRewriteResult::new(input.to_string(), cursor)
    }

    fn json(input: &str, cursor: Option<usize>) -> serde_json::Value {
        serde_json::from_str(&success_json(&rewrite(input, cursor)))
            .expect("json")
    }

    #[test]
    fn build_cli_renders_without_panicking() {
        build_cli().debug_assert();
    }

    #[test]
    fn cli_joins_text_arguments_with_spaces() {
        let matches = build_cli()
            .try_get_matches_from(vec![
                COMMAND_NAME,
                "--",
                "Buy",
                "milk",
                "@dev",
                "@@",
            ])
            .expect("parse arguments");
        assert_eq!(
            raw_text_from_matches(&matches).expect("text"),
            "Buy milk @dev @@"
        );
        assert_eq!(OutputFormat::from_matches(&matches), OutputFormat::Human);
    }

    #[test]
    fn cli_accepts_the_json_format_alias() {
        let matches = build_cli()
            .try_get_matches_from(vec![COMMAND_NAME, "-f", "json", "@@"])
            .expect("parse arguments");
        assert_eq!(OutputFormat::from_matches(&matches), OutputFormat::Json);
    }

    #[test]
    fn cli_rejects_an_unknown_format() {
        let error = build_cli()
            .try_get_matches_from(vec![COMMAND_NAME, "-f", "yaml", "@@"])
            .expect_err("unknown format");
        assert_eq!(error.exit_code(), 2);
    }

    #[test]
    fn cli_expands_a_clip_only_at_a_cursor() {
        let error = build_cli()
            .try_get_matches_from(vec![COMMAND_NAME, "-C", "--", "Fix %c*"])
            .expect_err("no cursor");
        assert_eq!(error.exit_code(), 2);
        let matches = build_cli()
            .try_get_matches_from(vec![
                COMMAND_NAME,
                "-C",
                "-c",
                "7",
                "--",
                "Fix %c*",
            ])
            .expect("parse arguments");
        assert!(matches.get_flag("expand_clip"));
    }

    #[test]
    fn an_ordinary_rewrite_leaves_a_star_as_typed() {
        for draft in ["Fix %c*", "Fix %c3!*", "- %c*"] {
            let value = json(draft, Some(draft.len()));
            assert_eq!(value["changed"], false, "{draft}");
            assert_eq!(value["text"], draft);
            assert_eq!(value.get("notice_code"), None, "{draft}");
            assert_eq!(value.get("rule"), None, "{draft}");
        }
    }

    #[test]
    fn json_shape_absorbs_the_local_marker() {
        let value = json("Buy milk @dev @@", Some(16));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "Buy milk @dev @@");
        assert_eq!(value["text"], "Buy milk @@dev");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 14);
        assert_eq!(value["rule"], "absorb_local_marker");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 9, "end": 14 }, "replacement": "" },
                { "range": { "start": 14, "end": 16 }, "replacement": "@@dev" },
            ])
        );
        assert_eq!(value["summary"], "Moved @dev into @@dev");
        assert!(value.get("notices").is_none(), "{value}");
    }

    #[test]
    fn json_omits_cursor_when_not_supplied() {
        let value = json("Buy milk @dev @@", None);
        assert_eq!(value["changed"], true);
        assert!(value.get("cursor").is_none(), "{value}");
    }

    #[test]
    fn json_reports_no_rewrite_with_no_bare_at_at() {
        let value = json("Buy milk @dev", None);
        assert_eq!(value["ok"], true);
        assert_eq!(value["changed"], false);
        assert_eq!(value["text"], "Buy milk @dev");
        assert!(value.get("rule").is_none(), "{value}");
        assert!(value.get("summary").is_none(), "{value}");
    }

    #[test]
    fn json_shape_switches_a_block_id_separator() {
        let value = json("Do work @file:id^", Some(17));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "Do work @file:id^");
        assert_eq!(value["text"], "Do work @file^id");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 16);
        assert_eq!(value["rule"], "switch_block_id_separator");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 8, "end": 17 }, "replacement": "@file^id" },
            ])
        );
        assert_eq!(value["summary"], "Changed @file:id to @file^id");
        assert!(value.get("notices").is_none(), "{value}");
    }

    #[test]
    fn json_shape_switches_a_colon_marker_to_plus() {
        let value = json("Do work @file:id+", Some(17));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "Do work @file:id+");
        assert_eq!(value["text"], "Do work @file+id");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 16);
        assert_eq!(value["rule"], "switch_block_id_separator");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 8, "end": 17 }, "replacement": "@file+id" },
            ])
        );
        assert_eq!(value["summary"], "Changed @file:id to @file+id");
    }

    #[test]
    fn json_shape_attaches_a_relation_label_pipe() {
        let value = json("Fix trip ~tasks:target |", Some(24));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "Fix trip ~tasks:target |");
        assert_eq!(value["text"], "Fix trip ~tasks:target|");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 23);
        assert_eq!(value["rule"], "attach_relation_label");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 22, "end": 23 }, "replacement": "" },
            ])
        );
        assert_eq!(value["summary"], "Attached | to ~tasks:target");
        assert!(value.get("notices").is_none(), "{value}");
    }

    #[test]
    fn json_shape_expands_a_route_sigil_alias() {
        let value = json("@errands.", Some(9));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "@errands.");
        assert_eq!(value["text"], "@errands^");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 9);
        assert_eq!(value["rule"], "expand_sigil_alias");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 8, "end": 9 }, "replacement": "^" },
            ])
        );
        assert_eq!(value["summary"], "Typed ^ for .");
        assert!(value.get("notices").is_none(), "{value}");
    }

    #[test]
    fn json_shape_expands_comma_to_parent_task_picker() {
        let value = json("@cash,", Some(6));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], "@cash,");
        assert_eq!(value["text"], "@cash+");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 6);
        assert_eq!(value["rule"], "expand_sigil_alias");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 5, "end": 6 }, "replacement": "+" },
            ])
        );
        assert_eq!(value["summary"], "Typed + for ,");
    }

    #[test]
    fn json_shape_expands_a_glued_target_comma_to_parent_continuation() {
        let raw = "@cash+goog-exit,";
        let value = json(raw, Some(raw.len()));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], raw);
        assert_eq!(value["text"], "@cash+goog-exit +");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], raw.len() + 1);
        assert_eq!(value["rule"], "expand_sigil_alias");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                {
                    "range": { "start": raw.len() - 1, "end": raw.len() },
                    "replacement": " +"
                },
            ])
        );
        assert_eq!(value["summary"], "Typed + for ,");
    }

    #[test]
    fn json_shape_expands_a_whole_item_task_link_alias() {
        let value = json(";", Some(1));
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["input"], ";");
        assert_eq!(value["text"], ":");
        assert_eq!(value["changed"], true);
        assert_eq!(value["cursor"], 1);
        assert_eq!(value["rule"], "expand_sigil_alias");
        assert_eq!(
            value["edits"],
            serde_json::json!([
                { "range": { "start": 0, "end": 1 }, "replacement": ":" },
            ])
        );
        assert_eq!(value["summary"], "Typed : for ;");
        assert!(value.get("notices").is_none(), "{value}");
    }

    #[test]
    fn json_does_not_search_for_a_separator_toggle_without_a_cursor() {
        let value = json("Do work @file:id^", None);
        assert_eq!(value["changed"], false);
        assert_eq!(value["text"], "Do work @file:id^");
        assert!(value.get("rule").is_none(), "{value}");
        assert!(value.get("cursor").is_none(), "{value}");
    }

    #[test]
    fn json_reports_a_rule_a5_notice_without_changing_text() {
        let value = json("note @notes#Ideas @@", None);
        assert_eq!(value["changed"], false);
        assert_eq!(value["text"], "note @notes#Ideas @@");
        assert_eq!(value["notices"].as_array().expect("notices").len(), 1);
        assert!(value["notices"][0]
            .as_str()
            .expect("notice")
            .contains("cannot take a section"));
    }

    #[test]
    fn json_reports_an_existing_task_destination_notice_without_changing_text()
    {
        let value = json("@cash+goog-exit @@", None);
        assert_eq!(value["changed"], false);
        assert_eq!(value["text"], "@cash+goog-exit @@");
        assert_eq!(value["notices"].as_array().expect("notices").len(), 1);
        let notice = value["notices"][0].as_str().expect("notice");
        assert!(
            notice.contains("cannot take an existing task destination"),
            "{notice}"
        );
        assert!(notice.contains("@cash+goog-exit"), "{notice}");
    }

    #[test]
    fn human_output_is_plain_without_color() {
        let styler = Styler::plain();
        assert!(!styler.is_color());
        print_human_success_with_styler(
            &rewrite("Buy milk @dev @@", Some(16)),
            &styler,
        );
        print_human_success_with_styler(
            &rewrite("Buy milk @dev", None),
            &styler,
        );
    }

    #[test]
    fn close_items_are_never_rewritten() {
        for raw in ["x", "x1!2", "=", "@r:id=x", "^r:id=x", "Text @r:id=x"] {
            let value = json(raw, None);
            assert_eq!(value["changed"], false, "{raw}");
            assert_eq!(value["text"], raw, "{raw}");
        }
        // A `@@` declaration leaves a close item alone with a notice.
        let value = json("@@foo\nx", None);
        assert_eq!(value["changed"], false);
        assert_eq!(value["text"], "@@foo\nx");
    }

    #[test]
    fn missing_text_reports_a_usage_error() {
        assert_eq!(
            missing_text_error(),
            "task text is required; pass TEXT or pipe it on stdin"
        );
    }
}
