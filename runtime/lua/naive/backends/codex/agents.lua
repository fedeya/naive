-- Both app-server representations can occur in a single transcript.
local states = {
  running = "running", pendingInit = "running", started = "running", interacted = "running",
  completed = "completed", interrupted = "interrupted", errored = "failed",
  shutdown = "interrupted", notFound = "failed",
}

local function str(value)
  return type(value) == "string" and value:find("%S") and value or nil
end

return function(item, emit, known)
  local activity = item.type == "subAgentActivity"
  local spawn = item.tool == "spawnAgent"
  local ids = activity and { item.agentThreadId } or item.receiverThreadIds
  if type(ids) ~= "table" then return end
  for _, id in ipairs(ids) do
    if str(id) and id ~= item.senderThreadId then
      local state = type(item.agentsStates) == "table" and item.agentsStates[id]
      local status = states[item.kind] or (type(state) == "table" and states[state.status])
      local prompt = spawn and str(item.prompt)
      local previous = known[id]
      local title = prompt or previous and previous.title or str(item.agentPath)
      if title then title = title:sub(1, (utf8.offset(title, 161) or #title + 1) - 1) end
      local agent = { provider = "codex", id = id, title = title,
        spawn = spawn or activity or previous and previous.spawn or false, status = status or "running" }
      known[id] = agent
      if status or spawn then
        emit({
          id = "agent:" .. id, kind = "agent", status = status or "running",
          title = "Agent   " .. (title or id):gsub("%s+", " "),
          text = type(state) == "table" and str(state.message) or nil,
          data = { agent = agent },
        })
      end
    end
  end
end
