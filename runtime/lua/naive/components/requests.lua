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

  local room = math.max(1, ctx.height - 6)
  local heading = prefix .. title
  local question = item.kind == "question"
  local label_width = 0
  for _, action in ipairs(item.actions) do
    if action.detail then label_width = math.max(label_width, naive.str.width(action.label)) end
  end
  local header
  if question and room > 1 then
    local lines = ui.markdown(heading, math.max(1, ctx.width - 4))
    local count = math.min(#lines, 3, room - 1)
    for i = 1, count do table.insert(lines[i], 1, ui.span("  ")) end
    header = ui.text(lines, { height = count })
    room = room - count
  end
  local height = math.min(room, question and #item.actions or math.min(1 + #item.actions, 4))
  local list = ui.list {
    key = ("requests/%d/%d/%s"):format(ctx.session.id, item.turn, item.id),
    title = "Requests",
    heading = not header and height > 1 and heading or nil,
    height = height,
    items = item.actions,
    ---@param action Naive.RequestAction
    ---@param state Naive.RowState
    ---@return Naive.Line[]
    render = function(action, state)
      local shortcut = ({ approve = naive.requests.approve, decline = naive.requests.decline })[action.id]
      local key = shortcut and naive.keymap.hint(shortcut)
      local label = (state.selected and "▸ " or "  ") .. (key and (key .. " ") or "") .. action.label
      if not header and height == 1 then label = label .. " · " .. heading end
      local line = { ui.span(naive.str.truncate(label, state.width), "warning", state.selected) }
      if action.detail then
        local used = naive.str.width(label)
        local padding = 2 + math.max(0, math.min(label_width, state.width // 3) + 2 - used)
        local detail = string.rep(" ", padding) .. action.detail:gsub("%s+", " ")
        line[2] = ui.span(naive.str.truncate(detail, math.max(0, state.width - used - 1)), "muted")
      end
      return { line }
    end,
    ---@param action Naive.RequestAction
    on_activate = function(action) naive.requests.respond(item, action.id) end,
  }
  if header then return ui.column { header, list, height = header.height + height } end
  return list
end
