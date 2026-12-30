local M = {}

local target = require("naive.link_target")

local function resolve(link)
  if link:sub(1, 2) ~= "./" then return link end
  local current = naive.projects.current()
  return current and current:gsub("/$", "") .. link:sub(2) or link
end

local function encode(link, line, column)
  if not line then return link end
  return ("%s\n%d%s"):format(link, line, column and ":" .. column or "")
end

---@param value string
---@return string, Naive.FilePosition
local function decode(value)
  local link, line, column = value:match("^([^\n]*)\n(%d+):?(%d*)$")
  return link or value, { line = tonumber(line), column = tonumber(column) }
end

local function collect(text, add)
  local from = 1
  local function plain(chunk)
    for prefix, pos, word in chunk:gmatch("([`<]?)()([^%s%c<>\"'`|{}]+)") do
      if prefix == "" then
        local skip = #word:match("^[(*]*")
        pos = pos + skip
        word = word:sub(skip + 1):gsub("[.,;:!?*~]+$", "")
        if word:sub(-1) == ")" then
          local _, left = word:gsub("%(", "")
          local _, right = word:gsub("%)", "")
          if right > left then word = word:sub(1, -2) end
        end
      end
      if word ~= "/" and word:find("[/.]") then
        local first = from + pos - 1
        add(first, first + #word - 1, target(word, false, prefix == "`"))
      end
    end
  end

  for first, link, after in text:gmatch("()%[[^%[%]\r\n]*%](%b())()") do
    plain(text:sub(from, first - 1))
    local value = link:sub(2, -2):gsub('%s+"[^"]*"$', "")
    add(first, after - 1, target(value:match("^<(.*)>$") or value, true))
    from = after
  end
  plain(text:sub(from))
end

function M.actions(kind, text)
  local actions = {}
  if kind == "message" then
    collect(text, function(first, last, link, line, column)
      if link then
        actions[#actions + 1] = {
          first = first, last = last, value = encode(link, line, column), underline = true,
        }
      end
    end)
  end
  return actions
end

--- Windows can share what it finds, because it only reads its arguments. This
--- holds for this very function. One that wraps it can depend on the window.
---@private
M._shared = M.actions

---@alias Naive.LinkHandler fun(link: string, position: Naive.FilePosition, host?: string|false): boolean? Without a host the link belongs to the active session. False is the primary.
---@type Naive.LinkHandler[]
local handlers = {}
---@param handler Naive.LinkHandler
---@return fun() remove
function M.register(handler)
  assert(type(handler) == "function", "expected a link opener")
  table.insert(handlers, 1, handler)
  return function()
    for index, entry in ipairs(handlers) do
      if entry == handler then table.remove(handlers, index) break end
    end
  end
end

---@param host string
---@return boolean
local function connected(host)
  for _, entry in ipairs(naive.hosts.list()) do
    if entry.name == host then return true end
  end
  return false
end

local program
---Open a link where its file is. A file of a computer that disconnected stays closed.
---@param link? string
---@param opts? {host?: string|false} The computer that has the file. Defaults to that of the active session. False is the primary.
function M.open(link, opts)
  if not link then return end
  local position
  link, position = decode(link)
  local host = opts and opts.host
  if host == nil and naive.role == "client" then host = require("naive.projects").active_host() or false end
  if host and not link:find("^%a[%w+.-]*:") and not connected(host) then
    return naive.notify(host .. " is not connected · " .. link)
  end
  for _, handler in ipairs({ table.unpack(handlers) }) do
    if handler(link, position, host) then return end
  end
  return M.external(link, { host = host })
end

---Open a link with the default app of this computer. It never takes a path of
---another computer for one of its own.
---@param link string
---@param opts? {host?: string|false}
function M.external(link, opts)
  link = resolve(link)
  if link:sub(1, 1) == "/" and naive.role == "client" then
    local host = opts and opts.host
    if host == nil then host = require("naive.projects").active_host() end
    if naive.host.remote or host then
      return naive.notify("This file is on " .. (host or "another computer") .. " · " .. link)
    end
  end
  if not program then
    local platform = naive.system({ "uname", "-s" }, { cwd = "/" })
    if platform.error or platform.code ~= 0 then
      return naive.notify("Cannot open link · " .. (platform.error or "uname failed"))
    end
    program = platform.stdout:match("^Darwin") and "open" or "xdg-open"
  end
  local result = naive.system({ program, link }, { cwd = "/" })
  if result.error or result.code ~= 0 then
    naive.notify("Cannot open link · " .. (result.error or result.stderr:match("[^\r\n]+") or program))
  end
end

local function label(value) return (value:gsub("\n", ":")) end

---@param text string
---@param byte integer Zero-based byte offset within text.
---@return string?
local function find_at(text, byte)
  local found
  collect(text, function(first, last, link, line, column)
    if not found and link and byte >= first - 1 and byte < last then
      found = encode(link, line, column)
    end
  end)
  return found
end

---@param text? string
---@return string?
local function from_selection(text)
  local trimmed = text and text:match("^%s*(.-)%s*$")
  if not trimmed or trimmed == "" then return nil end
  if not trimmed:find("[%s%c]") then
    local direct, line, column = target(trimmed, false, true)
    if direct then return encode(direct, line, column) end
  end
  local found
  collect(trimmed, function(_, _, link, line, column)
    if not found and link then found = encode(link, line, column) end
  end)
  return found
end

---@param text string
---@param cursor integer One-based byte index.
---@param anchor? integer One-based byte index.
---@param shape? string
---@return string
local function draft_slice(text, cursor, anchor, shape)
  local lo, hi = math.min(cursor, anchor or cursor), math.max(cursor, anchor or cursor)
  if shape == "line" then
    local start = text:sub(1, lo - 1):match(".*\n()") or 1
    local stop = text:find("\n", hi, true)
    return text:sub(start, stop and stop - 1 or #text)
  end
  local stop = (utf8.offset(text, 2, hi) or (#text + 1)) - 1
  return text:sub(lo, stop)
end

---@param ctx? table
function M.open_at(ctx)
  local opts
  local resource = ctx and (ctx.window and ctx.window.resource or ctx.buffer and ctx.buffer.resource)
  local session_id = resource and resource.session
  if session_id then
    local session = naive.sessions.list({ id = session_id })[1]
    if session then opts = { host = session.host or false } end
  end
  if ctx and ctx.mode == "x" then
    local selected
    if ctx.reader then
      selected = ctx.reader:copy()
      if ctx.cursor then ctx.reader:move(ctx.cursor) end
    elseif ctx.scope == "draft" and type(ctx.text) == "string" and ctx.cursor then
      selected = draft_slice(ctx.text, ctx.cursor, ctx.anchor, ctx.shape)
    end
    local found = from_selection(selected)
    if found then
      M.open(found, opts)
      return
    end
    if ctx.reader and ctx.reader:open_link() then return end
    naive.notify("No link under cursor")
    return
  end
  if ctx and ctx.document and ctx.cursor then
    if ctx.reader and ctx.reader:open_link() then return end
    local action = ctx.document:link()
    if action then
      M.open(action, opts)
      return
    end
    local line = ctx.document:line()
    local found = line and find_at(line, ctx.cursor.byte)
    if found then
      M.open(found, opts)
      return
    end
    naive.notify("No link under cursor")
    return
  end
  if ctx and ctx.scope == "draft" and type(ctx.text) == "string" and ctx.cursor then
    local start = ctx.text:sub(1, ctx.cursor - 1):match(".*\n()") or 1
    local stop = ctx.text:find("\n", ctx.cursor, true)
    local line = ctx.text:sub(start, stop and stop - 1 or #ctx.text)
    local found = find_at(line, ctx.cursor - start)
    if found then
      M.open(found, opts)
      return
    end
  end
  naive.notify("No link under cursor")
end

function M.pick()
  local id = naive.windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  local turns, reason = naive.sessions.turns(id)
  if not turns then
    return naive.notify(reason and reason ~= "loading" and reason or "History loading · try again when ready")
  end

  local links, seen = {}, {}
  local function add(_, _, link, line, column)
    if not link then return end
    link = encode(resolve(link), line, column)
    if not seen[link] then
      links[#links + 1] = link
      seen[link] = true
    end
  end
  for i = #turns, 1, -1 do
    local items = turns[i].items
    for j = #items, 1, -1 do
      local item = items[j]
      if item.kind == "message" and item.text then collect(item.text, add) end
    end
  end
  if #links == 0 then return naive.notify("No links in agent replies") end
  local host = (naive.sessions.list({ id = id })[1] or {}).host or false
  naive.ui.select(links, {
    preset = "dropdown", prompt = "Agent links", action = "open", placeholder = "Filter files and URLs…",
    format_item = label, preview = label,
    to_location = function(link)
      return {
        label = label(link),
        uri = link,
        focus = function()
          M.open(link, { host = host })
          return true
        end,
      }
    end,
  }, function(link) M.open(link, { host = host }) end)
end

return M
