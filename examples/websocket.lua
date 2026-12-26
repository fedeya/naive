-- Run with: naive --config examples/websocket.lua
-- :echo <text> sends the text to a public echo server and shows what comes back.
local websocket = require("naive.websocket")
local socket

naive.commands.add("echo", function(text)
  if socket then return socket:send(text) end
  socket = websocket.connect("wss://echo.websocket.org/", {
    on_message = function(data) naive.notify("Echo · " .. data) end,
    on_close = function(_, reason)
      socket = nil
      if reason ~= "" then naive.notify("Echo closed · " .. reason) end
    end,
  })
  -- It waits until the server accepts.
  socket:send(text)
end, { desc = "Send text to an echo server <text>", args = true })
