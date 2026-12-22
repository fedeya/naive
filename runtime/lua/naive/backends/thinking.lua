-- Some models send empty blocks or only a signature. Wait for visible text
-- before publishing an item, but measure from the start of the block.
local M = {}

---@class Naive.Thought
---@field started integer
---@field stopped? integer
---@field part? integer

---@return Naive.Thought
function M.start()
  return { started = os.time() }
end

---@param run Naive.Run
---@param id string
---@param thought Naive.Thought
---@param text string
---@param part? integer
function M.delta(run, id, thought, text, part)
  if type(text) ~= "string" or text == "" then return end
  part = part or 0
  if not thought.part then
    if not text:find("%S") then return end
    run:item({ id = id, kind = "thinking", title = "Thinking…", status = "running" })
  elseif part ~= thought.part then
    text = "\n\n" .. text
  end
  thought.part = part
  run:delta(id, text)
end

---@param id string
---@param text? string
---@param thought? Naive.Thought
---@param duration? number Milliseconds recorded by the backend.
---@return Naive.ItemSnapshot?
function M.complete(id, text, thought, duration)
  if type(text) ~= "string" or not text:find("%S") then
    if not (thought and thought.part) then return nil end
    text = nil -- Keep the streamed text.
  end
  if not duration and thought then duration = ((thought.stopped or os.time()) - thought.started) * 1000 end
  local title = "Thought"
  if duration and duration >= 1000 then title = title .. (" for %ds"):format(duration // 1000) end
  return { id = id, kind = "thinking", title = title, status = "completed", text = text }
end

-- Only the summary is intended for display. Ignore raw content and text deltas.
---@param item Naive.CodexItem
---@param thought? Naive.Thought
---@return Naive.ItemSnapshot?
function M.codex(item, thought)
  if type(item.id) ~= "string" or not item.id:find("%S") then return nil end
  local parts = {}
  for _, part in ipairs(type(item.summary) == "table" and item.summary or {}) do
    if type(part) == "string" and part:find("%S") then parts[#parts + 1] = part end
  end
  local duration
  if type(item.startedAtMs) == "number" and type(item.completedAtMs) == "number" then
    duration = item.completedAtMs - item.startedAtMs
  end
  return M.complete(item.id, table.concat(parts, "\n\n"), thought, duration)
end

return M
