-- Bob note snapshot print profile (see docs/highlights-create.md).
--
-- Profile-specific --lua-filter after the shared callouts filter. It maps the
-- projected-Markdown contract to note.tex macros by wrapping AST content
-- with fixed RawInline/RawBlock delimiters. It never stringifies user
-- content into a TeX string with pandoc.write. Links, emphasis, code,
-- anchors, and return-link additions remain AST content.
--
-- Processing order inside Pandoc(doc), using only APIs stable in pandoc
-- 3.1.11.1 and newer:
--   1. read flags and the glyph table (bob-glyph-table),
--   2. strip U+FE0F everywhere (body and metadata),
--   3. cmap-driven glyph wrapping for Str (serif) and Code (mono),
--      selecting another body face before Noto,
--   4. task lists (whitelisted st-* only), spans, links with chips,
--      divs, headers (lane/appendix, safe nav labels, needspace),
--   5. long-token break opportunities for Str longer than 24 chars,
--   6. masthead from metadata AST and H1 navigation from headers.
-- Navigation is built after return-link pairing so its links gain no pills.
-- The existing return-link report file is never touched, preserving the
-- bob-return-links:false opt-out.
local STATUS_MAP = {
  ["st-open"] = "Open",
  ["st-next"] = "Next",
  ["st-wip"] = "Wip",
  ["st-blocked"] = "Blocked",
  ["st-done"] = "Done",
  ["st-canceled"] = "Canceled",
}
local STATUSES = {
  open = true, next = true, wip = true, blocked = true, scheduled = true
}
local STAT_GLYPH = {
  open = "\\BobStOpen{}",
  next = "\\BobStNext{}",
  wip = "\\BobStWip{}",
  blocked = "\\BobStBlocked{}",
  scheduled = "\\BobStBlocked{}",
}
local FE0F = "\239\184\143"
local GLYPHS = { fallback = {}, serif_uncovered = {}, sans_uncovered = {}, mono_uncovered = {} }
local function load_glyph_table(path)
  if not path or path == "" then return end
  local ok, tbl = pcall(dofile, path)
  if not ok or type(tbl) ~= "table" then return end
  for k, v in pairs(tbl) do
    if type(k) == "number" and v then GLYPHS.fallback[k] = true end
  end
  for _, name in ipairs({ "serif_uncovered", "sans_uncovered", "mono_uncovered" }) do
    local sub = tbl[name]
    if type(sub) == "table" then
      for k, v in pairs(sub) do
        if type(k) == "number" and v then GLYPHS[name][k] = true end
      end
    end
  end
end
local function strip_fe0f_text(text)
  return (text:gsub(FE0F, ""))
end
local function utf8_codes(text)
  local out = {}
  if utf8 and utf8.codes then
    for _, cp in utf8.codes(text) do out[#out + 1] = cp end
  else
    for i = 1, #text do out[#out + 1] = text:byte(i) end
  end
  return out
end
local function utf8_char(cp)
  if utf8 and utf8.char then
    local ok, ch = pcall(utf8.char, cp)
    if ok then return ch end
  end
  return string.char(cp % 256)
end
local function wrap_kind_for_str(cp)
  if GLYPHS.fallback[cp] then return "fallback" end
  if GLYPHS.serif_uncovered[cp] then
    if not GLYPHS.mono_uncovered[cp] then return "mono" end
    if not GLYPHS.sans_uncovered[cp] then return "sans" end
    return "fallback"
  end
  return nil
end
local function wrap_kind_for_code(cp)
  if GLYPHS.fallback[cp] then return "fallback" end
  if GLYPHS.mono_uncovered[cp] then
    if not GLYPHS.serif_uncovered[cp] then return "serif" end
    if not GLYPHS.sans_uncovered[cp] then return "sans" end
    return nil
  end
  return nil
end
local BEGIN_END = {
  fallback = { "\\BobFallbackBegin{}", "\\BobFallbackEnd{}" },
  mono = { "\\BobMonoGlyphBegin{}", "\\BobMonoGlyphEnd{}" },
  sans = { "\\BobSansGlyphBegin{}", "\\BobSansGlyphEnd{}" },
  serif = { "\\BobSerifGlyphBegin{}", "\\BobSerifGlyphEnd{}" },
}
local function raw_latex(text) return pandoc.RawInline("latex", text) end
local function raw_block(text) return pandoc.RawBlock("latex", text) end
-- Split Str text into AST inlines with glyph wrapping and long-token breaks.
-- Long Str (>24 chars) gains \allowbreak{} after _, /, -, and . with no
-- visible spacers. Never stringifies surrounding content.
local function wrap_str_text(text)
  text = strip_fe0f_text(text)
  local cps = utf8_codes(text)
  if #cps == 0 then return { pandoc.Str("") } end
  local out = {}
  local buf = {}
  local cur_kind = nil
  local function flush_buf()
    if #buf == 0 then return end
    local chunk = table.concat(buf)
    buf = {}
    if cur_kind == nil then
      if #utf8_codes(chunk) > 24 then
        local parts = {}
        local piece = {}
        for _, cp in ipairs(utf8_codes(chunk)) do
          piece[#piece + 1] = utf8_char(cp)
          if cp == 0x5F or cp == 0x2F or cp == 0x2D or cp == 0x2E then
            parts[#parts + 1] = table.concat(piece)
            parts[#parts + 1] = "\0BREAK\0"
            piece = {}
          end
        end
        if #piece > 0 then parts[#parts + 1] = table.concat(piece) end
        for _, part in ipairs(parts) do
          if part == "\0BREAK\0" then
            out[#out + 1] = raw_latex("\\allowbreak{}")
          elseif part ~= "" then
            out[#out + 1] = pandoc.Str(part)
          end
        end
      else
        out[#out + 1] = pandoc.Str(chunk)
      end
    else
      local be = BEGIN_END[cur_kind]
      out[#out + 1] = raw_latex(be[1])
      out[#out + 1] = pandoc.Str(chunk)
      out[#out + 1] = raw_latex(be[2])
    end
    cur_kind = nil
  end
  for _, cp in ipairs(cps) do
    local kind = wrap_kind_for_str(cp)
    if kind ~= cur_kind then flush_buf() cur_kind = kind end
    buf[#buf + 1] = utf8_char(cp)
  end
  flush_buf()
  return out
end
-- Split Code text with mono-role fallback wrapping (no long-token breaks;
-- the code-break filter already ran).
local function wrap_code_text(text)
  text = strip_fe0f_text(text)
  local cps = utf8_codes(text)
  local out = {}
  local buf = {}
  local cur_kind = nil
  local function flush_buf(is_code)
    if #buf == 0 then return end
    local chunk = table.concat(buf)
    buf = {}
    if cur_kind == nil then
      out[#out + 1] = pandoc.Code(chunk)
    else
      local be = BEGIN_END[cur_kind]
      out[#out + 1] = raw_latex(be[1])
      out[#out + 1] = pandoc.Str(chunk)
      out[#out + 1] = raw_latex(be[2])
    end
  end
  for _, cp in ipairs(cps) do
    local kind = wrap_kind_for_code(cp)
    if kind ~= cur_kind then flush_buf() cur_kind = kind end
    buf[#buf + 1] = utf8_char(cp)
  end
  flush_buf()
  return out
end
-- Parse a textual div/meta attribute as AST inlines without stringifying
-- surrounding content. Falls back to a plain Str on parse failure.
local function parse_inlines(text)
  if not text or text == "" then return {} end
  local ok, doc = pcall(pandoc.read, text, "commonmark_x")
  if ok and doc and doc.blocks and #doc.blocks > 0 then
    local first = doc.blocks[1]
    if first.t == "Para" or first.t == "Plain" then
      return first.content
    end
  end
  return { pandoc.Str(text) }
end
-- Keep user text from div/header attributes inert: split on whitespace into
-- Str/Space so the LaTeX writer escapes the tokens and never re-parses
-- Markdown, HTML, or TeX from field labels, rules, or group kickers.
local function literal_inlines(text)
  if not text or text == "" then return {} end
  local out = {}
  local first = true
  for token in text:gmatch("%S+") do
    if not first then out[#out + 1] = pandoc.Space() end
    first = false
    out[#out + 1] = pandoc.Str(token)
  end
  return out
end
-- Album edition helpers (album_print phase). All user content stays AST;
-- only fixed TeX wrappers and generated safe labels are interpolated.
local ALBUM_SAFE_PREFIX = "bobalbum"
local album_safe_by_id = {}
local album_bob_kind = nil
local function has_class(el, name)
  if not el or not el.classes then return false end
  for _, c in ipairs(el.classes) do if c == name then return true end end
  return false
end
local function uppercase_inlines(inlines)
  local out = {}
  for _, el in ipairs(inlines) do
    if el.t == "Str" then
      out[#out + 1] = pandoc.Str(el.text:upper())
    else
      out[#out + 1] = el
    end
  end
  return out
end
local function is_arrow_link(el)
  if not el or el.t ~= "Link" then return false end
  local ok, s = pcall(pandoc.utils.stringify, el.content)
  return ok and s == "↗"
end
local function is_inlines_list(value)
  if type(value) ~= "table" then return false end
  if value.t ~= nil then return false end
  if #value == 0 then return false end
  local first = value[1]
  -- Inline elements are userdata in pandoc's Lua, not tables.
  local ok, tag = pcall(function() return first.t end)
  return ok and tag ~= nil
end
local function meta_to_inlines(value)
  if value == nil then return nil end
  if type(value) == "string" then return parse_inlines(value) end
  if type(value) ~= "table" then return nil end
  if value.t == "MetaInlines" then return value.content end
  if value.t == "MetaString" then return parse_inlines(value.text) end
  if is_inlines_list(value) then return value end
  return nil
end
local function meta_to_string(value)
  if value == nil then return nil end
  if type(value) == "string" then return value end
  if type(value) == "boolean" or type(value) == "number" then return tostring(value) end
  if type(value) ~= "table" then return nil end
  local ok, s = pcall(pandoc.utils.stringify, value)
  if ok then return s end
  return nil
end
local function is_meta_list(value)
  if value == nil or type(value) ~= "table" then return false end
  if value.t == "MetaList" then return true end
  return value.t == nil and #value > 0
end
local function is_meta_map(value)
  if value == nil or type(value) ~= "table" then return false end
  if value.t == "MetaMap" then return true end
  return value.t == nil and (value["status"] ~= nil or value["count"] ~= nil)
end
-- soul's strikeout reconstruction cannot parse raw font wrappers or inline
-- code. Keep ordinary words visibly struck, and leave those already
-- formatted runs intact so one glyph or code span cannot abort the PDF.
local function strikeout_with_plain_runs(content)
  local out = {}
  local run = {}
  local outside_font_wrapper = false
  local function flush_run()
    if #run > 0 then
      out[#out + 1] = pandoc.Strikeout(run)
      run = {}
    end
  end
  for _, inline in ipairs(content) do
    local raw = inline.t == "RawInline" and inline.format == "latex" and inline.text or ""
    if raw:match("^\\Bob[%a]+Begin{}$") then
      flush_run()
      outside_font_wrapper = true
      out[#out + 1] = inline
    elseif outside_font_wrapper then
      out[#out + 1] = inline
      if raw:match("^\\Bob[%a]+End{}$") then
        outside_font_wrapper = false
      end
    elseif inline.t == "Str" or inline.t == "Space" or inline.t == "SoftBreak" or inline.t == "LineBreak" then
      run[#run + 1] = inline
    else
      flush_run()
      out[#out + 1] = inline
    end
  end
  flush_run()
  return out
end
-- Recursively process inlines: Str/Code glyph wrapping, Span/Link mapping.
-- Returns a new inline list, preserving anchors and return-link additions.
local function process_inlines(inlines)
  local out = {}
  for _, el in ipairs(inlines) do
    if el.t == "Str" then
      for _, n in ipairs(wrap_str_text(el.text)) do out[#out + 1] = n end
    elseif el.t == "Code" then
      for _, n in ipairs(wrap_code_text(el.text)) do
        if n.t == "Code" then
          n.attr = el.attr
          out[#out + 1] = n
        else
          out[#out + 1] = n
        end
      end
    elseif el.t == "Span" then
      local classes = {}
      if el.classes then for _, c in ipairs(el.classes) do classes[c] = true end end
      local content = process_inlines(el.content)
      if classes["chip"] and classes["chip-accent"] then
        out[#out + 1] = raw_latex("\\BobChipAccentBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobChipAccentEnd{}")
      elseif classes["chip"] then
        out[#out + 1] = raw_latex("\\BobChipBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobChipEnd{}")
      elseif classes["label"] then
        out[#out + 1] = raw_latex("\\BobLabelBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobLabelEnd{}")
      elseif classes["bob-crumb"] then
        out[#out + 1] = raw_latex("\\BobFaintBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobFaintEnd{}")
      elseif classes["muted"] then
        out[#out + 1] = raw_latex("\\BobMutedBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobMutedEnd{}")
      elseif classes["missing"] then
        out[#out + 1] = raw_latex("\\BobMissingBegin{}")
        for _, n in ipairs(content) do out[#out + 1] = n end
        out[#out + 1] = raw_latex("\\BobMissingEnd{}")
      elseif classes["st"] then
        for _, n in ipairs(content) do out[#out + 1] = n end
      elseif el.identifier and el.identifier ~= "" and #content == 0
          and el.identifier:match("^[%w:._-]+$") then
        -- The LaTeX writer places a native Span anchor after \item in a new
        -- paragraph. Task rows need their first text on the item baseline, so
        -- preserve the safe projected ID as a fixed inline anchor command.
        -- The hypertarget names the destination (coverage reads it); the
        -- label keeps page references working.
        out[#out + 1] = raw_latex("\\hypertarget{" .. el.identifier .. "}{}\\phantomsection\\label{" .. el.identifier .. "}")
      else
        el.content = content
        out[#out + 1] = el
      end
    elseif el.t == "Link" then
      local classes = {}
      if el.classes then for _, c in ipairs(el.classes) do classes[c] = true end end
      el.content = process_inlines(el.content)
      if classes["chip"] and classes["chip-accent"] then
        out[#out + 1] = raw_latex("\\BobChipAccentBegin{}")
        out[#out + 1] = el
        out[#out + 1] = raw_latex("\\BobChipAccentEnd{}")
      elseif classes["chip"] then
        out[#out + 1] = raw_latex("\\BobChipBegin{}")
        out[#out + 1] = el
        out[#out + 1] = raw_latex("\\BobChipEnd{}")
      else
        out[#out + 1] = el
      end
    elseif el.t == "Strikeout" then
      for _, n in ipairs(strikeout_with_plain_runs(process_inlines(el.content))) do
        out[#out + 1] = n
      end
    elseif el.t == "Emph" or el.t == "Strong" or el.t == "Superscript" or el.t == "Subscript" or el.t == "SmallCaps" then
      el.content = process_inlines(el.content)
      out[#out + 1] = el
    elseif el.t == "Quoted" then
      el.content = process_inlines(el.content)
      out[#out + 1] = el
    elseif el.t == "Cite" then
      el.content = process_inlines(el.content)
      out[#out + 1] = el
    elseif el.t == "Image" then
      if el.caption then el.caption = process_inlines(el.caption) end
      -- Keep the image itself as Pandoc AST so its source path and size stay
      -- escaped by Pandoc; only fixed TeX wrappers surround it.
      out[#out + 1] = raw_latex("\\BobImageBegin{}")
      out[#out + 1] = el
      out[#out + 1] = raw_latex("\\BobImageEnd{}")
    elseif el.t == "Note" then
      el.content = process_blocks(el.content)
      out[#out + 1] = el
    else
      out[#out + 1] = el
    end
  end
  return out
end
-- Status marker at the start of a task list item: empty Span with .st and
-- one whitelisted .st-* class. Returns the Bob status name or nil.
local function task_status_of_item(first_block)
  if not first_block then return nil end
  if first_block.t ~= "Para" and first_block.t ~= "Plain" then return nil end
  local first = first_block.content[1]
  if not first or first.t ~= "Span" then return nil end
  local has_st = false
  local status = nil
  if first.classes then
    for _, c in ipairs(first.classes) do
      if c == "st" then has_st = true end
      if STATUS_MAP[c] then status = STATUS_MAP[c] end
    end
  end
  if has_st and status then return status end
  return nil
end
-- Convert one BulletList to BobTasks with AST-preserving wrappers.
-- Only status-marked items become BobTask rows; other items keep muted
-- bullets via BobOrdinaryItem. Every child block is preserved, including
-- nested lists (already processed bottom-up by explicit recursion).
local function convert_task_list(items)
  local out = {}
  out[#out + 1] = raw_block("\\begin{BobTasks}")
  for _, item in ipairs(items) do
    -- Detect the status on the unprocessed item: process_inlines drops the
    -- empty .st marker, so re-detecting after processing would miss it.
    local status = task_status_of_item(item[1])
    local blocks = process_blocks(item)
    if status then
      -- The marker Span is already consumed by process_inlines (empty .st
      -- emits nothing); drop a leading empty Para/Plain if one remains and
      -- keep anchors, links, chips, and child blocks.
      if blocks[1] and (blocks[1].t == "Para" or blocks[1].t == "Plain") and #blocks[1].content == 0 then
        table.remove(blocks, 1)
      end
      if blocks[1] and (blocks[1].t == "Para" or blocks[1].t == "Plain") then
        table.insert(blocks[1].content, 1, raw_latex("\\BobTask{" .. status .. "}"))
      else
        out[#out + 1] = raw_block("\\BobTask{" .. status .. "}\\leavevmode")
      end
      for _, b in ipairs(blocks) do out[#out + 1] = b end
    else
      if blocks[1] and (blocks[1].t == "Para" or blocks[1].t == "Plain") then
        table.insert(blocks[1].content, 1, raw_latex("\\BobOrdinaryItem{}"))
      else
        out[#out + 1] = raw_block("\\BobOrdinaryItem{}\\leavevmode")
      end
      for _, b in ipairs(blocks) do out[#out + 1] = b end
    end
  end
  out[#out + 1] = raw_block("\\end{BobTasks}")
  return out
end
-- A fitted Mermaid diagram: Para with exactly \BobFitBegin{}, Image,
-- \BobFitEnd{} (see diagrams.tex). Match these exact strings only.
local function is_fit_wrapped_image(content)
  if #content ~= 3 then return false end
  local first = content[1]
  local middle = content[2]
  local last = content[3]
  return first.t == "RawInline" and first.format == "latex"
    and first.text == "\\BobFitBegin{}"
    and middle.t == "Image"
    and last.t == "RawInline" and last.format == "latex"
    and last.text == "\\BobFitEnd{}"
end
-- Album edition block handlers. Every handler keeps user content as AST
-- and only adds fixed TeX wrappers plus generated safe labels.
local function para_wrapped(begin_tex, inlines, end_tex)
  local out = { raw_latex(begin_tex) }
  for _, n in ipairs(inlines) do out[#out + 1] = n end
  out[#out + 1] = raw_latex(end_tex)
  return pandoc.Para(out)
end
local function album_contents_entry_para(link, is_group, safe, depth)
  local processed = process_inlines({ link })
  local indent = string.format("%.1fem", (depth or 0) * 1.2)
  local bgn = is_group and "\\BobContentsGroupBegin{}" or "\\BobContentsRecordBegin{}"
  local fin = is_group and "\\BobContentsGroupEnd{}" or "\\BobContentsRecordEnd{}"
  local inlines = { raw_latex("\\BobContentsIndent{" .. indent .. "}"), raw_latex(bgn) }
  for _, n in ipairs(processed) do inlines[#inlines + 1] = n end
  inlines[#inlines + 1] = raw_latex(fin)
  if safe and safe ~= "" then
    inlines[#inlines + 1] = raw_latex("\\BobContentsPage{" .. safe .. "}")
  end
  return pandoc.Para(inlines)
end
local function album_contents_abstract_para(span, depth)
  local indent = string.format("%.1fem", (depth or 0) * 1.2)
  local processed = process_inlines(span.content)
  local inlines = { raw_latex("\\BobContentsIndent{" .. indent .. "}"), raw_latex("\\BobContentsAbstractBegin{}") }
  for _, n in ipairs(processed) do inlines[#inlines + 1] = n end
  inlines[#inlines + 1] = raw_latex("\\BobContentsAbstractEnd{}")
  return pandoc.Para(inlines)
end
local function album_contents_link_and_lede(first)
  if not first or (first.t ~= "Para" and first.t ~= "Plain") then
    return nil, nil
  end
  if #first.content < 1 or first.content[1].t ~= "Link" then
    return nil, nil
  end
  local lede = nil
  for k = 2, #first.content do
    local el = first.content[k]
    if el.t == "Span" and has_class(el, "bob-contents-lede") then
      lede = el
      break
    end
  end
  return first.content[1], lede
end
local function album_contents_lede_span(item, start)
  for k = start, #item do
    local blk = item[k]
    if blk and (blk.t == "Para" or blk.t == "Plain") and #blk.content == 1
      and blk.content[1].t == "Span" and has_class(blk.content[1], "bob-contents-lede") then
      return blk.content[1]
    end
    if blk and (blk.t == "BulletList" or blk.t == "OrderedList") then break end
  end
  return nil
end
local function album_walk_contents_list(list, out, depth)
  depth = depth or 0
  for _, item in ipairs(list.content) do
    local first = item[1]
    -- The abstract rides the link's own block as a lazy continuation, or a
    -- later standalone paragraph when a serializer separates them.
    local link, inline_lede = album_contents_link_and_lede(first)
    local nested_lists = {}
    for k = 2, #item do
      if item[k].t == "BulletList" or item[k].t == "OrderedList" then
        nested_lists[#nested_lists + 1] = item[k]
      end
    end
    if link then
      local target = link.target or ""
      local id = target:sub(1, 1) == "#" and target:sub(2) or ""
      -- Strip any #fragment suffix? Contents links are plain #grp-*/#rec-*.
      local bar = id:find("#", 1, true)
      if bar then id = id:sub(1, bar - 1) end
      local safe = album_safe_by_id[id]
      local is_group = #nested_lists > 0 or id:sub(1, 4) == "grp-"
      out[#out + 1] = album_contents_entry_para(link, is_group, safe, depth)
      local lede = inline_lede or album_contents_lede_span(item, 2)
      if is_group and lede then
        out[#out + 1] = album_contents_abstract_para(lede, depth)
      end
    end
    for _, nested in ipairs(nested_lists) do
      album_walk_contents_list(nested, out, depth + 1)
    end
  end
end
local function process_album_contents(div)
  local out = {}
  out[#out + 1] = raw_block("\\BobContentsKicker{}")
  out[#out + 1] = raw_block("\\begin{BobContents}")
  for _, blk in ipairs(div.content) do
    if blk.t == "BulletList" or blk.t == "OrderedList" then
      local entries = {}
      album_walk_contents_list(blk, entries)
      for _, e in ipairs(entries) do out[#out + 1] = e end
    else
      for _, b in ipairs(process_blocks({ blk })) do out[#out + 1] = b end
    end
  end
  out[#out + 1] = raw_block("\\end{BobContents}")
  return out
end
local function process_album_contents_empty(div)
  local inner = {}
  for _, blk in ipairs(div.content) do
    if blk.t == "Para" or blk.t == "Plain" then
      for _, n in ipairs(process_inlines(blk.content)) do inner[#inner + 1] = n end
    else
      for _, b in ipairs(process_blocks({ blk })) do
        if b.t == "Para" or b.t == "Plain" then
          for _, n in ipairs(b.content) do inner[#inner + 1] = n end
        end
      end
    end
  end
  local wrapped = { raw_latex("\\BobContentsEmptyBegin{}") }
  for _, n in ipairs(inner) do wrapped[#wrapped + 1] = n end
  wrapped[#wrapped + 1] = raw_latex("\\BobContentsEmptyEnd{}")
  return { pandoc.Para(wrapped) }
end
local function process_album_key_field(div)
  local label_text = div.attributes and div.attributes["label"] or ""
  local rule_text = div.attributes and div.attributes["rule"] or ""
  local out = {}
  local line = { raw_latex("\\BobKeyFieldLabelBegin{}") }
  local label_inlines =
    uppercase_inlines(process_inlines(literal_inlines(label_text)))
  for _, n in ipairs(label_inlines) do line[#line + 1] = n end
  line[#line + 1] = raw_latex("\\BobKeyFieldLabelEnd{}")
  if rule_text ~= "" then
    line[#line + 1] = pandoc.Space()
    line[#line + 1] = raw_latex("\\BobKeyFieldRuleBegin{}")
    for _, n in ipairs(process_inlines(literal_inlines(rule_text))) do
      line[#line + 1] = n
    end
    line[#line + 1] = raw_latex("\\BobKeyFieldRuleEnd{}")
  else
    line[#line + 1] = raw_latex("\\par\\vspace{2pt}")
  end
  out[#out + 1] = pandoc.Para(line)
  for _, blk in ipairs(div.content) do
    for _, b in ipairs(process_blocks({ blk })) do
      if b.t == "Para" or b.t == "Plain" then
        local row = { raw_latex("\\BobKeyRowBegin{}") }
        local gapped = false
        for _, el in ipairs(b.content) do
          row[#row + 1] = el
          if not gapped and el.t == "RawInline" and el.format == "latex"
            and el.text:match("^\\BobChip.-End{}$") then
            row[#row + 1] = raw_latex("\\hspace{0.6em}")
            gapped = true
          end
        end
        row[#row + 1] = raw_latex("\\BobKeyRowEnd{}")
        out[#out + 1] = pandoc.Para(row)
      else
        out[#out + 1] = b
      end
    end
  end
  return out
end
local function process_album_key(div)
  local out = {}
  out[#out + 1] = raw_block("\\BobKeyKicker{}")
  for _, blk in ipairs(div.content) do
    if blk.t == "Div" and has_class(blk, "bob-key-field") then
      for _, b in ipairs(process_album_key_field(blk)) do
        out[#out + 1] = b
      end
    else
      for _, b in ipairs(process_blocks({ blk })) do
        out[#out + 1] = b
      end
    end
  end
  return out
end
local function process_album_record_meta(div)
  local paras = {}
  for _, blk in ipairs(div.content) do
    if blk.t == "Para" or blk.t == "Plain" then paras[#paras + 1] = blk
    else
      for _, b in ipairs(process_blocks({ blk })) do
        if b.t == "Para" or b.t == "Plain" then paras[#paras + 1] = b end
      end
    end
  end
  local out = {}
  for _, para in ipairs(paras) do
    local built = {}
    for _, el in ipairs(para.content) do
      if is_arrow_link(el) then
        if #built > 0 and built[#built].t == "Space" then table.remove(built) end
        built[#built + 1] = raw_latex("~")
        built[#built + 1] = raw_latex("\\BobArrowBegin{}")
        for _, n in ipairs(process_inlines({ el })) do built[#built + 1] = n end
        built[#built + 1] = raw_latex("\\BobArrowEnd{}")
      else
        for _, n in ipairs(process_inlines({ el })) do built[#built + 1] = n end
      end
    end
    local wrapped = { raw_latex("\\BobRecordMetaBegin{}") }
    for _, n in ipairs(built) do wrapped[#wrapped + 1] = n end
    wrapped[#wrapped + 1] = raw_latex("\\BobRecordMetaEnd{}")
    out[#out + 1] = pandoc.Para(wrapped)
  end
  if #out == 0 then
    out[#out + 1] = pandoc.Para({ raw_latex("\\BobRecordMetaBegin{}"), raw_latex("\\BobRecordMetaEnd{}") })
  end
  return out
end
local function process_album_field(div)
  local label_text = div.attributes and div.attributes["label"] or ""
  local label_inlines = uppercase_inlines(process_inlines(literal_inlines(label_text)))
  local label_para = { raw_latex("\\BobLabelBegin{}") }
  for _, n in ipairs(label_inlines) do label_para[#label_para + 1] = n end
  label_para[#label_para + 1] = raw_latex("\\BobLabelEnd{}")
  local out = { pandoc.Para(label_para) }
  local is_missing = has_class(div, "bob-field-missing")
  local inner_blocks = process_blocks(div.content)
  -- Drop empty Paras from the field body.
  local kept = {}
  for _, b in ipairs(inner_blocks) do
    if (b.t == "Para" or b.t == "Plain") and #b.content == 0 then
    else kept[#kept + 1] = b end
  end
  if is_missing then
    if #kept == 0 then
      kept = { pandoc.Para({ pandoc.Str("Not written yet") }) }
    end
    for _, b in ipairs(kept) do
      if b.t == "Para" or b.t == "Plain" then
        local wrapped = { raw_latex("\\BobMissingBegin{}") }
        for _, n in ipairs(b.content) do wrapped[#wrapped + 1] = n end
        wrapped[#wrapped + 1] = raw_latex("\\BobMissingEnd{}")
        out[#out + 1] = pandoc.Para(wrapped)
      else
        out[#out + 1] = b
      end
    end
    return out
  end
  if #kept == 0 then return out end
  out[#out + 1] = raw_block("\\begin{BobRuled}")
  for _, b in ipairs(kept) do
    if b.t == "Para" or b.t == "Plain" then
      local wrapped = { raw_latex("\\BobFieldBegin{}") }
      for _, n in ipairs(b.content) do wrapped[#wrapped + 1] = n end
      wrapped[#wrapped + 1] = raw_latex("\\BobFieldEnd{}")
      out[#out + 1] = pandoc.Para(wrapped)
    else
      out[#out + 1] = b
    end
  end
  out[#out + 1] = raw_block("\\end{BobRuled}")
  return out
end
local function process_album_record_body(div)
  return process_blocks(div.content)
end
local function process_album_subgroup_para(blk)
  local span = blk.content[1]
  local inner = process_inlines(span.content)
  local upped = uppercase_inlines(inner)
  local wrapped = { raw_latex("\\BobSubgroupBegin{}") }
  for _, n in ipairs(upped) do wrapped[#wrapped + 1] = n end
  wrapped[#wrapped + 1] = raw_latex("\\BobSubgroupEnd{}")
  return {
    raw_block("\\needspace{4\\baselineskip}"),
    pandoc.Para(wrapped),
    raw_block("\\nopagebreak"),
  }
end
local function process_album_micro_para(blk)
  local span = blk.content[1]
  local ident = span.identifier or ""
  local inner = process_inlines(span.content)
  local upped = uppercase_inlines(inner)
  -- Preserve the namespaced anchor on the span so #rec-*--heading jumps survive.
  local kept_span = pandoc.Span(upped, pandoc.Attr(ident, { "bob-micro" }))
  local wrapped = { raw_latex("\\BobMicroBegin{}"), kept_span, raw_latex("\\BobMicroEnd{}") }
  return { raw_block("\\needspace{3\\baselineskip}"), pandoc.Para(wrapped) }
end
local function process_album_group_header(blk)
  local out = {}
  local depth = tonumber(blk.attributes and blk.attributes["depth"]) or math.max((blk.level or 1) - 1, 0)
  local need = 12
  if depth == 1 then need = 10 elseif depth >= 2 then need = 9 end
  out[#out + 1] = raw_block("\\needspace{" .. need .. "\\baselineskip}")
  local kicker = blk.attributes and blk.attributes["kicker"] or ""
  if kicker and kicker ~= "" then
    local kin = uppercase_inlines(process_inlines(literal_inlines(kicker)))
    local para = { raw_latex("\\BobGroupKickerBegin{}") }
    for _, n in ipairs(kin) do para[#para + 1] = n end
    para[#para + 1] = raw_latex("\\BobGroupKickerEnd{}")
    out[#out + 1] = pandoc.Para(para)
  end
  blk.content = process_inlines(blk.content)
  out[#out + 1] = blk
  local id = blk.identifier or ""
  if id:match("^[%w:._-]+$") then
    out[#out + 1] = raw_block("\\hypertarget{" .. id .. "}{}")
  end
  local safe = album_safe_by_id[id]
  if safe then out[#out + 1] = raw_block("\\label{" .. safe .. "}") end
  out[#out + 1] = raw_block("\\nopagebreak")
  return out
end
local function process_album_record_header(blk)
  local is_row = has_class(blk, "bob-row")
  local need = is_row and 2 or 7
  blk.content = process_inlines(blk.content)
  local out = { raw_block("\\needspace{" .. need .. "\\baselineskip}"), blk }
  local id = blk.identifier or ""
  if id:match("^[%w:._-]+$") then
    out[#out + 1] = raw_block("\\hypertarget{" .. id .. "}{}")
  end
  local safe = album_safe_by_id[id]
  if safe then out[#out + 1] = raw_block("\\label{" .. safe .. "}") end
  out[#out + 1] = raw_block("\\nopagebreak")
  return out
end
-- Recursively process blocks bottom-up (children before parents).
function process_blocks(blocks)
  local out = {}
  for _, blk in ipairs(blocks) do
    if blk.t == "Para" or blk.t == "Plain" then
      if album_bob_kind and #blk.content == 1 and blk.content[1].t == "Span" then
        local span = blk.content[1]
        if has_class(span, "bob-subgroup") then
          for _, b in ipairs(process_album_subgroup_para(blk)) do out[#out + 1] = b end
        elseif has_class(span, "bob-micro") then
          for _, b in ipairs(process_album_micro_para(blk)) do out[#out + 1] = b end
        elseif has_class(span, "bob-lede") then
          out[#out + 1] = para_wrapped("\\BobLedeBegin{}", process_inlines(span.content), "\\BobLedeEnd{}")
        elseif has_class(span, "bob-contents-rule") then
          out[#out + 1] = para_wrapped("\\BobContentsRuleBegin{}", process_inlines(span.content), "\\BobContentsRuleEnd{}")
        else
          local standalone_image = blk.t == "Para"
            and (#blk.content == 1 and blk.content[1].t == "Image"
              or is_fit_wrapped_image(blk.content))
          blk.content = process_inlines(blk.content)
          if standalone_image then
            out[#out + 1] = raw_block("\\par\\vspace{6pt}\\begin{center}")
            out[#out + 1] = blk
            out[#out + 1] = raw_block("\\end{center}\\par\\vspace{6pt}")
          else
            out[#out + 1] = blk
          end
        end
      else
        local standalone_image = blk.t == "Para"
          and (#blk.content == 1 and blk.content[1].t == "Image"
            or is_fit_wrapped_image(blk.content))
        blk.content = process_inlines(blk.content)
        -- Center standalone images (a Para with a single Image) with
        -- environment delimiters; the Image itself stays AST.
        if standalone_image then
          out[#out + 1] = raw_block("\\par\\vspace{6pt}\\begin{center}")
          out[#out + 1] = blk
          out[#out + 1] = raw_block("\\end{center}\\par\\vspace{6pt}")
        else
          out[#out + 1] = blk
        end
      end
    elseif blk.t == "Header" then
      if album_bob_kind and has_class(blk, "bob-group") then
        for _, b in ipairs(process_album_group_header(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and has_class(blk, "bob-record") then
        for _, b in ipairs(process_album_record_header(blk)) do out[#out + 1] = b end
      else
        blk.content = process_inlines(blk.content)
        local has_lane = false
        if blk.classes then
          for _, c in ipairs(blk.classes) do if c == "lane" then has_lane = true end end
        end
        local reserve = has_lane and blk.identifier == "scheduled" and 8 or 4
        out[#out + 1] = raw_block("\\needspace{" .. reserve .. "\\baselineskip}")
        if has_lane then
          out[#out + 1] = pandoc.Para({ raw_latex("\\BobLaneBegin{}") })
          local para_inlines = {}
          for _, n in ipairs(blk.content) do para_inlines[#para_inlines + 1] = n end
          para_inlines[#para_inlines + 1] = raw_latex("\\BobLaneEnd{}")
          out[#out + 1] = pandoc.Para(para_inlines)
        else
          out[#out + 1] = blk
        end
      end
    elseif blk.t == "BulletList" then
      local has_task = false
      for _, item in ipairs(blk.content) do
        if task_status_of_item(item[1]) then has_task = true break end
      end
      if has_task then
        for _, b in ipairs(convert_task_list(blk.content)) do out[#out + 1] = b end
      else
        local items = {}
        for _, item in ipairs(blk.content) do items[#items + 1] = process_blocks(item) end
        blk.content = items
        out[#out + 1] = blk
      end
    elseif blk.t == "OrderedList" then
      local done = {}
      for _, item in ipairs(blk.content) do done[#done + 1] = process_blocks(item) end
      blk.content = done
      out[#out + 1] = blk
    elseif blk.t == "Div" then
      local classes = {}
      if blk.classes then for _, c in ipairs(blk.classes) do classes[c] = true end end
      if album_bob_kind and classes["bob-contents"] then
        for _, b in ipairs(process_album_contents(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-key"] then
        for _, b in ipairs(process_album_key(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-key-field"] then
        for _, b in ipairs(process_album_key_field(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-contents-empty"] then
        for _, b in ipairs(process_album_contents_empty(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-record-meta"] then
        for _, b in ipairs(process_album_record_meta(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-field"] then
        for _, b in ipairs(process_album_field(blk)) do out[#out + 1] = b end
      elseif album_bob_kind and classes["bob-record-body"] then
        for _, b in ipairs(process_album_record_body(blk)) do out[#out + 1] = b end
      else
        local content = process_blocks(blk.content)
      if classes["embed"] then
        local source_text = nil
        if blk.attributes and blk.attributes["source"] then source_text = blk.attributes["source"] end
        out[#out + 1] = raw_block("\\begin{BobEmbed}")
        if source_text then
          local src = process_inlines(parse_inlines(source_text))
          local para = { raw_latex("\\BobEmbedSourceBegin{}") }
          for _, n in ipairs(src) do para[#para + 1] = n end
          para[#para + 1] = raw_latex("\\BobEmbedSourceEnd{}")
          out[#out + 1] = pandoc.Para(para)
        end
        for _, b in ipairs(content) do out[#out + 1] = b end
        out[#out + 1] = raw_block("\\end{BobEmbed}")
      elseif classes["livequery"] then
        out[#out + 1] = raw_block("\\begin{BobLiveQuery}")
        for _, b in ipairs(content) do out[#out + 1] = b end
        out[#out + 1] = raw_block("\\end{BobLiveQuery}")
      elseif classes["compact"] then
        out[#out + 1] = raw_block("\\begin{BobCompact}")
        for _, b in ipairs(content) do out[#out + 1] = b end
        out[#out + 1] = raw_block("\\end{BobCompact}")
      elseif classes["quote"] then
        -- Plain (untyped) quotes keep the pre-callout untitled ruled
        -- container: no synthesized title or icon.
        out[#out + 1] = raw_block("\\begin{BobRuled}")
        for _, b in ipairs(content) do out[#out + 1] = b end
        out[#out + 1] = raw_block("\\end{BobRuled}")
      else
        blk.content = content
        out[#out + 1] = blk
      end
      end
    elseif blk.t == "CodeBlock" then
      blk.text = strip_fe0f_text(blk.text)
      out[#out + 1] = blk
    elseif blk.t == "RawBlock" then
      out[#out + 1] = blk
    elseif blk.t == "Table" or blk.t == "Figure" then
      out[#out + 1] = blk
    else
      if blk.content and type(blk.content) == "table" then
        local ok, _ = pcall(function() blk.content = process_inlines(blk.content) end)
        if not ok then end
      end
      out[#out + 1] = blk
    end
  end
  return out
end
function Pandoc(doc)
  if not FORMAT:match("latex") then return nil end
  local glyph_path = meta_to_string(doc.meta["bob-glyph-table"])
  if glyph_path and glyph_path ~= "" then
    load_glyph_table(glyph_path)
  else
    load_glyph_table("glyphs.lua")
  end
  -- Strip FE0F from metadata strings up front (body Str/Code handled in
  -- process_inlines/process_blocks).
  for k, v in pairs(doc.meta) do
    if type(v) == "table" and v.t == "MetaString" and type(v.text) == "string" then
      v.text = strip_fe0f_text(v.text)
    end
  end
  album_bob_kind = meta_to_string(doc.meta["bob-kind"])
  if album_bob_kind ~= "album" and album_bob_kind ~= "record" and album_bob_kind ~= "track" then album_bob_kind = nil end
  album_safe_by_id = {}
  if album_bob_kind then
    local n = 0
    for _, blk in ipairs(doc.blocks) do
      if blk.t == "Header" and (has_class(blk, "bob-group") or has_class(blk, "bob-record")) then
        local id = blk.identifier or ""
        if id ~= "" and not album_safe_by_id[id] then
          n = n + 1
          album_safe_by_id[id] = ALBUM_SAFE_PREFIX .. tostring(n)
        end
      end
    end
  end
  doc.blocks = process_blocks(doc.blocks)
  if album_bob_kind then
    -- Second pass: hairlines between consecutive records in a group and
    -- record-style switches emitted only on change, at every depth. Each
    -- group opener resets the seen-record flag and clears the record style
    -- so a later record restyles the heading command the group just used.
    local redone = {}
    local current_style = nil
    local seen_record = false
    local i = 1
    while i <= #doc.blocks do
      local blk = doc.blocks[i]
      local nxt = doc.blocks[i + 1]
      if blk.t == "Header" and has_class(blk, "bob-group") then
        seen_record = false
        current_style = nil
        local depth = tonumber(blk.attributes and blk.attributes["depth"]) or math.max((blk.level or 1) - 1, 0)
        redone[#redone + 1] = raw_block("\\BobGroupStyle{" .. tostring(blk.level) .. "}{" .. tostring(depth) .. "}")
        redone[#redone + 1] = blk
        i = i + 1
      elseif blk.t == "RawBlock" and blk.format == "latex" and blk.text:match("^\\needspace{%d+\\baselineskip}$")
        and nxt and nxt.t == "Header" and has_class(nxt, "bob-record") then
        local want = has_class(nxt, "bob-row") and "row" or "full"
        local level = nxt.level or 2
        local style_key = tostring(level) .. ":" .. want
        local need_insert = {}
        if seen_record then need_insert[#need_insert + 1] = raw_block("\\BobAlbumHairline{}") end
        if style_key ~= current_style then
          need_insert[#need_insert + 1] = raw_block("\\BobRecordStyle{" .. tostring(level) .. "}{" .. want .. "}")
          current_style = style_key
        end
        for _, b in ipairs(need_insert) do redone[#redone + 1] = b end
        redone[#redone + 1] = blk
        -- The header itself is emitted on the next loop iteration.
        i = i + 1
      elseif blk.t == "Header" and has_class(blk, "bob-record") then
        redone[#redone + 1] = blk
        seen_record = true
        i = i + 1
      else
        redone[#redone + 1] = blk
        i = i + 1
      end
    end
    doc.blocks = redone
  end
  -- Collect H1 headers for navigation; place safe TeX labels immediately
  -- after each H1 (not inside the title, which would break LaTeX's label
  -- hooks via texorpdfstring) for page refs, rather than interpolating
  -- arbitrary heading ids into raw TeX.
  local h1s = {}
  local safes = {}
  for _, blk in ipairs(doc.blocks) do
    if blk.t == "Header" and blk.level == 1 then h1s[#h1s + 1] = blk end
  end
  local with_labels = {}
  local h1_index = 0
  for _, blk in ipairs(doc.blocks) do
    with_labels[#with_labels + 1] = blk
    if blk.t == "Header" and blk.level == 1 then
      h1_index = h1_index + 1
      local safe = "bobsec" .. tostring(h1_index)
      safes[h1_index] = safe
      with_labels[#with_labels + 1] = raw_block("\\label{" .. safe .. "}")
    end
  end
  doc.blocks = with_labels
  -- Build the masthead from the metadata AST (never stringified).
  local mast = {}
  mast[#mast + 1] = raw_block("\\BobMastheadBegin{}")
  local kicker = meta_to_inlines(doc.meta["bob-kicker"])
  if kicker then mast[#mast + 1] = para_wrapped("\\BobKickerBegin{}", process_inlines(kicker), "\\BobKickerEnd{}") end
  local display = meta_to_inlines(doc.meta["bob-display-title"])
  if display then mast[#mast + 1] = para_wrapped("\\BobDisplayTitleBegin{}", process_inlines(display), "\\BobDisplayTitleEnd{}") end
  local dek = meta_to_inlines(doc.meta["bob-dek"])
  if dek then mast[#mast + 1] = para_wrapped("\\BobDekBegin{}", process_inlines(dek), "\\BobDekEnd{}") end
  local meta_list = doc.meta["bob-meta"]
  if is_meta_list(meta_list) then
    local items = meta_list.content or meta_list
    local joined = {}
    for idx, item in ipairs(items) do
      local inlines = meta_to_inlines(item)
      if inlines then
        if idx > 1 then
          joined[#joined + 1] = pandoc.Space()
          joined[#joined + 1] = pandoc.Str("·")
          joined[#joined + 1] = pandoc.Space()
        end
        for _, n in ipairs(process_inlines(inlines)) do joined[#joined + 1] = n end
      end
    end
    if #joined > 0 then mast[#mast + 1] = para_wrapped("\\BobMetaBegin{}", joined, "\\BobMetaEnd{}") end
  end
  local stats = doc.meta["bob-stats"]
  if is_meta_list(stats) then
    local items = stats.content or stats
    local joined = {}
    for _, item in ipairs(items) do
      if is_meta_map(item) then
        local fields = item.content or item
        local st_raw = meta_to_string(fields["status"])
        local count_raw = meta_to_string(fields["count"])
        if st_raw and STATUSES[st_raw] and count_raw and tonumber(count_raw) then
          if #joined > 0 then
            joined[#joined + 1] = pandoc.Space()
            joined[#joined + 1] = pandoc.Str("·")
            joined[#joined + 1] = pandoc.Space()
          end
          joined[#joined + 1] = raw_latex(STAT_GLYPH[st_raw])
          joined[#joined + 1] = pandoc.Space()
          joined[#joined + 1] = pandoc.Str(tostring(tonumber(count_raw)))
          joined[#joined + 1] = pandoc.Space()
          joined[#joined + 1] = pandoc.Str(st_raw)
        end
      end
    end
    local omitted = meta_to_inlines(doc.meta["bob-omitted"])
    if omitted then
      if #joined > 0 then
        joined[#joined + 1] = pandoc.Space()
        joined[#joined + 1] = pandoc.Str("·")
        joined[#joined + 1] = pandoc.Space()
      end
      for _, n in ipairs(process_inlines(omitted)) do joined[#joined + 1] = n end
    end
    if #joined > 0 then mast[#mast + 1] = para_wrapped("\\BobStatsBegin{}", joined, "\\BobStatsEnd{}") end
  end
  if #h1s > 0 and not album_bob_kind then
    local nav = { raw_latex("\\BobNavBegin{}") }
    for i, h in ipairs(h1s) do
      if i > 1 then nav[#nav + 1] = raw_latex("\\BobNavSep{}") end
      -- Clone heading inlines including glyph-fallback wrappers (safe labels
      -- now live after headings, not inside them, so nothing is filtered).
      local link_inlines = {}
      for _, n in ipairs(h.content) do link_inlines[#link_inlines + 1] = n end
      if #link_inlines == 0 then link_inlines = { pandoc.Str("Section") } end
      nav[#nav + 1] = pandoc.Link(link_inlines, "#" .. h.identifier)
      nav[#nav + 1] = raw_latex("\\BobNavPage{" .. safes[i] .. "}")
    end
    nav[#nav + 1] = raw_latex("\\BobNavEnd{}")
    mast[#mast + 1] = pandoc.Para(nav)
  end
  local snap = meta_to_inlines(doc.meta["bob-snapshot-line"])
  if snap then mast[#mast + 1] = para_wrapped("\\BobSnapshotLineBegin{}", process_inlines(snap), "\\BobSnapshotLineEnd{}") end
  local footer = meta_to_inlines(doc.meta["bob-footer"])
  if footer and #footer > 0 then
    mast[#mast + 1] = raw_block("\\BobFooterBegin{}")
    mast[#mast + 1] = pandoc.Para(process_inlines(footer))
    mast[#mast + 1] = raw_block("\\BobFooterEnd{}")
  end
  mast[#mast + 1] = raw_block("\\BobMastheadRule{}")
  mast[#mast + 1] = raw_block("\\BobMastheadEnd{}")
  local new_blocks = {}
  if album_bob_kind then new_blocks[#new_blocks + 1] = raw_block("\\BobAlbumMode{}") end
  for _, b in ipairs(mast) do new_blocks[#new_blocks + 1] = b end
  for _, b in ipairs(doc.blocks) do new_blocks[#new_blocks + 1] = b end
  doc.blocks = new_blocks
  return doc
end
return { { Pandoc = Pandoc } }
