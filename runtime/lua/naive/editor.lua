local M = {}

---@class Naive.FilePosition
---@field line? integer One-based.
---@field column? integer One-based.

local function set(names)
  local result = {}
  for name in names:gmatch("%S+") do result[name] = true end
  return result
end

local function environment(name)
  local value = os.getenv(name)
  return value and value:find("%S") and value or nil
end

---@type string?
M.command = environment("VISUAL") or environment("EDITOR")

---@type table<string, fun(path: string, line: integer, column?: integer): string[]>
M.arguments = {}
for name in pairs(set("vi vim nano emacs emacsclient kak micro")) do
  M.arguments[name] = function(path, line) return { "+" .. line, path } end
end
for name in pairs(set("hx helix zed subl")) do
  M.arguments[name] = function(path, line, column)
    return { path .. ":" .. line .. (column and ":" .. column or "") }
  end
end
for name in pairs(set("code codium cursor")) do
  M.arguments[name] = function(path, line, column)
    return { "-g", path .. ":" .. line .. (column and ":" .. column or "") }
  end
end

local rendered = set("htm html pdf rtf svg")

---@param path string
---@param position Naive.FilePosition
---@param text boolean
---@return boolean
function M.accepts(path, position, text)
  local extension = (path:match("%.([^./]+)$") or ""):lower()
  return text and (position.line ~= nil or not rendered[extension])
end

---@param command string
---@return string
local function program(command)
  return command:match("%S+"):match("[^/]+$") or command
end

---@param command string
---@param args string[]
---@return string[]
local function launch(command, args)
  if command:find("^[%w_./+-]+$") then return { command, table.unpack(args) } end
  return { "sh", "-c", command .. ' "$@"', program(command), table.unpack(args) }
end

local directory = environment("XDG_RUNTIME_DIR") or environment("TMPDIR") or "/tmp"
if #directory > 60 then directory = "/tmp" end
local prefix = ("/naive-nvim-%x-%x-"):format(os.time(), math.random(0, 0xffffff))
local count = 0
local sockets = {}

local function active_host()
  if naive.role ~= "client" then return end
  local session = naive.sessions.list({ active = true })[1]
  return session and session.host
end

local function cache(host)
  local key = host or false
  sockets[key] = sockets[key] or {}
  return sockets[key]
end

---@param cwd string
---@param host? string
---@return string
local function normalize(cwd, host)
  local home = not host and environment("HOME")
  if home and (cwd == "~" or cwd:sub(1, 2) == "~/") then cwd = home .. cwd:sub(2) end
  return #cwd > 1 and cwd:gsub("/+$", "") or cwd
end

---@param term Naive.Terminal
---@param socket string
---@return boolean
local function listens(term, socket)
  for _, argument in ipairs(term.command) do
    if argument == socket then return true end
  end
  return false
end

---@param cwd string
---@param host? string
---@return Naive.Terminal?
local function running(cwd, host)
  local socket = cache(host)[normalize(cwd, host)]
  if not socket then return end
  for _, term in ipairs(naive.terminals.list()) do
    if term.host == host and listens(term, socket) then return term end
  end
end

---@param command string
---@param cwd string
---@param args string[]
---@param split? Naive.Split
---@param host? string
local function start(command, cwd, args, split, host)
  count = count + 1
  local socket = (host and "/tmp" or directory:gsub("/+$", "")) .. prefix .. count
  naive.after_action(function() cache(host)[normalize(cwd, host)] = socket end)
  naive.terminals.open({
    host = host or false, cwd = cwd, split = split, command = launch(command, { "--listen", socket, table.unpack(args) }),
  })
end

---@param cwd? string Defaults to the current project.
---@param split? Naive.Split Without one, reveal its window or open a tab.
function M.project(cwd, split)
  cwd = cwd or naive.projects.current()
  local host = active_host()
  local term = cwd and running(cwd, host)
  if term then return naive.terminals.open({ resource = term.resource, split = split }) end
  if not cwd then return naive.terminals.open({ command = { "nvim", "." }, split = split }) end
  start("nvim", cwd, { "." }, split, host)
end

---@param term Naive.Terminal
---@return boolean Whether links and M.project share this Neovim.
function M.shared(term)
  for _, socket in pairs(cache(term.host)) do
    if listens(term, socket) then return true end
  end
  return false
end

---@param position Naive.FilePosition
---@return string
local function jump(position)
  return ("call cursor(%d, %d) | normal! zvzz"):format(position.line, position.column or 1)
end

---The project of the active session, or the directory of a file on another computer.
---@param path string
---@param host? string
---@return string
local function workdir(path, host)
  return active_host() == host and naive.projects.current() or path:match("^(.+)/") or "/"
end

---@param command string
---@param path string
---@param position Naive.FilePosition
---@param host? string
local function neovim(command, path, position, host)
  local cwd = workdir(path, host)
  local term = running(cwd, host)
  if not term then
    local args = { path }
    if position.line then table.insert(args, 1, "+" .. jump(position)) end
    return start(command, cwd, args, "right", host)
  end
  naive.terminals.open({ resource = term.resource, split = "right" })
  local steps = { "'stopinsert'", ("'drop ' . fnameescape('%s')"):format((path:gsub("'", "''"))) }
  if position.line then steps[3] = "'" .. jump(position) .. "'" end
  local result = naive.host.system({
    command:match("%S+"), "--server", cache(host)[normalize(cwd, host)],
    "--remote-expr", "execute([" .. table.concat(steps, ", ") .. "])",
  }, { host = host, cwd = "/", timeout = 3000 })
  if result.error or result.code ~= 0 then
    naive.notify("Neovim did not open " .. path:match("[^/]*$") .. " · "
      .. (result.error or result.stderr:match("E%d+:[^\r\n]*") or "no answer"))
  end
end

local installed = {}
---@param name string
---@param host? string
---@return boolean
local function has(name, host)
  if not name:find("^[%w_./+-]+$") then return false end
  local key = (host or "") .. "\0" .. name
  if installed[key] == nil then
    local result = naive.host.system({ "sh", "-c", "command -v " .. name }, { cwd = "/", host = host })
    if result.error then return false end
    installed[key] = result.code == 0
  end
  return installed[key]
end

---The editor of this computer may be missing on a mounted one.
---@param host? string
---@return string?
local function editor(host)
  if M.command and (not host or has(M.command:match("%S+"), host)) then return M.command end
  return has("nvim", host) and "nvim" or nil
end

---@param path string
---@param position? Naive.FilePosition
---@param on? string|false The computer that has the file. Defaults to that of the active session. False is the primary.
---@return boolean
function M.open(path, position, on)
  position = position or {}
  local focused = active_host()
  local host = focused
  if on ~= nil then host = on or nil end
  local command = editor(host)
  if active_host() ~= focused then return true end
  if not command then return false end
  local name = program(command)
  if name == "nvim" then
    neovim(command, path, position, host)
    return true
  end
  local arguments = position.line and M.arguments[name]
  naive.terminals.open({
    host = host or false, cwd = workdir(path, host), split = "right",
    command = launch(command, arguments and arguments(path, position.line, position.column) or { path }),
  })
  return true
end

local inspect = [[
  test -e "$1" || exit 3
  test -f "$1" || exit 4
  head -c 8192 "$1"
]]

---@param link string
---@param position Naive.FilePosition
---@param on? string|false
---@return boolean? Whether the link was handled.
function M.open_link(link, position, on)
  local path = link
  if link:sub(1, 2) == "./" then
    local cwd = naive.projects.current()
    if not cwd then return end
    path = cwd:gsub("/$", "") .. link:sub(2)
  elseif link:sub(1, 1) ~= "/" then
    return
  end
  local focused = active_host()
  local host = focused
  if on ~= nil then host = on or nil end
  local file = naive.host.system({ "sh", "-c", inspect, "sh", path }, { host = host, cwd = "/", binary = true, timeout = 3000 })
  if focused ~= active_host() then return true end
  if file.code == 3 then
    naive.notify("File not found · " .. link:gsub("^%./", ""))
    return true
  end
  if file.error or file.code ~= 0 or naive.host.remote then return end
  local text = not file.stdout:find("\0", 1, true)
  return M.accepts(path, position, text) and M.open(path, position, host or false)
end

return M
