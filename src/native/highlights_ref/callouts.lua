-- Shared callout renderer for `bob ref create` Markdown PDFs.
--
-- Turns GitHub/Obsidian blockquote callouts and snapshot callout Divs into a
-- flat block sequence for LaTeX output: a `BobCallout` begin marker carrying
-- the tone and icon names, a title `Plain`, the body blocks, and an end marker.
-- Plain blockquotes pass through unchanged. Only tone and icon names from the
-- fixed table are ever interpolated into TeX; author text stays AST so pandoc
-- escapes it.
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

-- Recursively demote every Header inside a callout body to a subhead Plain
-- so nested quotes, lists, and Divs never emit a real \section. RawBlocks
-- from already-rendered nested callouts pass through untouched.
local function normalize_latex_blocks(blocks)
  local out = {}
  for _, block in ipairs(blocks) do
    if block.t == "Header" then
      out[#out + 1] = subhead_from_header(block)
    elseif block.t == "BlockQuote" then
      block.content = normalize_latex_blocks(block.content)
      out[#out + 1] = block
    elseif block.t == "Div" then
      block.content = normalize_latex_blocks(block.content)
      out[#out + 1] = block
    elseif block.t == "BulletList" or block.t == "OrderedList" then
      local items = {}
      for _, item in ipairs(block.content) do
        items[#items + 1] = normalize_latex_blocks(item)
      end
      block.content = items
      out[#out + 1] = block
    elseif block.t == "DefinitionList" then
      local items = {}
      for _, entry in ipairs(block.content) do
        local term, definitions = entry[1], entry[2]
        local new_definitions = {}
        for _, definition in ipairs(definitions) do
          new_definitions[#new_definitions + 1] =
            normalize_latex_blocks(definition)
        end
        items[#items + 1] = { term, new_definitions }
      end
      block.content = items
      out[#out + 1] = block
    else
      out[#out + 1] = block
    end
  end
  return out
end

-- Catalog-only normalization for non-LaTeX writers (native): demote Headers
-- inside callouts to ordinary Paras so the code catalog records the code
-- under the outer section, matching the rendered PDF. Plain quotes are left
-- alone so their headings still count in both passes.
local function normalize_native_blocks(blocks)
  local out = {}
  for _, block in ipairs(blocks) do
    if block.t == "Header" then
      out[#out + 1] = pandoc.Para(block.content)
    elseif block.t == "BlockQuote" then
      block.content = normalize_native_blocks(block.content)
      out[#out + 1] = block
    elseif block.t == "Div" then
      block.content = normalize_native_blocks(block.content)
      out[#out + 1] = block
    elseif block.t == "BulletList" or block.t == "OrderedList" then
      local items = {}
      for _, item in ipairs(block.content) do
        items[#items + 1] = normalize_native_blocks(item)
      end
      block.content = items
      out[#out + 1] = block
    elseif block.t == "DefinitionList" then
      local items = {}
      for _, entry in ipairs(block.content) do
        local term, definitions = entry[1], entry[2]
        local new_definitions = {}
        for _, definition in ipairs(definitions) do
          new_definitions[#new_definitions + 1] =
            normalize_native_blocks(definition)
        end
        items[#items + 1] = { term, new_definitions }
      end
      block.content = items
      out[#out + 1] = block
    else
      out[#out + 1] = block
    end
  end
  return out
end

local function render_callout(kind, title, blocks)
  if type(kind) ~= "string" or not kind:match("^[A-Za-z0-9_%-]+$") then
    kind = "note"
  end
  local tone, icon = lookup_kind(kind)
  if title == nil or #title == 0 then
    title = { pandoc.Str(default_title(kind)) }
  end
  local out = {
    pandoc.RawBlock(
      "latex",
      "\\begin{BobCallout}{" .. tone .. "}{" .. icon .. "}"
    ),
  }
  local title_row = { pandoc.RawInline("latex", "\\BobCalloutTitleBegin{}") }
  for _, inline in ipairs(title) do
    title_row[#title_row + 1] = inline
  end
  title_row[#title_row + 1] = pandoc.RawInline("latex", "\\BobCalloutTitleEnd{}")
  out[#out + 1] = pandoc.Plain(title_row)
  for _, block in ipairs(normalize_latex_blocks(blocks)) do
    out[#out + 1] = block
  end
  out[#out + 1] = pandoc.RawBlock("latex", "\\end{BobCallout}")
  return out
end

local function has_class(classes, wanted)
  for _, class in ipairs(classes or {}) do
    if class == wanted then
      return true
    end
  end
  return false
end

local function title_div_inlines(div)
  if div == nil or div.t ~= "Div" or #div.content ~= 1 then
    return nil
  end
  local block = div.content[1]
  if block.t == "Para" or block.t == "Plain" then
    return block.content
  end
  return nil
end

function BlockQuote(blockquote)
  if #blockquote.content == 0 then
    return nil
  end
  local kind, title, body_lead = split_header(blockquote.content[1])
  if kind == nil then
    return nil
  end
  local body = {}
  if body_lead ~= nil then
    body[#body + 1] = body_lead
  end
  for index = 2, #blockquote.content do
    body[#body + 1] = blockquote.content[index]
  end
  if not is_latex() then
    -- Catalog pass: keep the quote container so code order is preserved,
    -- but demote inner headers so they do not open new catalog sections.
    -- Keep the author title as a leading Para so title links still catalog.
    local native_body = {}
    if title ~= nil and #title > 0 then
      native_body[#native_body + 1] = pandoc.Para(title)
    end
    for _, block in ipairs(body) do
      native_body[#native_body + 1] = block
    end
    blockquote.content = normalize_native_blocks(native_body)
    return blockquote
  end
  return render_callout(kind, title, body)
end

function Div(div)
  if not is_latex() then
    local native_classes = div.classes or {}
    local is_native_callout = has_class(native_classes, "callout")
    if not is_native_callout then
      for _, kind in ipairs({ "note", "tip", "important", "warning", "caution" }) do
        if has_class(native_classes, kind) then
          is_native_callout = true
          break
        end
      end
      if not is_native_callout then
        return nil
      end
    end
    div.content = normalize_native_blocks(div.content)
    return div
  end
  local classes = div.classes or {}
  local is_snapshot_callout = has_class(classes, "callout")
  local native_kind = nil
  if not is_snapshot_callout then
    for _, kind in ipairs({ "note", "tip", "important", "warning", "caution" }) do
      if has_class(classes, kind) then
        native_kind = kind
        break
      end
    end
    if native_kind == nil then
      return nil
    end
  end

  local title = nil
  local first_title = div.content[1]
  local title_class = is_snapshot_callout and "callout-title" or "title"
  if first_title ~= nil
    and first_title.t == "Div"
    and has_class(first_title.classes, title_class)
  then
    title = title_div_inlines(first_title)
    if title ~= nil then
      local body = {}
      for index = 2, #div.content do
        body[#body + 1] = div.content[index]
      end
      local kind = native_kind
      if is_snapshot_callout then
        kind = div.attributes and div.attributes.kind or "note"
      end
      return render_callout(kind, title, body)
    end
  end

  if is_snapshot_callout then
    local kind = div.attributes and div.attributes.kind or "note"
    return render_callout(kind, title, div.content)
  end
  -- Native alert Divs become callouts only when Pandoc supplied their title
  -- child; an unrelated `.note` or `.warning` Div remains untouched.
  return nil
end
