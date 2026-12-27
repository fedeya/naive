local api = require("naive.github.api")
local cache = require("naive.sources.cache")
local references = require("naive.sources.references")

local function slug(name)
  return name:match("^github%.com/([%w_.-]+/[%w_.-]+)$") or name:match("^[%w_.-]+/[%w_.-]+$")
end

local function repository(cwd, host, done)
  local override = not host and os.getenv("GH_REPO")
  if override and override ~= "" then return done(slug(override)) end
  naive.host.system({ "git", "config", "--get-regexp", "^remote\\..*\\.(url|gh-resolved)$" }, {
    host = host, cwd = cwd, timeout = 15000,
  }, function(result)
    if result.error or result.code ~= 0 then return done(nil) end
    local remotes, selected, first = {}
    for line in result.stdout:gmatch("[^\r\n]+") do
      local name, key, value = line:match("^remote%.(.+)%.([%w-]+) (.+)$")
      if key == "url" then
        remotes[name] = api.repository(value)
        first = first or remotes[name]
      elseif key == "gh-resolved" then
        if value ~= "base" then return done(slug(value)) end
        selected = name
      end
    end
    if selected then return done(remotes[selected]) end
    done(remotes.upstream or remotes.origin or first)
  end)
end

local function github(kind, detail)
  local lookup = cache("◌ Loading " .. detail:lower() .. "…", 60000, function(key, done)
    local host, cwd = key:match("^(.-)%z(.*)$")
    repository(cwd, host ~= "" and host or nil, function(repo)
      if not repo then return done(nil, "Expected a github.com repository") end
      api.references(repo, kind, function(rows, err)
        if err then return done(nil, "GitHub lookup failed · " .. err) end
        local items = {}
        for _, row in ipairs(rows) do
          if type(row.number) ~= "number" or type(row.title) ~= "string" then
            return done(nil, "Incomplete GitHub response")
          end
          items[#items + 1] = {
            label = "#" .. row.number, detail = row.title, text = row.url,
          }
        end
        done(items)
      end)
    end)
  end)
  return {
    name = kind, detail = detail,
    enabled = function() return naive.g.github ~= false end,
    items = function(session, refresh)
      local cwd = session.ready and session.cwd or session.root
      if not cwd then return {}, "GitHub completion requires a working directory" end
      return lookup((session.host or "") .. "\0" .. cwd, refresh)
    end,
  }
end

local entries = { github("pr", "Pull requests"), github("issue", "Issues") }
local source = references("github", function() return entries end)
source.entries = entries
return source
