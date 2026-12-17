-- bob ref create: rewrite vault paths to obsidian://open and demote
-- unopenable local links to plain text (see docs/highlights-create.md).
--
-- Runs immediately before code_catalog so the catalog records final URIs.
-- Reads `bob-local-links-results` from Meta. Wrap the file read and
-- `pandoc.json.decode` in `pcall`. If metadata is absent or unreadable,
-- non-keep links still become Spans so scheme-less /URI never ships.
-- This filter must never make pandoc fail.
local results = nil

local KEEP_SCHEMES = {
  http = true,
  https = true,
  mailto = true,
  tel = true,
  obsidian = true,
}

local function load_results(meta)
  local value = meta["bob-local-links-results"]
  if value == nil then return end
  local path = pandoc.utils.stringify(value)
  if path == "" then return end
  local ok, data = pcall(function()
    local file = io.open(path, "r")
    if not file then error("missing results") end
    local body = file:read("*a")
    file:close()
    return pandoc.json.decode(body)
  end)
  if ok and type(data) == "table" then
    results = data
  end
end

local function scheme_of(target)
  if type(target) ~= "string" or target == "" then return nil end
  if target:sub(1, 1) == "#" then return "#" end
  local scheme = target:match("^([%a][%w+%.%-]*):")
  if scheme then return scheme:lower() end
  return nil
end

local function is_keep_target(target)
  local scheme = scheme_of(target)
  return scheme == "#" or KEEP_SCHEMES[scheme] == true
end

local function lookup(target)
  if not results then return nil end
  local by_target = results.by_target
  if type(by_target) ~= "table" then return nil end
  local entry = by_target[target]
  if type(entry) == "table" then return entry end
  return nil
end

function Meta(meta)
  load_results(meta)
end

function Link(link)
  local target = link.target or ""
  local entry = lookup(target)
  if type(entry) == "table" then
    local action = entry.action
    if action == "rewrite" and type(entry.uri) == "string" and entry.uri ~= "" then
      link.target = entry.uri
      return link
    end
    if action == "keep" then
      return nil
    end
    return pandoc.Span(link.content)
  end
  if is_keep_target(target) then
    return nil
  end
  return pandoc.Span(link.content)
end

return {
  {Meta = Meta},
  {Link = Link},
}
