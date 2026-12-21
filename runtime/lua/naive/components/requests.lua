local ui = require("naive.ui")
local pickers = require("naive.pickers")

-- One action list per session, shared by all of its transcript splits.
---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local requests = ctx.session and ctx.session.requests
  if not requests or #requests == 0 then return end

  local item = requests[1]
  local hint = naive.keymap.hint(pickers.requests)
  local prefix = hint and ("  " .. hint .. " · ") or "  "
  if #requests > 1 then prefix = prefix .. "1/" .. #requests .. " · " end
  local title = item.title
  if item.description ~= "" then title = title .. " · " .. item.description end
  if item.responding then
    return ui.text(prefix .. "Responding · " .. title, { height = 1 })
  end

  local height = math.min(1 + #item.actions, 4, math.max(1, ctx.height - 7))
  return ui.list {
    key = ("requests/%d/%d/%s"):format(ctx.session.id, item.turn, item.id),
    title = "Requests",
    heading = height > 1 and (prefix .. title) or nil,
    height = height,
    items = item.actions,
    ---@param action Naive.RequestAction
    ---@param state Naive.RowState
    ---@return Naive.Line[]
    render = function(action, state)
      local shortcut = ({ approve = naive.requests.approve, decline = naive.requests.decline })[action.id]
      local key = shortcut and naive.keymap.hint(shortcut)
      local label = (state.selected and "▸ " or "  ") .. (key and (key .. " ") or "") .. action.label
      if height == 1 then label = label .. " · " .. title end
      return { { ui.span(label, "warning") } }
    end,
    ---@param action Naive.RequestAction
    on_activate = function(action) naive.requests.respond(item, action.id) end,
  }
end
