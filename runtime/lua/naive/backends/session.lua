-- A Naive tool can return the session it started or reached. Record it on the
-- item, so its row opens that session.
local worker = naive --[[@as Naive.Worker]]

local function str(value)
  return type(value) == "string" and value:find("%S") and value or nil
end

---@param item Naive.ItemSnapshot
---@param input unknown The arguments of the call.
---@return Naive.ItemSnapshot
return function(item, input)
  if item.status ~= "completed" or not item.text then return item end
  local ok, result = pcall(worker.json.decode, item.text)
  if not ok or type(result) ~= "table" then return item end
  local id = str(result.session_id)
  if not id or not id:match("^[%x%-]+$") then return item end
  input = type(input) == "table" and input or {}
  item.data = item.data or {}
  -- Only a tool that started a session names its agent.
  local agent = str(result.agent)
  local title = str(input.title) or str(input.task) or str(input.prompt)
  if title then title = title:sub(1, (utf8.offset(title, 161) or #title + 1) - 1):gsub("%s+", " ") end
  item.data.agent = { session = id, title = title, spawn = agent ~= nil }
  if agent then
    local model = str(result.model)
    item.kind = "agent"
    item.title = ("Agent   %s · %s"):format(title or id, agent .. (model and " " .. model or ""))
  end
  return item
end
