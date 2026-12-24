---@class Naive.ReferenceSource
---@field name string
---@field detail string
---@field enabled? fun(): boolean
---@field items fun(session: Naive.Session): Naive.Completion[], string?

local M = {}

-- Keep one checkout per source. A late callback only updates its own snapshot.
---@return Naive.ReferenceSource
local function github(kind, detail)
  local current
  local function lookup(cwd)
    local snapshot = { cwd = cwd, items = {}, hint = "Loading " .. detail:lower() .. "…" }
    current = snapshot
    naive.defer(0, function()
      if current ~= snapshot then return end
      naive.system({
        "gh", kind, "list", "--state", "open", "--limit", "100", "--json", "number,title,url",
      }, { cwd = cwd, timeout = 15000, env = { GH_PROMPT_DISABLED = "1" } }, function(result)
        if current ~= snapshot then return end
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
        naive.defer(ok and 60000 or 10000, function()
          if current == snapshot then current = nil end
        end)
      end)
    end)
  end
  return {
    name = kind, detail = detail,
    enabled = function() return naive.g.github ~= false end,
    items = function(session)
      local cwd = session.ready and session.cwd or session.root
      if not current or current.cwd ~= cwd then lookup(cwd) end
      return current.items, current.hint
    end,
  }
end

M.sources = { github("pr", "Pull requests"), github("issue", "Issues") }

---@param text string
---@param session Naive.Session
---@return Naive.Completion[]?, string?
function M.complete(text, session)
  if not text:find("#", 1, true) then return end
  local start = text:match("^.*%s()") or 1
  if text:sub(start, start) ~= "#" then return end
  local token = text:sub(start + 1)
  local prefix = text:sub(1, start - 1)
  local items = {}
  local kind, query = token:match("^([^:]+):(.*)$")
  for _, source in ipairs(M.sources) do
    if source.enabled and not source.enabled() then goto continue end
    if not kind and source.name:sub(1, #token) == token then
      local label = "#" .. source.name .. ":"
      items[#items + 1] = { text = prefix .. label, label = label, detail = source.detail }
    elseif kind == source.name then
      local rows, hint = source.items(session)
      query = query:lower()
      for _, row in ipairs(rows) do
        local key = row.label:lower():gsub("^#", "")
        if key:sub(1, #query) == query or row.detail:lower():find(query, 1, true) then
          local item = { text = prefix .. row.text .. " ", label = row.label, detail = row.detail }
          if key == query then table.insert(items, 1, item)
          else items[#items + 1] = item end
        end
      end
      if #items == 0 then return {}, hint or "No matching " .. source.detail:lower() end
      return items
    end
    ::continue::
  end
  if #items > 0 then return items end
end

return M
