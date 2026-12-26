-- Rows that the session lists share.
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local organize = require("naive.sessions")

local M = {}

---@param state Naive.RowState
function M.background(state)
  return state.selected and "sidebar.selected" or state.active and "sidebar.current" or nil
end

---@param spans Naive.Span[]
local function cells(spans)
  local total = 0
  for _, span in ipairs(spans) do total = total + naive.str.width(span.text) end
  return total
end

---Put `right` against the edge and give the text what is left. A short row
---drops the last spans on the right first.
---@param left Naive.Span[]
---@param text Naive.Span
---@param right Naive.Span[]
---@param width integer
---@return Naive.Line
function M.line(left, text, right, width)
  local room = width - cells(left) - 1
  local right_width = #right > 0 and cells(right) or 0
  while #right > 0 and room - right_width - 1 < 8 do
    right_width = right_width - naive.str.width(right[#right].text)
    right[#right] = nil
  end
  if #right > 0 then room = room - right_width - 1 end
  text.text = naive.str.truncate(text.text, math.max(1, room))
  local spans = left
  spans[#spans + 1] = text
  if #right > 0 then
    spans[#spans + 1] = ui.span(string.rep(" ", room - naive.str.width(text.text) + 1))
    for _, span in ipairs(right) do spans[#spans + 1] = span end
  end
  return spans
end

---A heading that folds the rows below it.
---@param target Naive.SessionSection|Naive.ProjectGroup
---@param label Naive.Span
---@param count integer
---@param state Naive.RowState
---@param opts? {indent?: string, right?: Naive.Span[]}
---@return Naive.ListRows
function M.heading(target, label, count, state, opts)
  opts = opts or {}
  local style = state.selected and "accent" or "muted"
  local folded = organize.folded(target)
  local right = folded and opts.right or {}
  local left = { ui.span((opts.indent or "") .. (folded and "▸ " or "▾ "), style), label }
  return {
    background = M.background(state),
    M.line(left, ui.span("  " .. count, style), right, state.width),
  }
end

-- What plugins add to a row. Their details come first, because a short row
-- drops the last ones.
---@param session Naive.Session
---@param sessions Naive.Session[]
---@param left Naive.Span[]
---@param right Naive.Span[]
---@return Naive.Span[] right
local function decorate(session, sessions, left, right)
  if not next(organize.decorators) then return right end
  local names, details = {}, {}
  for name in pairs(organize.decorators) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    local extra = organize.decorators[name](session, sessions)
    if extra and extra.mark then table.move({ extra.mark, ui.span(" ") }, 1, 2, #left + 1, left) end
    if extra and extra.detail then
      details[#details + 1] = ui.span((#details > 0 and "  " or "") .. extra.detail, "sidebar.detail")
    end
  end
  if #details == 0 then return right end
  if #right > 0 then details[#details] = ui.span(details[#details].text .. "  ", "sidebar.detail") end
  return table.move(right, 1, #right, #details + 1, details)
end

---@param session Naive.Session
---@param state Naive.RowState
---@param opts? {indent?: string, right?: Naive.Span[], sessions?: Naive.Session[]} Pass every session to add what plugins show.
---@return Naive.ListRows
function M.session(session, state, opts)
  opts = opts or {}
  local settled = session.stage == "settled"
  local icon = conversation.icon(session)
  local nesting = session.parent and string.rep("  ", math.min(3, session.depth or 0)) .. "↳ " or ""
  local left = {
    ui.span(state.selected and "▸ " or session.active and "› " or "  ", "accent"),
    ui.span((opts.indent or "") .. nesting, "muted"),
    settled and ui.span(icon.text, "muted") or icon, ui.span(" "),
  }
  local right = opts.right or {}
  if opts.sessions then right = decorate(session, opts.sessions, left, right) end
  return {
    background = M.background(state),
    M.line(left, ui.span(conversation.title(session),
      session.active and "sidebar.active" or settled and "muted" or "text"), right, state.width),
  }
end

return M
