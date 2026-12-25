local cache = require("naive.sources.cache")
local references = require("naive.sources.references")

local function github(kind, detail)
  local lookup = cache("◌ Loading " .. detail:lower() .. "…", 60000, function(cwd, done)
    naive.system({
      "gh", kind, "list", "--state", "open", "--limit", "100", "--json", "number,title,url",
    }, { cwd = cwd, timeout = 15000, env = { GH_PROMPT_DISABLED = "1" } }, function(result)
      local rows = result.code == 0 and not result.error and naive.json.decode(result.stdout)
      if type(rows) ~= "table" then
        return done(nil, "GitHub lookup failed · check gh and repository access")
      end
      local items = {}
      for _, row in ipairs(rows) do
        items[#items + 1] = {
          label = "#" .. row.number, detail = row.title, text = row.url,
        }
      end
      done(items)
    end)
  end)
  return {
    name = kind, detail = detail,
    enabled = function() return naive.g.github ~= false end,
    items = function(session, refresh)
      local cwd = session.ready and session.cwd or session.root
      if not cwd then return {}, "GitHub completion requires a working directory" end
      return lookup(cwd, refresh)
    end,
  }
end

local entries = { github("pr", "Pull requests"), github("issue", "Issues") }
local source = references("github", function() return entries end)
source.entries = entries
return source
