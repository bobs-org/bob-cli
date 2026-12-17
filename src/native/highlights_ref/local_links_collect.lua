-- bob ref create: collect every Link in document order
-- (see docs/highlights-create.md, Local file links).
--
-- Throwaway pandoc pass used by the local_links module. Writes a JSON array
-- of `{target, title, autolink}` records to `-M bob-local-links-manifest=`.
-- A pandoc autolink has the `uri` class.
local items = {}

local function has_class(el, name)
  local ok, result = pcall(function()
    return el.classes:includes(name)
  end)
  return ok and result or false
end

return {{
  traverse = "topdown",
  Link = function(link)
    local target = link.target or ""
    local title = link.title
    if type(title) ~= "string" then title = "" end
    items[#items + 1] = {
      target = target,
      title = title,
      autolink = has_class(link, "uri") or has_class(link, "email"),
    }
  end
}, {
  Pandoc = function(doc)
    local manifest_path = nil
    local meta = doc.meta["bob-local-links-manifest"]
    if meta ~= nil then
      manifest_path = pandoc.utils.stringify(meta)
    end
    if not manifest_path or manifest_path == "" then
      return nil
    end
    local encoded = pandoc.json.encode(items)
    if encoded == "{}" then encoded = "[]" end
    local file = io.open(manifest_path, "w")
    if file then
      file:write(encoded)
      file:close()
    end
  end
}}
