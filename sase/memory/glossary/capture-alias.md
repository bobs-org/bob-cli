---
keyword: Capture Alias
aliases:
  - "sigil alias"
---

A keystroke substitution in Bob Mac Capture's editor: an easy-to-reach key that the app
swaps for the [[capture]] sigil it stands for, only where that sigil would act at the
caret by opening its picker, filling a close slot, or starting a Work Log star bullet
or inline star entry.
bob decides every one
([[decisions:mac-capture-is-a-thin-client]]). The app sends the post-key draft and caret
to `bob capture-rewrite --cursor`, which answers with rule `expand_sigil_alias` (summary
`Typed ^ for .`), and the app applies that one edit natively, so Undo restores the typed
key. The aliases:

- `.` → `^` right after `@route` (`@errands.` → `@errands^`); `;` → `:` there, and as a
  whole item (Task Link picker). In a [[project-note-capture]], a first-level `- .` or
  `- ;` opens the Move picker and `- ^.` gives `- ^^`.
- `.` → `@` after body text and a space or tab, wherever a bare `@` opens route
  completion and the item is not already routed (`Buy milk .` → `Buy milk @`).
- `.` → `@` at an empty task-item start wherever a bare `@` opens route
  completion (`.` → `@`, `.eat/` → `@eat/`). Only spaces or tabs may follow
  it on that line; a continuation line or a dot before title text stays
  literal.
  Typed `.1z` therefore reaches a configured [[route-scope]] as `@1z` with no new
  alias rule; a pasted `.1z` stays literal.
- `.` → `&` and `;` → `*` after text or a marker and a space or tab, where a bare `&` /
  `*` opens the Depends On / Blocks picker; once the item is routed, `.` gives `&`
  wherever Depends On opens (`Buy milk @foo:bar .` → `Buy milk @foo:bar &`;
  `Buy milk .` stays `@`).
- `,` → `+` wherever the Parent Task picker would open (`@cash,` → `@cash+`); glued to a
  complete `@route+id` target, it inserts ` +` for the next pick. On record note text
  `,` never yields `parent_task`: after whitespace it becomes `+` with id `record_ref`
  where the record probe claims `record_ref` at the swapped position. Glued commas
  (`hello,`, `+stem,`) stay literal, `@album,` is unchanged, and the `record_ref` list
  carries no `,` continuation alias.
- `/` → `#` wherever a `#` menu would open (task type, section, Pomodoro name,
  wikilink heading, and the rest), except at an empty task-item start. A first-level
  notebook section bullet can still use `/` where the section menu opens. Glued to a
  word or after another `/`, it stays literal; `/` also stays literal where it is
  already field text (`=/`, `[[folder/`) and right after an album route (`@eat/` is
  the record route; type `#` for the section menu). A mid-line `/` on record note text
  stays literal. As a whole draft, `/` opens Go To
  Tasks and `//` opens Go To Notes; those are picker actions, not sigil aliases.
- `\` → `#` at an empty item start wherever a bare `#` opens the task-type
  picker (type leads). The key may end the physical line or be followed
  immediately by a space or tab; text after that separator stays in place
  (`\ stranded` → `# stranded`). A glued `\word`, `\#fix`, doubled key, or
  continuation line stays literal.
- `\` → `%` wherever a bare `%` would open the directive menu (`Buy milk \` →
  `Buy milk %`). Never at a line start (an empty item start types `#`), glued to a
  word, or after another `\`.
- `-` or `.` → `~` inside an `x=` past token (`x=2-` → `x=2~`, `x=build1.` → `x=build1~`); a spaced `-` or `.` keeps its other meaning.
- `=` → `~` after a space or tab where the Links To relation picker would open, while
  `~=` / `~~=` flip to `~~` / `~` ([[decisions:relation-equals-alias-and-flips]]). On
  record note text `=` never aliases `~`.
- `x` / `s` → `!` / `*` (complete / park) when the lowercase letter ends a close
  selection: `xx` → `x!`, `+2 xs` → `+2 x*`, `2xx` → `2x!`, `@r:id=xx` → `@r:id=x!`.
- `.` → `*` as the first token of a first-level Work Log bullet under `x` / `x=`
  (`x` then `- .` → `- *`), or right after the close on its own line (`x .` → `x *`),
  where bob reads a bare `*` as a Work Log star; nested
  details, glued text, and link-form closes stay literal.

Open pickers honour bob's `action_continuation_aliases`: `,` acts as `+` in the lone-`+`
Parent Task picker, and `.` acts as `^` in the `- ^` Move picker. In the relation picker
and label card, `=` flips direction like `~`. Each alias can be escaped: by Undo; by a fast
second `=`, the spaced `.`/`;` fallbacks, or the item-start `.` (350 ms), which type one
literal (`===` gives `==`; `..` and `;;` give one `.` or `;`); by a second `\`/`/` at any
speed (a second `\` after the item-start `#` leaves one `\`, so `\\#fix` types `\#fix`);
or by Space or Escape on the still-empty picker the alias opened (the item-start
`.` restores `.`). Aliases that change
meaning (`x`/`s`, and `-` or a glued `.` in `x=`) hold later edits and
Return until bob answers. On a timeout the key stays literal and Return is dropped ("Bob
did not answer; press Return again"). An older bob leaves every alias literal.

Aliases exist only while typing. `bob capture`, `capture-parse`, paste, and piped stdin
keep the text, so a pasted `Buy milk .` captures a dot and `xx` closes nothing. Template
drafts and `#"…"` exact-name literals are never rewritten. Rewrites in the same lane
that edit an existing marker are not aliases: the block-ID separator toggle
(`@route:id^` → `@route^id`, or a glued `.` toggle (`@route:id.` ↔ `@route^id`, `@route+id.` → `@route^id`), or the glued `,` switch (`@route:id,` → `@route+id`)),
the glued `~`/`=` relation direction flip, the `|` label
attach, `@@` absorption, and the `@@route` collapse (`@@cash/` → `@cash#`).
None of these is a capture alias either: the Mac's "Capture
alias" hotkey (Settings › Hotkey's global `Command-\`), a frontmatter or
`project_name_aliases` route alias, a wikilink `|alias`, a deprecated tag spelling
(`#offclock`), the bare owner alias `^route:id`, Tab's `--` → `—` snippet, or the
close-list comma (`x1` then `2` → `x1,2`). See bob-cli `docs/capture.md`
(`bob capture-rewrite`, "Sigil alias") and Bob Mac Capture's `docs/keyboard.md` and
`docs/capture-panel.md`.

`bob capture-rewrite --cursor` also returns `sigil_alias_tip`, proved by running the
forward rewrite; Bob Mac Capture shows it as a fading "Next time" row in the list or
picker the sigil opened.
