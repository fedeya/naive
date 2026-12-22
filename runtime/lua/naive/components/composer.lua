local side = require("naive.side")
local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  local top = ctx.height >= 12 and 1 or 0
  local margin = ctx.height >= 9 and #session.requests == 0 and 1 or 0
  return ui.input {
    key = "composer",
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = "Write a message…",
    vim = true,
    height = margin + top + 1,
    padding = 2,
    top = top,
    margin_top = margin,
    background = "composer",
    max_rows = math.max(1, math.min(6, ctx.height // 4)),
    ---@param text string
    on_submit = function(text)
      if side.submit(id, text) then return end
      -- Picking up a settled session puts it back on the list.
      if session.stage == "settled" and text:find("%S") then naive.sessions.set_stage(id) end
      naive.sessions.submit(id)
    end,
  }
end
