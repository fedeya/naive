local worker = naive --[[@as Naive.Worker]]
local private = require("naive.backends.private")
local session = require("naive.backends.session")

---@type table<string, Naive.ItemStatus>
local statuses = { inProgress = "running", completed = "completed", failed = "failed" }

---@param item Naive.CodexItem
---@param data table
---@return string?
local function output(item, data)
  if type(item.error) == "table" and type(item.error.message) == "string" then
    return private.hide(item.error.message)
  end
  local result = item.result
  if type(result) ~= "table" then return nil end
  local parts = {}
  if worker.json.is_array(result.content) then
    for _, block in ipairs(result.content) do
      if type(block) == "table" then
        if block.type == "text" and type(block.text) == "string" then
          parts[#parts + 1] = block.text
        elseif block.type == "image" then
          if not data.thumbnail and type(block.data) == "string" then
            data.thumbnail = worker.thumbnail { base64 = block.data }
          end
          parts[#parts + 1] = "[Image]"
        end
      end
    end
  end
  if #parts > 0 then return table.concat(parts, "\n") end
  if result.structuredContent ~= nil and result.structuredContent ~= worker.json.null then
    return worker.json.encode(result.structuredContent)
  end
end

---@param item Naive.CodexItem
---@return Naive.ItemSnapshot?
return function(item)
  if type(item.id) ~= "string" or not item.id:find("%S") then return nil end
  if type(item.server) ~= "string" or type(item.tool) ~= "string" then return nil end
  local status = statuses[item.status]
  if not status then return nil end
  local data = { server = item.server, tool = item.tool, input = item.arguments, duration_ms = item.durationMs }
  local snapshot = {
    id = item.id, kind = "tool", status = status, title = item.server .. " · " .. item.tool,
    text = output(item, data), data = data,
  }
  return item.server == "naive" and session(snapshot, item.arguments) or snapshot
end
