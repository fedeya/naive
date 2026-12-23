-- Built-in alternatives to the full transcript.
local ui = require("naive.ui")

---@type Naive.TranscriptProjection
local function compact(turn)
  local blocks = { ui.item(turn.prompt) }
  local children, key = {}, ""
  local function flush()
    if #children > 1 then
      blocks[#blocks + 1] = ui.fold {
        key = key, summary = ("%d tool calls"):format(#children), children = children,
      }
    elseif #children == 1 then
      blocks[#blocks + 1] = children[1]
    end
    children = {}
  end
  for _, item in ipairs(turn.items) do
    if item.status == "completed" and (item.kind == "command" or item.kind == "tool") then
      if #children == 0 then key = "calls:" .. item.id end
      children[#children + 1] = ui.item(item)
    else
      flush()
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  flush()
  return blocks
end

---@type Naive.TranscriptProjection
local function minimal(turn)
  local blocks = { ui.item(turn.prompt) }
  for _, item in ipairs(turn.items) do
    if item.kind == "message" or item.kind == "prompt" or item.status ~= "completed" then
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  return blocks
end

return { compact = compact, minimal = minimal }
