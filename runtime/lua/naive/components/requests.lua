local ui = require("naive.ui")
local pickers = require("naive.pickers")
local questions = require("naive.ui.questions")
local checkouts = require("naive.checkouts")
local lists = require("naive.ui.rows")
local width = naive.str.width

local function link(text, style, callback)
  local span = ui.span(text, style)
  span.on_click = callback
  return span
end

local function shortcut(id)
  local action = ({ approve = naive.requests.approve, decline = naive.requests.decline })[id]
  return action and naive.keymap.hint(action)
end

local function display_keys(keys)
  local leader = naive.g.mapleader
  return keys and keys:gsub("^<leader>", function() return leader == " " and "Space " or leader end)
end

local function answers(item, page, room, keys, clipped)
  local choices = { ui.span("  ") }
  local hint_width = keys and width(keys) + 2 or 0
  local buttons, used, extra = {}, 0, 0
  for i, option in ipairs(page.options) do
    local label = " " .. option.label:gsub("%s+", " ") .. " "
    local key = page.approval and display_keys(shortcut(option.id))
    buttons[i] = { label = label, key = key }
    used = used + width(label) + (i > 1 and 1 or 0)
    if key then extra = extra + width(key) + 1 end
    if page.approval and option.detail then clipped = true end
  end
  if used == 0 or used > room or clipped then
    local label = used == 0 and " Write answer… " or " View options → "
    local open = naive.str.truncate(page.approval and " Review → " or label, room)
    choices[2] = link(open, "question.choice", function() questions.open(item) end)
    used = width(open)
  else
    local show_keys = used + extra + hint_width <= room
    for i, button in ipairs(buttons) do
      local function choose() questions.open(item, i) end
      if i > 1 then choices[#choices + 1] = ui.span(" ") end
      choices[#choices + 1] = link(button.label, "question.choice", choose)
      if button.key and show_keys then
        choices[#choices + 1] = link(button.key .. " ", "question.shortcut", choose)
      end
    end
    if show_keys then used = used + extra end
  end
  if keys and used + hint_width <= room then
    choices[#choices + 1] = ui.span(string.rep(" ", room - used - width(keys)))
    choices[#choices + 1] = link(keys, "question.hint", pickers.requests)
  end
  return choices
end

---@param ctx Naive.Context
---@return string? key The view that these strips belong to.
local function history(ctx)
  return ctx.window and ctx.window:key("naive.history")
end

---@param ctx Naive.Context
---@param item Naive.Request|Naive.CheckoutApproval
---@param hint? string
local function question(ctx, item, hint)
  local keys = display_keys(hint)
  local page, index, total = questions.current(ctx.session.id, item)
  local progress = total > 1 and ("%d/%d"):format(index, total)
  local inner = math.max(1, ctx.width - 6)
  if page.approval and width(page.title) + width("  Approval") <= inner then progress = "Approval" end
  local room = math.max(1, inner - (progress and width(progress) + 2 or 0))
  if #ctx.session.requests > 1 then
    keys = "+" .. (#ctx.session.requests - 1) .. (keys and "  " .. keys or "")
  end
  local title = page.approval and page.title or page.title:gsub("%s+", " ")
  local lines = questions.lines(page, title, room)
  if #lines == 0 then lines = { { ui.span(naive.str.truncate(title, room)) } } end
  local count = math.min(#lines, 2, math.max(1, ctx.height - 7))
  local rows = {}
  local function open() questions.open(item) end
  for i = 1, count do
    local line = lines[i]
    if i == count and count < #lines then
      local parts = {}
      for _, span in ipairs(line) do parts[#parts + 1] = span.text end
      line = { ui.span(naive.str.truncate(table.concat(parts):gsub(" +$", "") .. "…", room)) }
    end
    if i == 1 and progress then
      local used = 0
      for _, span in ipairs(line) do used = used + width(span.text) end
      local gap = math.max(0, inner - used - width(progress))
      line[#line + 1] = ui.span(string.rep(" ", gap))
      line[#line + 1] = ui.span(progress, page.approval and "warning" or "question.progress")
    end
    table.insert(line, 1, ui.span("  "))
    for _, span in ipairs(line) do span.on_click = open end
    rows[i] = line
  end
  if ctx.height > 7 then
    if ctx.height >= 18 then rows[#rows + 1] = {} end
    rows[#rows + 1] = answers(item, page, inner, keys, count < #lines)
  end
  if ctx.height >= 14 then
    table.insert(rows, 1, {})
    rows[#rows + 1] = {}
  end
  for _, row in ipairs(rows) do
    row.background = "question"
  end
  local view = history(ctx)
  return ui.row {
    ui.text({}, { width = 1, dim_with = view }),
    ui.text(rows, { dim_with = view }),
    ui.text({}, { width = 1, dim_with = view }),
    height = #rows + (ctx.height >= 16 and 1 or 0),
  }
end

local keys = {
  i = { naive.panels.insert, desc = "Write a prompt" },
  n = { function() naive.requests.decline() end, desc = "Decline request" },
}

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local requests = ctx.session and ctx.session.requests
  local item = checkouts.pending(ctx.session) or (requests and requests[1])
  if not item then return end
  local hint = naive.keymap.hint("requests") or naive.keymap.hint(pickers.requests)
  if questions.handles(item) and not item.responding then return question(ctx, item, hint) end
  local prefix = hint and ("  " .. hint .. " · ") or "  "
  if #requests > 1 then prefix = prefix .. "1/" .. #requests .. " · " end
  local title = item.title
  if item.description ~= "" then title = title .. " · " .. item.description end
  if item.responding then
    local status = (prefix .. "Responding · " .. title):gsub("%c", " ")
    return ui.text({ { ui.span(status) } }, { height = 1, dim_with = history(ctx) })
  end

  local height = math.min(1 + #item.actions, 4, math.max(1, ctx.height - 7))
  local rows, hints, columns = {}, {}, 2
  for i, action in ipairs(item.actions) do
    local key = shortcut(action.id)
    local size = key and width(key) + 3
    if size and size <= ctx.width - 8 then
      columns = math.max(columns, size)
      hints[action.id] = ui.span("  " .. key, "warning")
    end
    local label = action.label .. (height == 1 and " · " .. title or "")
    local detail = action.detail and "  " .. action.detail:gsub("%s+", " ") or ""
    rows[i] = {
      id = action.id, copy = action.label .. detail,
      text = { ui.span(label, "warning"), ui.span(detail, "muted") },
      on_activate = function() naive.requests.respond(item, action.id) end,
    }
  end
  local key = ("requests/%d/%d/%s"):format(ctx.session.id, item.turn, item.id)
  local view = lists.view(ctx.session.conversation, "requests", keys)
  local reader = ctx.window and ctx.window:key(key) or key
  local blank = ui.span("  ")
  local document = view:document(rows, {
    key = key, reader = reader, title = "Requests", cursorline = "picker.selected",
    gutters = { { side = "left", width = columns, render = function(pos) return hints[pos.item] or blank end } },
    on_hidden = function() view:clear() end,
  })
  if height == 1 then
    document.height = 1
    return document
  end
  return ui.column {
    height = height,
    ui.text(function()
      local state = ui.document_state(reader)
      local style = state and state.focused and "normal" or "text"
      return { { ui.span(prefix .. title, style, true), background = "panel" } }
    end, { height = 1, dim_with = reader }),
    document,
  }
end
