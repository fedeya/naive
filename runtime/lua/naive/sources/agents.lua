local M = { name = "agents", trigger = "@" }

local function models(agent)
  for _, option in ipairs(naive.sessions.options(agent)) do
    if option.id == "model" then return option.choices end
  end
  return {}
end

---@param agent string
---@param model string
function M.offers(agent, model)
  for _, choice in ipairs(models(agent)) do
    if choice.id == model then return true end
  end
  return false
end

function M.complete(ctx)
  local items = {}
  local space = ctx.cursor == #ctx.text and " " or ""
  for _, name in ipairs(naive.backends.list()) do
    if name:sub(1, #ctx.query) == ctx.query then
      local label = ctx.trigger .. name
      items[#items + 1] = { insert = label .. space, label = label }
    end
  end
  return items
end

---Complete `/spawn agent`, or `/spawn agent:model` after a colon.
function M.spawn(ctx)
  local agent, query = ctx.query:match("^@?([^%s:]+):(%S*)$")
  if not agent then return M.complete(ctx) end
  local items = {}
  for _, choice in ipairs(models(agent)) do
    if naive.str.lower(choice.id .. " " .. choice.label):find(naive.str.lower(query), 1, true) then
      local label = ctx.trigger .. agent .. ":" .. choice.id
      items[#items + 1] = { insert = label .. " ", label = label, detail = choice.label }
    end
  end
  return items, #items == 0 and "No matching models. Open the agent once to load its list." or nil
end

return M
