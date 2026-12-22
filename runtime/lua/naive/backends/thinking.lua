-- Codex reports reasoning activity even when the model supplies no summary.
-- For Claude, wait for visible text so signature-only blocks stay hidden.
local M = {}

---@class Naive.Thought
---@field started integer
---@field stopped? integer
---@field part? integer

---@param run Naive.Run
---@param id string
local function publish(run, id)
  run:item({ id = id, kind = "thinking", title = "Thinking…", status = "running" })
end

---@param run? Naive.Run
---@param id? string
---@return Naive.Thought
function M.start(run, id)
  local started = os.time()
  if run and id then
    publish(run, id)
    return { started = started, part = 0 }
  end
  return { started = started }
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
    publish(run, id)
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
---@return Naive.ItemSnapshot
local function completed(id, text, thought, duration)
  -- An absent final body preserves any text already streamed.
  if type(text) ~= "string" or not text:find("%S") then text = nil end
  if not duration and thought then duration = ((thought.stopped or os.time()) - thought.started) * 1000 end
  local title = "Thought"
  if duration and duration >= 0 then
    title = duration < 1000 and "Thought for <1s" or ("Thought for %ds"):format(duration // 1000)
  end
  return { id = id, kind = "thinking", title = title, status = "completed", text = text }
end

---@param id string
---@param text? string
---@param thought? Naive.Thought
---@return Naive.ItemSnapshot?
function M.claude(id, text, thought)
  if not (thought and thought.part) and not (type(text) == "string" and text:find("%S")) then return nil end
  return completed(id, text, thought)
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
  return completed(item.id, table.concat(parts, "\n\n"), thought, duration)
end

return M
