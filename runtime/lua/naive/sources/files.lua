local cache = require("naive.sources.cache")
local indexes = {}

-- Consumers in the same checkout share a watcher and in-flight searches.
local function checkout(cwd)
  local function expire() indexes[cwd] = nil end
  local search
  local lookup = cache("◌ Searching files…", 3000, function(query, done)
    local ok, paths = pcall(function()
      search = search or naive.host.index(cwd)
      return search(query, 50)
    end)
    if not ok then
      search = nil
      return done(nil, "File search failed · " .. tostring(paths):match("^[^\n]+"))
    end
    done(paths)
  end)
  indexes[cwd] = function(query, refresh)
    naive.defer(60000, expire)
    return lookup(query, refresh)
  end
  return indexes[cwd]
end

return {
  name = "files",
  trigger = "@",
  complete = function(ctx, refresh)
    local session = ctx.session
    local cwd = ctx.cwd or (session and (session.ready and session.cwd or session.root))
    if not cwd then return {}, "File completion requires a working directory" end
    local lookup = indexes[cwd] or checkout(cwd)
    local paths, hint, pending = lookup(ctx.query:gsub("^%./", ""), refresh)
    local space = ctx.cursor == #ctx.text and " " or ""
    local items = {}
    for _, path in ipairs(paths) do
      local name = path:match("[^/]+$")
      if name and not path:find("%c") then
        -- Distinguish a path starting with @ from a new mention.
        local insert = path:sub(1, 1) == "@" and "./" .. path or path
        items[#items + 1] = { label = name, detail = path:sub(1, -#name - 1), insert = insert .. space }
      end
    end
    return items, hint, pending
  end,
}
