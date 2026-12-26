local M = {}

local target = require("naive.link_target")

-- Rendering can happen outside an action. Resolve the working directory
-- when the user clicks or opens the picker.
local function resolve(link)
  if link:sub(1, 2) ~= "./" then return link end
  return naive.projects.current():gsub("/$", "") .. link:sub(2)
end

-- A click carries one string. Links never contain control characters.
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

-- Read source text so line wrapping never splits a target. Keep parentheses
-- inside URLs and use the destination even when a label looks like a link.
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

-- A user handler registered after the defaults gets first refusal.
---@alias Naive.LinkHandler fun(link: string, position: Naive.FilePosition): boolean?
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

local program
---@param link? string
function M.open(link)
  if not link then return end
  local position
  link, position = decode(link)
  -- A handler can wait for a program while a plugin changes the list.
  for _, handler in ipairs({ table.unpack(handlers) }) do
    if handler(link, position) then return end
  end
  return M.external(link)
end

function M.external(link)
  link = resolve(link)
  -- Programs of this desktop cannot open a file of another computer.
  if naive.host.remote and link:sub(1, 1) == "/" then
    return naive.notify("This file is on another computer · " .. link)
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
  naive.ui.select(links, {
    prompt = "Agent links", action = "open", placeholder = "Filter files and URLs…",
    format_item = label, preview = label,
  }, M.open)
end

return M
