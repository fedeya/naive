-- A WebSocket client on top of naive.net.connect. It speaks RFC 6455 without
-- extensions, so a message arrives exactly as the server sent it.
local M = {}

-- A server cannot make the workspace hold more than this for one message.
M.max_message = 16 * 1024 * 1024
-- How long the server has to answer a close before the connection drops.
M.close_timeout = 5000

---@class Naive.WebSocketOptions
---@field on_open? fun(protocol?: string) The server accepted. Names the subprotocol that it chose.
---@field on_message? fun(data: string, binary: boolean) One whole message. Text is valid UTF-8.
---@field on_close? fun(code: integer, reason: string) Runs once. 1006 means that no close arrived, with why.
---@field headers? table<string, string> Sent with the request, such as Authorization.
---@field protocols? string[] Subprotocols to offer.
---@field timeout? integer Milliseconds to connect. Defaults to 10000.
---@field keep_alive? boolean Keep a detached workspace running while it is open.

---@class Naive.WebSocket
---@field url string
---@field send fun(self: Naive.WebSocket, data: string, opts?: {binary?: boolean}) Queue a message, even before it opens.
---@field ping fun(self: Naive.WebSocket, data?: string) Ask the server to answer, which keeps an idle connection open.
---@field close fun(self: Naive.WebSocket, code?: integer, reason?: string) Say goodbye and wait for the answer.

local alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"

---@param data string
---@return string
local function base64(data)
  local out = {}
  for at = 1, #data, 3 do
    local a, b, c = data:byte(at, at + 2)
    local bits = a << 16 | (b or 0) << 8 | (c or 0)
    local text = ""
    for shift = 18, 0, -6 do
      local index = (bits >> shift & 63) + 1
      text = text .. alphabet:sub(index, index)
    end
    out[#out + 1] = text:sub(1, c and 4 or b and 3 or 2) .. (c and "" or b and "=" or "==")
  end
  return table.concat(out)
end

---@param x integer
---@param count integer
local function rotate(x, count) return (x << count | x >> (32 - count)) & 0xffffffff end

-- The handshake proves that the server understood it with a SHA-1 of the key.
---@param message string
---@return string
local function sha1(message)
  local h0, h1, h2, h3, h4 = 0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0
  message = message .. "\128" .. ("\0"):rep((55 - #message) % 64) .. (">I8"):pack(#message * 8)
  local w = {}
  for chunk = 1, #message, 64 do
    for i = 0, 15 do w[i] = (">I4"):unpack(message, chunk + i * 4) end
    for i = 16, 79 do w[i] = rotate(w[i - 3] ~ w[i - 8] ~ w[i - 14] ~ w[i - 16], 1) end
    local a, b, c, d, e = h0, h1, h2, h3, h4
    for i = 0, 79 do
      local f, k
      if i < 20 then
        f, k = b & c | ~b & d, 0x5A827999
      elseif i < 40 then
        f, k = b ~ c ~ d, 0x6ED9EBA1
      elseif i < 60 then
        f, k = b & c | b & d | c & d, 0x8F1BBCDC
      else
        f, k = b ~ c ~ d, 0xCA62C1D6
      end
      a, b, c, d, e = (rotate(a, 5) + (f & 0xffffffff) + e + k + w[i]) & 0xffffffff, a, rotate(b, 30), c, d
    end
    h0, h1, h2 = (h0 + a) & 0xffffffff, (h1 + b) & 0xffffffff, (h2 + c) & 0xffffffff
    h3, h4 = (h3 + d) & 0xffffffff, (h4 + e) & 0xffffffff
  end
  return (">I4I4I4I4I4"):pack(h0, h1, h2, h3, h4)
end

---@param count integer
---@return string
local function random(count)
  local bytes = {}
  for i = 1, count do bytes[i] = math.random(0, 255) end
  return string.char(table.unpack(bytes))
end

-- A client hides its payload from proxies that would mistake it for HTTP.
-- Eight bytes at a time, because a message can be large.
---@param data string
---@param key string Four bytes.
---@return string
local function mask(data, key)
  local word = ("<i8"):unpack(key .. key)
  local out, whole = {}, #data - #data % 8
  for at = 1, whole, 1024 do
    local count = (math.min(at + 1023, whole) - at + 1) // 8
    local format = ("<i8"):rep(count)
    local words = { format:unpack(data, at) }
    for i = 1, count do words[i] = words[i] ~ word end
    out[#out + 1] = format:pack(table.unpack(words, 1, count))
  end
  for at = whole + 1, #data do
    out[#out + 1] = string.char(data:byte(at) ~ key:byte((at - 1) % 4 + 1))
  end
  return table.concat(out)
end

local TEXT, BINARY, CLOSE, PING, PONG = 1, 2, 8, 9, 10

---@param opcode integer
---@param payload string
---@return string
local function frame(opcode, payload)
  local size, head = #payload, nil
  if size < 126 then
    head = string.char(0x80 | opcode, 0x80 | size)
  elseif size < 65536 then
    head = string.char(0x80 | opcode, 0x80 | 126) .. (">I2"):pack(size)
  else
    head = string.char(0x80 | opcode, 0x80 | 127) .. (">I8"):pack(size)
  end
  local key = random(4)
  return head .. key .. mask(payload, key)
end

---@param url string
---@return boolean tls, string host, integer port, string authority, string path
local function parse(url)
  assert(type(url) == "string" and not url:find("[%s%c]"), "expected a ws:// or wss:// address")
  local scheme, authority, path = url:match("^([Ww][Ss][Ss]?)://([^/?#@]+)([^#]*)$")
  assert(scheme, "expected a ws:// or wss:// address")
  local tls = #scheme == 3
  local host, port = authority:match("^(.-):(%d+)$")
  host = (host or authority):gsub("^%[(.*)%]$", "%1")
  if path:sub(1, 1) ~= "/" then path = "/" .. path end
  return tls, host, port and tonumber(port) or (tls and 443 or 80), authority, path
end

---@param url string
---@param opts Naive.WebSocketOptions
---@return Naive.WebSocket
function M.connect(url, opts)
  assert(type(opts) == "table", "expected a table of options")
  local tls, host, port, authority, path = parse(url)
  local key = base64(random(16))
  local request = {
    "GET " .. path .. " HTTP/1.1", "Host: " .. authority, "Upgrade: websocket", "Connection: Upgrade",
    "Sec-WebSocket-Key: " .. key, "Sec-WebSocket-Version: 13",
  }
  if opts.protocols then request[#request + 1] = "Sec-WebSocket-Protocol: " .. table.concat(opts.protocols, ", ") end
  for name, value in pairs(opts.headers or {}) do
    assert(type(name) == "string" and type(value) == "string", "expected header names and values")
    assert(not (name .. value):find("[\r\n]") and not name:find("[:%s]"), "a header cannot hold a line break")
    request[#request + 1] = name .. ": " .. value
  end

  local socket
  local state = "connecting" ---@type "connecting"|"open"|"closing"|"closed"
  local outbox = {}
  -- A frame waits in chunks until all of it is here, so a large one is joined once.
  local chunks, skip, held, needed = {}, 0, 0, 1
  local parts, binary, size
  local result, failure

  -- Stop for a reason of this side. After the handshake, tell the server.
  ---@param code integer
  ---@param reason string
  local function fail(code, reason)
    if state == "open" then socket:write(frame(CLOSE, (">I2"):pack(code))) end
    state, failure = "closing", failure or reason
    result = result or (code ~= 1006 and { code, reason } or nil)
    socket:close()
  end

  ---@param head string
  local function accept(head)
    local headers = {}
    for name, value in head:gmatch("\r\n([^:\r\n]+):[ \t]*([^\r\n]*)") do
      headers[name:lower()] = value:gsub("%s+$", "")
    end
    local status = head:match("^HTTP/1%.1 (%d%d%d)")
    if status ~= "101" then return fail(1006, "The server answered " .. (status or "something that is not HTTP")) end
    local protocol, offered = headers["sec-websocket-protocol"], false
    for _, name in ipairs(opts.protocols or {}) do offered = offered or name == protocol end
    if (headers.upgrade or ""):lower() ~= "websocket"
        or not (headers.connection or ""):lower():find("upgrade", 1, true)
        or headers["sec-websocket-accept"] ~= base64(sha1(key .. "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"))
        or headers["sec-websocket-extensions"] or protocol and not offered then
      return fail(1006, "The server did not accept the WebSocket")
    end
    state = "open"
    for _, queued in ipairs(outbox) do socket:write(queued) end
    outbox = {}
    if opts.on_open then opts.on_open(protocol) end
  end

  ---@param fin boolean
  ---@param opcode integer
  ---@param payload string
  local function receive(fin, opcode, payload)
    if opcode >= 8 then
      if not fin or #payload > 125 or #payload == 1 then return fail(1002, "Bad control frame") end
      if opcode == PING then
        if state == "open" then socket:write(frame(PONG, payload)) end
      elseif opcode == CLOSE then
        local code = #payload > 0 and (">I2"):unpack(payload) or 1005
        result = result or { code, payload:sub(3) }
        -- Answer unless this side spoke first.
        if state == "open" then socket:write(frame(CLOSE, payload:sub(1, 2))) end
        state = "closing"
        socket:close()
      elseif opcode ~= PONG then
        return fail(1002, "Unknown frame")
      end
      return
    end
    if opcode == 0 then
      if not parts then return fail(1002, "Nothing to continue") end
    elseif opcode == TEXT or opcode == BINARY then
      if parts then return fail(1002, "Message interrupted") end
      parts, binary, size = {}, opcode == BINARY, 0
    else
      return fail(1002, "Unknown frame")
    end
    size = size + #payload
    if size > M.max_message then return fail(1009, "Message too large") end
    parts[#parts + 1] = payload
    if not fin then return end
    local data = table.concat(parts)
    parts = nil
    if not binary and not utf8.len(data) then return fail(1007, "Text is not UTF-8") end
    -- After this side said goodbye, the plugin expects nothing more.
    if state == "open" and opts.on_message then opts.on_message(data, binary) end
  end

  ---@param data string
  local function read(data)
    chunks[#chunks + 1] = data
    held = held + #data
    if held < needed then return end
    local buffer, pos = table.concat(chunks):sub(skip + 1), 1
    -- Record what is used up before a handler of the plugin runs, since it can fail.
    local function consume(to)
      pos = to
      chunks, skip, held, needed = { buffer }, to - 1, #buffer - to + 1, 1
    end
    consume(1)
    if state == "connecting" then
      local stop = buffer:find("\r\n\r\n", 1, true)
      if not stop then
        if held > 16384 then fail(1006, "The server answered something that is not HTTP") end
        return
      end
      consume(stop + 4)
      accept(buffer:sub(1, stop + 1))
    end
    while not failure and (state == "open" or state == "closing") do
      needed = 2
      if held < needed then return end
      local first, second = buffer:byte(pos, pos + 1)
      local length, at = second & 0x7f, pos + 2
      -- No extension was offered, and only a client masks.
      if first & 0x70 ~= 0 or second & 0x80 ~= 0 then return fail(1002, "Bad frame") end
      if length > 125 then
        needed = length == 126 and 4 or 10
        if held < needed then return end
        length, at = (length == 126 and ">I2" or ">I8"):unpack(buffer, pos + 2)
      end
      if length < 0 or length > M.max_message then return fail(1009, "Message too large") end
      needed = at - pos + length
      if held < needed then return end
      local payload = buffer:sub(at, at + length - 1)
      consume(at + length)
      receive(first & 0x80 ~= 0, first & 0x0f, payload)
    end
  end

  socket = naive.net.connect({ host = host, port = port }, {
    tls = tls, timeout = opts.timeout, keep_alive = opts.keep_alive,
    on_data = read,
    on_close = function(reason)
      state = "closed"
      if not opts.on_close then return end
      if result then return opts.on_close(result[1], result[2]) end
      opts.on_close(1006, failure or reason or "The connection closed")
    end,
  })
  socket:write(table.concat(request, "\r\n") .. "\r\n\r\n")

  local WebSocket = { url = url }
  ---@param data string
  ---@param send_opts? {binary?: boolean}
  function WebSocket.send(_, data, send_opts)
    assert(type(data) == "string", "expected a message")
    local queued = frame(send_opts and send_opts.binary and BINARY or TEXT, data)
    if state == "connecting" then outbox[#outbox + 1] = queued end
    if state == "open" then socket:write(queued) end
  end

  ---@param data? string
  function WebSocket.ping(_, data)
    assert(data == nil or type(data) == "string" and #data <= 125, "expected up to 125 bytes")
    if state == "open" then socket:write(frame(PING, data or "")) end
  end

  ---@param code? integer
  ---@param reason? string
  function WebSocket.close(_, code, reason)
    assert(reason == nil or type(reason) == "string" and #reason <= 123, "expected a reason of up to 123 bytes")
    if state == "connecting" then return fail(1006, "Closed before it opened") end
    if state ~= "open" then return end
    socket:write(frame(CLOSE, (">I2"):pack(code or 1000) .. (reason or "")))
    state = "closing"
    -- A server that never answers must not keep the connection.
    naive.defer(M.close_timeout, function()
      if state ~= "closed" then socket:close() end
    end)
  end

  return WebSocket
end

return M
