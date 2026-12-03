-- Shared callout renderer for `bob ref create` Markdown PDFs.
--
-- Turns GitHub/Obsidian callout blockquotes (`> [!kind] Title`) into a flat
-- block sequence for LaTeX output: a `BobCallout` begin marker carrying the
-- tone and icon names, a title `Plain`, the body blocks, and an end marker.
-- Plain blockquotes pass through unchanged. Only tone and icon names from
-- the fixed table are ever interpolated into TeX; author text stays AST so
-- pandoc escapes it.
--
-- Header split: the first block must be a `Para` or `Plain` whose first
-- inline is a `Str` starting with `[!`. `Str` and `Space` are accumulated
-- until the closing `]` (metadata may contain spaces), then kind, optional
-- `|meta`, and an optional fold marker are parsed. The title is the
-- remainder of that `Str` plus the inlines before the first `SoftBreak` or
-- `LineBreak`, trimmed of edge spaces. Inlines after the break become a
-- leading body `Para`. Body `Header` blocks become subheads. Nested quotes
-- work because pandoc applies `BlockQuote` bottom-up.

local function is_latex()
  return FORMAT and type(FORMAT) == "string" and FORMAT:match("latex") ~= nil
end

local TONES = {
  note = { tone = "Blue", icon = "note" },
  info = { tone = "Blue", icon = "info" },
  todo = { tone = "Blue", icon = "todo" },
  abstract = { tone = "Teal", icon = "abstract" },
  summary = { tone = "Teal", icon = "abstract" },
  tldr = { tone = "Teal", icon = "abstract" },
  tip = { tone = "Teal", icon = "tip" },
  hint = { tone = "Teal", icon = "tip" },
  important = { tone = "Purple", icon = "important" },
  success = { tone = "Green", icon = "success" },
  check = { tone = "Green", icon = "success" },
  done = { tone = "Green", icon = "success" },
  question = { tone = "Amber", icon = "question" },
  help = { tone = "Amber", icon = "question" },
  faq = { tone = "Amber", icon = "question" },
  warning = { tone = "Amber", icon = "warning" },
  attention = { tone = "Amber", icon = "warning" },
  caution = { tone = "Red", icon = "danger" },
  danger = { tone = "Red", icon = "danger" },
  error = { tone = "Red", icon = "danger" },
  failure = { tone = "Red", icon = "failure" },
  fail = { tone = "Red", icon = "failure" },
  missing = { tone = "Red", icon = "failure" },
  bug = { tone = "Red", icon = "bug" },
  example = { tone = "Purple", icon = "example" },
  quote = { tone = "Gray", icon = "quote" },
  cite = { tone = "Gray", icon = "quote" },
}

local function lookup_kind(kind)
  local folded = kind:lower()
  local entry = TONES[folded]
  if entry ~= nil then
    return entry.tone, entry.icon, kind
  end
  return "Gray", "custom", kind
end

local function default_title(kind)
  local folded = kind:lower()
  if folded == "tldr" then
    return "TL;DR"
  end
  if folded == "faq" then
    return "FAQ"
  end
  local spaced = kind:gsub("[_%-]", " "):lower()
  if spaced == "" then
    return ""
  end
  return spaced:gsub("^%l", string.upper, 1)
end

local function trim_inlines(inlines)
  local start = 1
  while start <= #inlines do
    local inline = inlines[start]
    if inline.t == "Space" then
      start = start + 1
    elseif inline.t == "Str" then
      local trimmed = inline.text:gsub("^%s+", "")
      if trimmed == "" then
        start = start + 1
      else
        if trimmed ~= inline.text then
          inlines[start] = pandoc.Str(trimmed)
        end
        break
      end
    else
      break
    end
  end
  local finish = #inlines
  while finish >= start do
    local inline = inlines[finish]
    if inline.t == "Space" then
      finish = finish - 1
    elseif inline.t == "Str" then
      local trimmed = inline.text:gsub("%s+$", "")
      if trimmed == "" then
        finish = finish - 1
      else
        if trimmed ~= inline.text then
          inlines[finish] = pandoc.Str(trimmed)
        end
        break
      end
    else
      break
    end
  end
  local out = {}
  for index = start, finish do
    out[#out + 1] = inlines[index]
  end
  return out
end

local function strip_fold_marker(inlines)
  local index = 1
  while index <= #inlines and inlines[index].t == "Space" do
    index = index + 1
  end
  local first = inlines[index]
  if first ~= nil and first.t == "Str" then
    local rest = first.text
    local marker = rest:match("^([%+%-])%s*")
    if marker ~= nil then
      local after = rest:gsub("^[%+%-]%s*", "", 1)
      if after == "" then
        table.remove(inlines, index)
        while inlines[index] ~= nil and inlines[index].t == "Space" do
          table.remove(inlines, index)
        end
      else
        inlines[index] = pandoc.Str(after)
      end
    else
      local nospace = rest:gsub("^%s+", "")
      local fold = nospace:match("^([%+%-])%s*")
      if fold ~= nil then
        local after = nospace:gsub("^[%+%-]%s*", "", 1)
        if after == "" then
          table.remove(inlines, index)
        else
          inlines[index] = pandoc.Str(after)
        end
      end
    end
  end
  -- Drop leading spaces left by the fold strip.
  while inlines[1] ~= nil and inlines[1].t == "Space" do
    table.remove(inlines, 1)
  end
  return inlines
end

-- Parse `[!kind|meta]` at the start of the accumulated marker text.
-- Returns kind, end index (position of `]`), or nil.
local function parse_marker_text(text)
  if text:sub(1, 2) ~= "[!" then
    return nil
  end
  local close = text:find("]", 3, true)
  if close == nil then
    return nil
  end
  -- A link target `](` means this is `[!x](url)`, not a callout.
  if text:sub(close + 1, close + 1) == "(" then
    return nil
  end
  local inside = text:sub(3, close - 1)
  local kind = inside:match("^([^|]+)")
  if kind == nil then
    return nil
  end
  kind = kind:gsub("^%s+", ""):gsub("%s+$", "")
  if kind == "" or not kind:match("^[A-Za-z0-9_%-]+$") then
    return nil
  end
  return kind, close
end

local function split_header(first)
  if first.t ~= "Para" and first.t ~= "Plain" then
    return nil
  end
  local inlines = first.content
  if #inlines == 0 then
    return nil
  end
  local head = inlines[1]
  if head.t ~= "Str" then
    return nil
  end
  if head.text:sub(1, 2) ~= "[!" then
    return nil
  end
  -- Accumulate Str/Space text until the closing `]` so `|meta` with
  -- spaces stays inside the marker.
  local acc = ""
  local acc_end = 0
  for index, inline in ipairs(inlines) do
    if inline.t == "Str" then
      acc = acc .. inline.text
    elseif inline.t == "Space" then
      acc = acc .. " "
    else
      break
    end
    if acc:find("]", 1, true) ~= nil then
      acc_end = index
      break
    end
  end
  if acc_end == 0 then
    return nil
  end
  local kind, close = parse_marker_text(acc)
  if kind == nil or close == nil then
    return nil
  end
  -- Title inlines: remainder of the accumulated text after `]` plus the
  -- inlines before the first break. The remainder is re-split on spaces
  -- so leading/trailing `Space` inlines trim correctly.
  local after = acc:sub(close + 1)
  local title = {}
  if after ~= "" then
    for token, gap in after:gmatch("(%S+)(%s*)") do
      title[#title + 1] = pandoc.Str(token)
      if gap ~= "" then
        title[#title + 1] = pandoc.Space()
      end
    end
    -- A remainder of only spaces yields one `Space` for trimming.
    if #title == 0 and after:match("%s") then
      title[#title + 1] = pandoc.Space()
    end
  end
  local cursor = acc_end + 1
  local break_at = nil
  for index = cursor, #inlines do
    local inline = inlines[index]
    if inline.t == "SoftBreak" or inline.t == "LineBreak" then
      break_at = index
      break
    end
    title[#title + 1] = inline
  end
  title = strip_fold_marker(trim_inlines(title))
  local body_lead = nil
  if break_at ~= nil then
    local body_inlines = {}
    for index = break_at + 1, #inlines do
      body_inlines[#body_inlines + 1] = inlines[index]
    end
    body_inlines = trim_inlines(body_inlines)
    if #body_inlines > 0 then
      body_lead = pandoc.Para(body_inlines)
    end
  end
  return kind, title, body_lead
end

local function subhead_from_header(header)
  local attr = header.attr or pandoc.Attr()
  local id = attr.identifier or ""
  local out = {}
  if id ~= "" then
    out[#out + 1] = pandoc.RawInline("latex", "\\BobCalloutHeadBegin{}")
    -- Empty id-carrying Span keeps same-document links resolving while
    -- the visible title stays ordinary text.
    local span = pandoc.Span({}, pandoc.Attr(id, {}, {}))
    out[#out + 1] = span
    for _, inline in ipairs(header.content) do
      out[#out + 1] = inline
    end
    out[#out + 1] = pandoc.RawInline("latex", "\\BobCalloutHeadEnd{}")
  else
    out[#out + 1] = pandoc.RawInline("latex", "\\BobCalloutHeadBegin{}")
    for _, inline in ipairs(header.content) do
      out[#out + 1] = inline
    end
    out[#out + 1] = pandoc.RawInline("latex", "\\BobCalloutHeadEnd{}")
  end
  return pandoc.Plain(out)
end

function BlockQuote(blockquote)
  if not is_latex() then
    return nil
  end
  if #blockquote.content == 0 then
    return nil
  end
  local kind, title, body_lead = split_header(blockquote.content[1])
  if kind == nil then
    return nil
  end
  local tone, icon = lookup_kind(kind)
  if #title == 0 then
    title = { pandoc.Str(default_title(kind)) }
  end
  local out = {}
  out[#out + 1] = pandoc.RawBlock(
    "latex",
    "\\begin{BobCallout}{" .. tone .. "}{" .. icon .. "}"
  )
  local title_row = { pandoc.RawInline("latex", "\\BobCalloutTitleBegin{}") }
  for _, inline in ipairs(title) do
    title_row[#title_row + 1] = inline
  end
  title_row[#title_row + 1] = pandoc.RawInline("latex", "\\BobCalloutTitleEnd{}")
  out[#out + 1] = pandoc.Plain(title_row)
  local start = 2
  if body_lead ~= nil then
    out[#out + 1] = body_lead
  end
  for index = start, #blockquote.content do
    local block = blockquote.content[index]
    if block.t == "Header" then
      out[#out + 1] = subhead_from_header(block)
    else
      out[#out + 1] = block
    end
  end
  out[#out + 1] = pandoc.RawBlock("latex", "\\end{BobCallout}")
  return out
end
