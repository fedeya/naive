-- Share conversations and tasks with agents
local M = {}
M.mirror = naive.bridge.shared("message_board.state")

function M.find(data, id)
  if not id then
    return
  end
  local thread = data.threads[id]
  if thread and thread.id == id then
    return thread
  end
  for _, item in ipairs(data.threads) do
    if item.id == id then
      return item
    end
  end
end

function M.handle(name)
  return "@" .. name:lower():gsub("[^%w]", "")
end

function M.rooms(data, root)
  local channel = data.channels[root]
  return channel and channel.rooms or {}
end

function M.room(data, root, name)
  return M.rooms(data, root)[name] or {}
end

function M.transcript(thread, through)
  local lines = {}
  for i, message in ipairs(thread.messages) do
    if through and i > through then
      break
    end
    if not message.event then
      lines[#lines + 1] = message.by .. "\n> " .. message.text:gsub("\n", "\n> ")
    end
  end
  return table.concat(lines, "\n\n")
end

return M
