local conversation = require("naive.conversation")
local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  local badge
  if session.status ~= "done" then
    local icon = conversation.icon(session)
    badge = ui.span(icon.text .. " " .. session.status:gsub("_", " "), icon.style)
  end
  -- Show what the next prompt will use, since permissions matter most.
  local label = { conversation.agent(session.provider) }
  for _, option in ipairs(session.options) do label[#label + 1] = option.label end
  local padded = ctx.height >= 12
  return ui.input {
    key = "composer",
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = "Write a message…",
    vim = true,
    height = padded and 3 or 2,
    padded = padded,
    max_rows = math.max(1, math.min(6, ctx.height // 4)),
    border = true,
    label = table.concat(label, " · "),
    badge = badge,
    ---@param text string
    on_submit = function(text)
      -- Picking up a settled session puts it back on the list.
      if session.stage == "settled" and text:find("%S") then naive.sessions.set_stage(id) end
      naive.sessions.submit(id)
    end,
  }
end
