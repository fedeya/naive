local mentions = require("naive.mentions")
local M = { name = "agents", trigger = "@" }

local function place(ctx) return ctx.session and ctx.session.host end

local function models(agent, host)
  for _, option in ipairs(naive.sessions.options(agent, nil, nil, { host = host })) do
    if option.id == "model" then
      local choices = {}
      for _, choice in ipairs(option.choices) do
        if choice.id ~= "current" then choices[#choices + 1] = choice end
      end
      return choices
    end
  end
  return {}
end

---@param agent string
---@param model string
---@param host? string
function M.offers(agent, model, host)
  for _, choice in ipairs(models(agent, host)) do
    if choice.id == model then return true end
  end
  return false
end

function M.complete(ctx)
  local items = {}
  local space = ctx.cursor == #ctx.text and " " or ""
  for _, name in ipairs(naive.backends.list(place(ctx))) do
    if name:sub(1, #ctx.query) == ctx.query then
      local label = ctx.trigger .. name
      items[#items + 1] = { insert = label .. space, label = label }
    end
  end
  return items
end

local function matches(choice, query)
  return naive.str.lower(choice.id .. " " .. choice.label):find(query, 1, true)
end

---Search loaded catalogs without starting providers when typing a file name.
function M.mentions(ctx)
  if ctx.query == "" then return {} end
  local query = naive.str.lower(ctx.query)
  local name, provider = query:match("^(.+):([^:]*)$")
  local items = {}
  local space = ctx.cursor == #ctx.text and " " or ""
  for _, agent in ipairs(naive.backends.list(place(ctx))) do
    local term = provider and naive.str.lower(agent):sub(1, #provider) == provider and name or query
    for _, choice in ipairs(models(agent, place(ctx))) do
      if matches(choice, term) then
        local target = "model:" .. agent .. ":" .. choice.id
        local item = {
          label = "@" .. choice.label, detail = agent .. " · " .. choice.id,
          insert = mentions.reference(choice.label, target) .. space,
        }
        if naive.str.lower(choice.id) == term then table.insert(items, 1, item)
        else items[#items + 1] = item end
      end
    end
  end
  return items
end

---Complete `/spawn agent`, or `/spawn agent:model` after a colon.
function M.spawn(ctx)
  local agent, query = ctx.query:match("^@?([^%s:]+):(%S*)$")
  if not agent then return M.complete(ctx) end
  local items = {}
  query = naive.str.lower(query)
  for _, choice in ipairs(models(agent, place(ctx))) do
    if matches(choice, query) then
      local label = ctx.trigger .. agent .. ":" .. choice.id
      items[#items + 1] = { insert = label .. " ", label = label, detail = choice.label }
    end
  end
  return items, #items == 0 and "No matching models. Open the agent once to load its list." or nil
end

return M
