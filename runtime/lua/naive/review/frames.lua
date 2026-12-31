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

local edges = {
  top = { "╭", "╮" },
  reply = { "╭", "╮" },
  join = { "├", "┤" },
  body = { "│", "│" },
  bottom = { "╰", "╯" },
}

local function edge(row, pos)
  if not row.frame or pos.folded and row.edge == "top" then
    return
  end
  if pos.padding == "bottom" and pos.last and (not row.close_when_folded or pos.folded) then
    return "bottom"
  end
  return pos.first and row.edge or "body"
end

function M.gutters(rows, size)
  local function left(pos, width)
    local row = rows[pos.item]
    local kind = edge(row, pos)
    if not kind then
      return
    end
    local corner = edges[kind][1]
    if row.frame == "reply" and width > 1 then
      local marker = kind == "reply" and "↳" or " "
      return { span(marker .. (" "):rep(width - 2), "muted"), span(corner, "border") }
    end
    local fill = kind == "body" and (" "):rep(width - 1) or rule(width - 1)
    if kind == "top" and width > 2 then
      fill = rule(width - 2) .. " "
    end
    return span(corner .. fill, "border")
  end

  local function right(pos, width, columns)
    local row = rows[pos.item]
    local kind = edge(row, pos)
    if not kind then
      return
    end
    local solid = kind == "bottom" or (kind ~= "body" and columns > (row.used or 0))
    local fill = solid and rule(width - 1) or (" "):rep(width - 1)
    return span(fill .. edges[kind][2], "border")
  end

  return {
    { side = "left", width = size, render = left },
    { side = "right", width = size, render = right },
  }
end

function M.decorate(row, pos, width, size)
  local activity = row.line.activity
  local room = width - (row.used or 0)
  if activity and naive.str.width(activity) + 3 > room then
    activity = nil
  end
  local kind = edge(row, pos)
  if not kind then
    if activity then
      return { suffix = span((" "):rep(room - naive.str.width(activity) - 1) .. activity, "muted") }
    end
    return
  end
  if kind == "bottom" then
    return { suffix = span(rule(width), "border") }
  elseif kind ~= "body" then
    local tail = activity and (" " .. activity .. " ") or ""
    return { suffix = { span(" " .. rule(room - naive.str.width(tail) - 1), "border"), span(tail, "muted") } }
  elseif row.line.background then
    return { extend = size - 1 }
  end
end

return M
