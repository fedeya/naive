local t = require("test")
local websocket = require("naive.websocket")

local accepted = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nconnection: keep-alive, Upgrade\r\n"
  .. "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"

-- The test plays the server: it keeps what the client writes and answers by hand.
---@param url string
---@param opts? Naive.WebSocketOptions
local function connect(url, opts)
  local wire = { written = {}, events = {} }
  opts = opts or {}
  opts.on_open = opts.on_open or function(protocol) table.insert(wire.events, { "open", protocol }) end
  opts.on_message = opts.on_message or function(data, binary) table.insert(wire.events, { data, binary }) end
  opts.on_close = function(code, reason) table.insert(wire.events, { "close", code, reason }) end
  local real, random = naive.net.connect, naive.crypto.random
  -- The key of the example in RFC 6455, whose answer is known.
  naive.crypto.random = function(count) return ("the sample nonce"):sub(1, count) end
  naive.net.connect = function(address, handlers)
    wire.address, wire.handlers = address, handlers
    return {
      write = function(_, data) table.insert(wire.written, data) end,
      close = function() wire.closed = true end,
    }
  end
  naive.defer = function(ms, callback) wire.timer = { ms, callback } end
  local ok, socket = pcall(websocket.connect, url, opts)
  naive.net.connect, naive.crypto.random = real, random
  assert(ok, socket)
  wire.socket = socket
  function wire.accept(extra) wire.handlers.on_data(accepted .. (extra or "") .. "\r\n") end
  return wire
end

---@param opcode integer
---@param payload string
---@param more? boolean Another frame continues the message.
local function frame(opcode, payload, more)
  local size = #payload < 126 and string.char(#payload)
    or #payload < 65536 and "\126" .. (">I2"):pack(#payload)
    or "\127" .. (">I8"):pack(#payload)
  return string.char((more and 0 or 0x80) | opcode) .. size .. payload
end

-- Undo the mask of every frame that the client wrote after its request.
local function sent(wire)
  local frames, data, at = {}, table.concat(wire.written, "", 2), 1
  while at <= #data do
    local first, second = data:byte(at, at + 1)
    assert(first & 0x80 ~= 0 and second & 0x80 ~= 0, "a client sends whole, masked frames")
    local size, from = second & 0x7f, at + 2
    if size == 126 then size, from = (">I2"):unpack(data, from) end
    if size == 127 then size, from = (">I8"):unpack(data, from) end
    local key, bytes = data:sub(from, from + 3), {}
    for i = 1, size do bytes[i] = string.char(data:byte(from + 3 + i) ~ key:byte((i - 1) % 4 + 1)) end
    frames[#frames + 1] = { first & 0x0f, table.concat(bytes) }
    at = from + 4 + size
  end
  return frames
end

t.describe("WebSocket", function()
  t.it("asks for an upgrade and waits for the server to prove it understood", function()
    local wire = connect("wss://chat.example:8443/rooms?id=7", {
      headers = { Authorization = "Bearer token" }, protocols = { "chat", "superchat" }, timeout = 250, keep_alive = true,
    })
    t.eq({ host = "chat.example", port = 8443 }, wire.address)
    t.eq({ true, 250, true }, { wire.handlers.tls, wire.handlers.timeout, wire.handlers.keep_alive })
    local lines = {}
    for line in wire.written[1]:gmatch("([^\r\n]*)\r\n") do lines[#lines + 1] = line end
    table.sort(lines)
    t.eq({
      "", "Authorization: Bearer token", "Connection: Upgrade", "GET /rooms?id=7 HTTP/1.1", "Host: chat.example:8443",
      "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", "Sec-WebSocket-Protocol: chat, superchat",
      "Sec-WebSocket-Version: 13", "Upgrade: websocket",
    }, lines)
    wire.socket:send("early")
    t.eq(1, #wire.written)
    local answer = accepted .. "Sec-WebSocket-Protocol: chat\r\n\r\n" .. frame(1, "welcome")
    wire.handlers.on_data(answer:sub(1, 40))
    t.eq({}, wire.events)
    wire.handlers.on_data(answer:sub(41))
    t.eq({ { "open", "chat" }, { "welcome", false } }, wire.events)
    t.eq({ { 1, "early" } }, sent(wire))

    local plain = connect("ws://localhost")
    t.eq({ { host = "localhost", port = 80 }, false }, { plain.address, plain.handlers.tls })
    t.eq("GET / HTTP/1.1", plain.written[1]:match("^[^\r]+"))
    t.eq({ host = "::1", port = 443 }, connect("WSS://[::1]?x=1").address)
    for _, url in ipairs({ "https://example.com", "ws://user@example.com", "ws://example.com/a b", "ws://" }) do
      assert(not pcall(websocket.connect, url, {}), url)
    end
    assert(not pcall(websocket.connect, "ws://example.com", { headers = { A = "b\r\nC: d" } }))
  end)

  t.it("delivers whole messages however their bytes arrive", function()
    local wire = connect("ws://localhost")
    wire.accept()
    local long, huge = ("é"):rep(150), ("\0\255"):rep(35000)
    local stream = frame(1, "héllo") .. frame(1, long) .. frame(2, huge)
      .. frame(1, "one ", true) .. frame(9, "are you there") .. frame(0, "two ", true) .. frame(0, "three")
      .. frame(10, "") .. frame(2, "")
    -- One byte at a time first, then in pieces that cut frames anywhere.
    for at = 1, 400 do wire.handlers.on_data(stream:sub(at, at)) end
    for at = 401, #stream, 1500 do wire.handlers.on_data(stream:sub(at, at + 1499)) end
    t.eq({ { "open" }, { "héllo", false }, { long, false }, { huge, true }, { "one two three", false }, { "", true } }, wire.events)
    t.eq({ { 10, "are you there" } }, sent(wire))
  end)

  t.it("masks what it sends, at every size", function()
    local wire = connect("ws://localhost")
    wire.accept()
    local expected = {}
    for _, size in ipairs({ 0, 5, 125, 126, 1031, 70001 }) do
      local data = ("%d·"):format(size):rep(size):sub(1, size)
      wire.socket:send(data, { binary = size > 125 })
      expected[#expected + 1] = { size > 125 and 2 or 1, data }
    end
    wire.socket:ping("still here")
    expected[#expected + 1] = { 9, "still here" }
    t.eq(expected, sent(wire))
    -- The bytes on the wire differ from the message.
    assert(not wire.written[4]:find("125·125·", 1, true))
    assert(not pcall(wire.socket.send, wire.socket, 5) and not pcall(wire.socket.ping, wire.socket, ("x"):rep(126)))
  end)

  t.it("says goodbye from either side and reports the server's reason", function()
    local wire = connect("ws://localhost")
    wire.accept()
    wire.handlers.on_data(frame(8, (">I2"):pack(1001) .. "moving") .. frame(1, "too late"))
    t.eq({ { 8, (">I2"):pack(1001) } }, sent(wire))
    assert(wire.closed)
    wire.handlers.on_close()
    t.eq({ { "open" }, { "close", 1001, "moving" } }, wire.events)

    wire = connect("ws://localhost")
    wire.accept()
    wire.socket:close(4000, "done")
    wire.socket:send("ignored")
    t.eq({ { 8, (">I2"):pack(4000) .. "done" } }, sent(wire))
    assert(not wire.closed)
    t.eq(websocket.close_timeout, wire.timer[1])
    wire.handlers.on_data(frame(1, "still talking") .. frame(8, (">I2"):pack(4000)))
    assert(wire.closed and #sent(wire) == 1)
    wire.handlers.on_close()
    t.eq({ { "open" }, { "close", 4000, "" } }, wire.events)

    -- A server that never answers loses the connection.
    wire = connect("ws://localhost")
    wire.accept()
    wire.socket:close()
    wire.timer[2]()
    assert(wire.closed)
    wire.handlers.on_close()
    t.eq({ "close", 1006, "The connection closed" }, wire.events[2])
  end)

  t.it("stops when the server breaks the rules or the connection fails", function()
    local function closing(feed, opts)
      local wire = connect("ws://localhost", opts)
      feed(wire)
      assert(wire.closed, "expected the client to close")
      wire.handlers.on_close()
      local event = wire.events[#wire.events]
      return event[2], event[3], sent(wire)
    end
    local code, reason, frames = closing(function(wire) wire.handlers.on_data("HTTP/1.1 403 Forbidden\r\n\r\nno") end)
    t.eq({ 1006, "The server answered 403", {} }, { code, reason, frames })
    local wrong = accepted:gsub("s3pP", "XXXX")
    code, reason = closing(function(wire) wire.handlers.on_data(wrong .. "\r\n") end)
    t.eq({ 1006, "The server did not accept the WebSocket" }, { code, reason })
    code, reason = closing(function(wire) wire.accept("Sec-WebSocket-Protocol: other\r\n") end, { protocols = { "chat" } })
    t.eq({ 1006, "The server did not accept the WebSocket" }, { code, reason })
    code, reason = closing(function(wire) wire.handlers.on_data(("x"):rep(20000)) end)
    t.eq({ 1006, "The server answered something that is not HTTP" }, { code, reason })

    local broken = {
      { 1002, "\129\133abcdhello" }, -- Masked by a server.
      { 1002, "\193\1x" }, -- An extension that nobody offered.
      { 1002, frame(0, "rest") },
      { 1002, frame(1, "a", true) .. frame(1, "b") },
      { 1002, frame(9, ("x"):rep(126)) },
      { 1002, frame(3, "") },
      { 1007, frame(1, "\255\254") },
      { 1009, frame(2, ("x"):rep(100), true) .. frame(0, ("x"):rep(101)) },
      { 1009, "\130\127\255\255\255\255\255\255\255\255" },
    }
    websocket.max_message = 200
    for index, case in ipairs(broken) do
      code, reason, frames = closing(function(wire)
        wire.accept()
        wire.handlers.on_data(case[2] .. frame(1, "after"))
      end)
      t.eq({ case[1], { { 8, (">I2"):pack(case[1]) } } }, { code, frames }, "case " .. index)
      assert(#reason > 0)
    end

    local wire = connect("ws://localhost")
    wire.handlers.on_close("localhost:80 · Connection refused")
    t.eq({ { "close", 1006, "localhost:80 · Connection refused" } }, wire.events)
    wire = connect("ws://localhost")
    wire.socket:close()
    wire.handlers.on_close()
    t.eq({ { "close", 1006, "Closed before it opened" } }, wire.events)
  end)

  t.it("delivers each message once even if a handler of the plugin fails", function()
    local seen = {}
    local wire = connect("ws://localhost", {
      on_message = function(data)
        seen[#seen + 1] = data
        if data == "first, and long enough" then error("plugin bug") end
      end,
    })
    wire.accept()
    assert(not pcall(wire.handlers.on_data, frame(1, "first, and long enough") .. frame(1, "second") .. "\129"))
    wire.handlers.on_data("\5third")
    t.eq({ "first, and long enough", "second", "third" }, seen)
  end)
end)
