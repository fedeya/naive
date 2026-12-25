local ui = require("naive.ui")
local pickers = require("naive.pickers")
local width = naive.str.width

local function link(text, style, callback)
  local span = ui.span(text, style)
  span.on_click = callback
  return span
end

-- Only present direct answers when the whole question and all labels fit.
---@param item Naive.Request
---@param room integer
---@param keys? string
---@param clipped boolean
local function answers(item, room, keys, clipped)
  local choices = { ui.span("  ") }
  local text_action = type(item.data) == "table" and item.data.text_action
  local only_text = type(text_action) == "string"
  local shortcut = keys and width(keys) + 2 or 0
  local used = 0
  for _, action in ipairs(item.actions) do
    if action.id ~= "decline" then
      if action.id ~= text_action then only_text = false end
      local label = " " .. action.label:gsub("%s+", " ") .. " "
      if used > 0 then
        choices[#choices + 1] = ui.span(" ")
        used = used + 1
      end
      choices[#choices + 1] = link(label, "question.choice", function()
        if action.id == text_action then return pickers.question(item, true) end
        naive.requests.respond(item, action.id)
      end)
      used = used + width(label)
    end
  end
  if used == 0 or used > room or (clipped and not only_text) then
    local open = naive.str.truncate(only_text and " Answer… " or " View options → ", room)
    choices = { ui.span("  "), link(open, "question.choice", pickers.requests) }
    used = width(open)
  end
  if keys and used + shortcut <= room then
    choices[#choices + 1] = ui.span(string.rep(" ", room - used - width(keys)))
    choices[#choices + 1] = link(keys, "question.hint", pickers.requests)
  end
  return choices
end

-- The question stays above the draft without taking focus.
---@param ctx Naive.Context
---@param item Naive.Request
---@param hint? string
local function question(ctx, item, hint)
  local leader = naive.g.mapleader
  local keys = hint and hint:gsub("^<leader>", function() return leader == " " and "Space " or leader end)
  local data = type(item.data) == "table" and item.data or {}
  local progress = data.index and data.total and ("%s/%s"):format(data.index, data.total)
  -- One cell outside and two inside on each side.
  local inner = math.max(1, ctx.width - 6)
  local room = math.max(1, inner - (progress and width(progress) + 2 or 0))
  if #ctx.session.requests > 1 then
    keys = "+" .. (#ctx.session.requests - 1) .. (keys and "  " .. keys or "")
  end
  local title = item.title:gsub("%s+", " ")
  local lines = ui.markdown(title, room)
  if #lines == 0 then lines = { { ui.span(naive.str.truncate(title, room)) } } end
  local count = math.min(#lines, 2, math.max(1, ctx.height - 7))
  local rows = {}
  for i = 1, count do
    local line = lines[i]
    if i == count and count < #lines then
      local parts = {}
      for _, span in ipairs(line) do parts[#parts + 1] = span.text end
      line = { ui.span(naive.str.truncate(table.concat(parts) .. "…", room)) }
    end
    if i == 1 and progress then
      local used = 0
      for _, span in ipairs(line) do used = used + width(span.text) end
      local gap = math.max(0, inner - used - width(progress))
      line[#line + 1] = ui.span(string.rep(" ", gap))
      line[#line + 1] = ui.span(progress, "question.progress")
    end
    table.insert(line, 1, ui.span("  "))
    for _, span in ipairs(line) do span.on_click = pickers.requests end
    rows[i] = line
  end
  if ctx.height > 7 then
    if ctx.height >= 18 then rows[#rows + 1] = {} end
    rows[#rows + 1] = answers(item, inner, keys, count < #lines)
  end
  if ctx.height >= 14 then
    table.insert(rows, 1, {})
    rows[#rows + 1] = {}
  end
  for _, row in ipairs(rows) do
    row.background = "question"
  end
  return ui.row {
    ui.text({}, { width = 1 }), ui.text(rows), ui.text({}, { width = 1 }),
    height = #rows + (ctx.height >= 16 and 1 or 0),
  }
end

-- One action list per session, shared by all of its transcript splits.
---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local requests = ctx.session and ctx.session.requests
  if not requests or #requests == 0 then return end

  local item = requests[1]
  local hint = naive.keymap.hint(pickers.requests)
  if item.kind == "question" and not item.responding then return question(ctx, item, hint) end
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
      local line = { ui.span(naive.str.truncate(label, state.width), "warning", state.selected) }
      if action.detail then
        local used = naive.str.width(label)
        local detail = "  " .. action.detail:gsub("%s+", " ")
        line[2] = ui.span(naive.str.truncate(detail, math.max(0, state.width - used - 1)), "muted")
      end
      return { line }
    end,
    ---@param action Naive.RequestAction
    on_activate = function(action) naive.requests.respond(item, action.id) end,
  }
end
