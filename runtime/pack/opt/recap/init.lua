-- Summarize a conversation when you return
local M = {}

M.prompt =
  [[Write a one-line recap for someone returning to this coding session. Use the user's language. Say what they were trying to do, where the work stands and the next step if known. Be specific, plain text, preferably under 100 characters and never more than 400. Omit headings and greetings. Do not answer the conversation.]]

naive.on_client(function()
  local client = require("naive.recap.client")
  M.command, M.render = client.command, client.render
end)

return M
