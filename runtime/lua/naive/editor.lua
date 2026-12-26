-- Open files in the user's editor, in a terminal next to the conversation.
-- Each directory keeps one Neovim. Later files open there as buffers, so its
-- splits, undo history and unsaved changes survive.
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

-- Shell words, as in Git. Without a value, Neovim is used if it is installed.
---@type string?
M.command = environment("VISUAL") or environment("EDITOR")

-- How to start each editor at a position. Others just receive the path.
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

-- Replace it to choose which links open in the editor. `text` is false for
-- binary files. A page or a drawing is worth seeing unless the agent cites a line.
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
-- Unix sockets have a limit of about 100 bytes.
if #directory > 60 then directory = "/tmp" end
-- Other workspaces can edit the same directory at the same time.
local prefix = ("%s/naive-nvim-%x-%x-"):format(directory:gsub("/+$", ""), os.time(), math.random(0, 0xffffff))
local count = 0
---@type table<string, string>
local sockets = {}

---@param cwd string
---@return string
local function normalize(cwd)
  local home = environment("HOME")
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
---@return Naive.Terminal?
local function running(cwd)
  local socket = sockets[normalize(cwd)]
  if not socket then return end
  for _, term in ipairs(naive.terminals.list()) do
    if listens(term, socket) then return term end
  end
end

---@param command string
---@param cwd string
---@param args string[]
---@param split? Naive.Split
local function start(command, cwd, args, split)
  -- A program that crashed can leave its socket behind.
  count = count + 1
  local socket = prefix .. count
  naive.after_action(function() sockets[normalize(cwd)] = socket end)
  naive.terminals.open({
    cwd = cwd, split = split, command = launch(command, { "--listen", socket, table.unpack(args) }),
  })
end

-- Show the Neovim of a directory, or start one there.
---@param cwd? string Defaults to the current project.
---@param split? Naive.Split Without one, reveal its window or open a tab.
function M.project(cwd, split)
  cwd = cwd or naive.projects.current()
  local term = cwd and running(cwd)
  if term then return naive.terminals.open({ resource = term.resource, split = split }) end
  -- Home has no directory to share an editor in.
  if not cwd then return naive.terminals.open({ command = { "nvim", "." }, split = split }) end
  start("nvim", cwd, { "." }, split)
end

---@param term Naive.Terminal
---@return boolean Whether links and M.project share this Neovim.
function M.shared(term)
  -- The host resolves symbolic links in term.cwd, so compare the sockets.
  for _, socket in pairs(sockets) do
    if listens(term, socket) then return true end
  end
  return false
end

---@param position Naive.FilePosition
---@return string
local function jump(position)
  return ("call cursor(%d, %d) | normal! zvzz"):format(position.line, position.column or 1)
end

---@param command string
---@param path string
---@param position Naive.FilePosition
local function neovim(command, path, position)
  local cwd = naive.projects.current() or path:match("^(.*)/") or "/"
  local term = running(cwd)
  if not term then
    local args = { path }
    if position.line then table.insert(args, 1, "+" .. jump(position)) end
    return start(command, cwd, args, "right")
  end
  -- Show it first, because Neovim could be waiting for an answer.
  naive.terminals.open({ resource = term.resource, split = "right" })
  local steps = { "'stopinsert'", ("'drop ' . fnameescape('%s')"):format((path:gsub("'", "''"))) }
  if position.line then steps[3] = "'" .. jump(position) .. "'" end
  local result = naive.system({
    command:match("%S+"), "--server", sockets[normalize(cwd)],
    "--remote-expr", "execute([" .. table.concat(steps, ", ") .. "])",
  }, { cwd = "/", timeout = 3000 })
  if result.error or result.code ~= 0 then
    naive.notify("Neovim did not open " .. path:match("[^/]*$") .. " · "
      .. (result.error or result.stderr:match("E%d+:[^\r\n]*") or "no answer"))
  end
end

local installed
local function editor()
  if M.command then return M.command end
  if installed == nil then
    installed = naive.system({ "sh", "-c", "command -v nvim" }, { cwd = "/" }).code == 0
  end
  return installed and "nvim" or nil
end

-- Open an absolute path. Returns false when no editor is available.
---@param path string
---@param position? Naive.FilePosition
---@return boolean
function M.open(path, position)
  position = position or {}
  local command = editor()
  if not command then return false end
  local name = program(command)
  if name == "nvim" then
    neovim(command, path, position)
    return true
  end
  local arguments = position.line and M.arguments[name]
  naive.terminals.open({
    split = "right",
    command = launch(command, arguments and arguments(path, position.line, position.column) or { path }),
  })
  return true
end

-- Never open the file here. A pipe or a slow disk would block the workspace.
local inspect = [[
  test -e "$1" || exit 3
  test -f "$1" || exit 4
  head -c 8192 "$1"
]]

---@param link string
---@param position Naive.FilePosition
---@return boolean? Whether the link was handled.
function M.open_link(link, position)
  local path = link
  if link:sub(1, 2) == "./" then
    local cwd = naive.projects.current()
    if not cwd then return end
    path = cwd:gsub("/$", "") .. link:sub(2)
  elseif link:sub(1, 1) ~= "/" then
    return
  end
  local file = naive.host.system({ "sh", "-c", inspect, "sh", path }, { cwd = "/", binary = true, timeout = 3000 })
  if file.code == 3 then
    naive.notify("File not found · " .. link:gsub("^%./", ""))
    return true
  end
  if file.error or file.code ~= 0 then return end
  local text = not file.stdout:find("\0", 1, true)
  return M.accepts(path, position, text) and M.open(path, position)
end

return M
