-- Summarize a conversation when you return
local M = {}

M.prompt =
  [[Write a one-line recap for someone returning to this coding session. Use the user's language. Say what they were trying to do, where the work stands and the next step if known. Be specific, plain text, preferably under 100 characters and never more than 400. Omit headings and greetings. Do not answer the conversation.]]

naive.on_client(function()
  local client = require("naive.recap.client")
  M.command, M.render = client.command, client.render
end)

function M.is_enabled()
  local client = package.loaded["naive.recap.client"]
  local daemon = package.loaded["naive.recap.daemon"]
  if naive.role == "client" then
    return type(client) == "table" and client.is_enabled() == true
  end
  if naive.role == "daemon" then
    return type(daemon) == "table" and daemon.is_enabled() == true
  end
  return type(client) == "table"
    and client.is_enabled() == true
    and type(daemon) == "table"
    and daemon.is_enabled() == true
end

return M
