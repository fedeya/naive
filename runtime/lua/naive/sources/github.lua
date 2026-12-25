local references = require("naive.sources.references")

-- Independent consumers can share the same request, even with different queries.
local function github(kind, detail)
  local cache = {}
  local function lookup(cwd)
    local snapshot = { items = {}, hint = "◌ Loading " .. detail:lower() .. "…", waiting = {} }
    cache[cwd] = snapshot
    naive.defer(0, function()
      naive.system({
        "gh", kind, "list", "--state", "open", "--limit", "100", "--json", "number,title,url",
      }, { cwd = cwd, timeout = 15000, env = { GH_PROMPT_DISABLED = "1" } }, function(result)
        local rows = result.code == 0 and not result.error and naive.json.decode(result.stdout)
        local ok = type(rows) == "table"
        if ok then
          snapshot.hint = nil
          for _, row in ipairs(rows) do
            snapshot.items[#snapshot.items + 1] = {
              label = "#" .. row.number, detail = row.title, text = row.url,
            }
          end
        else
          snapshot.hint = "GitHub lookup failed · check gh and repository access"
        end
        local waiting = snapshot.waiting
        snapshot.waiting = nil
        naive.defer(ok and 60000 or 10000, function() cache[cwd] = nil end)
        for _, refresh in ipairs(waiting) do refresh() end
      end)
    end)
    return snapshot
  end
  return {
    name = kind, detail = detail,
    enabled = function() return naive.g.github ~= false end,
    items = function(session, refresh)
      local cwd = session.ready and session.cwd or session.root
      if not cwd then return {}, "GitHub completion requires a working directory" end
      local snapshot = cache[cwd] or lookup(cwd)
      if snapshot.waiting and refresh then table.insert(snapshot.waiting, refresh) end
      return snapshot.items, snapshot.hint, snapshot.waiting ~= nil
    end,
  }
end

local entries = { github("pr", "Pull requests"), github("issue", "Issues") }
local source = references("github", function() return entries end)
source.entries = entries
return source
