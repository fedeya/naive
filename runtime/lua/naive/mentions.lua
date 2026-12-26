local M = {}

function M.reference(title, target)
  local label = title:gsub("%c", " "):gsub("%[", "［"):gsub("%]", "］")
  return "@[" .. label .. "](" .. target .. ")"
end

-- Scan both kinds together so ranges stay in draft order.
local mention = "()@%[([^%[%]\r\n]+)%]%(([^()\r\n]+)%)()"

local function display(_, label, target)
  if target:match("^session:[%x%-]+$") or target:match("^model:[^%s:]+:%S+$") then
    return "@" .. label
  end
end

function M.summary(text)
  return (text:gsub(mention, display))
end

function M.conceal(text)
  if not text:find("@[", 1, true) then
    return {}
  end
  local ranges = {}
  for start, label, target, finish in text:gmatch(mention) do
    local value = display(start, label, target)
    if value then
      ranges[#ranges + 1] = { start = start - 1, finish = finish - 1, text = value }
    end
  end
  return ranges
end

return M
