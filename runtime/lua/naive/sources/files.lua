local cache = require("naive.sources.cache")
local indexes = {}

local function checkout(cwd, host, key)
  local function expire() indexes[key] = nil end
  local search
  local lookup = cache("◌ Searching files…", 3000, function(query, done)
    naive.defer(60000, expire)
    local ok, paths = pcall(function()
      search = search or naive.host.index(cwd, { host = host })
      return search(query, 50)
    end)
    if not ok then
      search = nil
      return done(nil, "File search failed · " .. tostring(paths):match("^[^\n]+"))
    end
    done(paths)
  end)
  indexes[key] = function(query, refresh)
    return lookup(query, refresh)
  end
  return indexes[key]
end

return {
  name = "files",
  trigger = "@",
  complete = function(ctx, refresh)
    local session = ctx.session
    local cwd = ctx.cwd or (session and (session.ready and session.cwd or session.root))
    if not cwd then return {}, "File completion requires a working directory" end
    local host = session and session.host
    local key = (host or "") .. "\0" .. cwd
    local lookup = indexes[key] or checkout(cwd, host, key)
    local paths, hint, pending = lookup(ctx.query:gsub("^%./", ""), refresh)
    local space = ctx.cursor == #ctx.text and " " or ""
    local items = {}
    for _, path in ipairs(paths) do
      local name = path:match("[^/]+$")
      if name and not path:find("%c") then
        local insert = path:sub(1, 1) == "@" and "./" .. path or path
        items[#items + 1] = { label = name, detail = path:sub(1, -#name - 1), insert = insert .. space }
      end
    end
    return items, hint, pending
  end,
}
