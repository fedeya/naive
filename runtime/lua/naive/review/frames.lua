local span = require("naive.ui").span
local M = {}

function M.group(rows)
  local frame, fence
  for i, row in ipairs(rows) do
    if row.edge then
      frame = row.edge == "reply" and "reply" or "comment"
    elseif not row.parent or row.reply then
      frame = nil
    end
    if frame then
      if row.fold then
        fence = row
      end
      row.frame = frame
      local next_row = rows[i + 1]
      if
        not next_row
        or not next_row.parent
        or next_row.edge == "reply"
        or next_row.reply
        or (row.full == false and next_row.full == true)
      then
        row.padding_bottom = 1
        if fence and row.parent == fence.fold and not fence.edge then
          fence.padding_bottom, fence.close_when_folded = 1, true
        end
      end
    end
  end
end

local function rule(n)
  return ("─"):rep(math.max(0, n))
end

function M.decorate(row, pos, width, margin)
  if margin == 0 then
    return
  end
  local activity = row.line.activity
  local room = width - (row.used or 0)
  if activity and naive.str.width(activity) + 3 > room then
    activity = nil
  end
  if not row.frame or pos.folded and row.edge == "top" then
    if activity then
      return { suffix = span((" "):rep(room - naive.str.width(activity) - 1) .. activity, "muted") }
    end
    return
  end
  local inset = row.frame == "reply" and margin > 1
  local bottom = pos.padding == "bottom" and (not row.close_when_folded or pos.folded)
  local edge = not bottom and pos.byte == 0 and row.edge
  local left, right = "│", "│"
  local style = { extend = row.line.background and (margin - 1) or nil }
  if bottom then
    left, right = "╰", "╯"
    style.suffix = span(rule(width), "border")
  elseif edge then
    left, right = edge == "join" and "├" or "╭", edge == "join" and "┤" or "╮"
    local tail = activity and (" " .. activity .. " ") or ""
    style.suffix = { span(" " .. rule(room - naive.str.width(tail) - 1), "border"), span(tail, "muted") }
  end
  local fill = (edge or bottom) and rule(margin - 1) or (" "):rep(margin - 1)
  if inset then
    local marker = edge and ("↳" .. (" "):rep(margin - 2)) or (" "):rep(margin - 1)
    style.left_margin = { span(marker, "muted"), span(left, "border") }
  else
    local lead = edge == "top" and margin > 2 and (rule(margin - 2) .. " ") or fill
    style.left_margin = span(left .. lead, "border")
  end
  local trail = edge and room <= 0 and (" "):rep(margin - 1) or fill
  style.right_margin = span(trail .. right, "border")
  return style
end

return M
