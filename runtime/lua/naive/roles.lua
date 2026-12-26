-- One init.lua configures the daemon, which owns sessions and agents, and each
-- client, which draws them. `naive.role` is "daemon", "client" or "combined"
-- when a single process does both. What a file registers for the other side does
-- nothing here. Asking the other side for something is an error.
local M = {}
local daemon, client = naive.role ~= "client", naive.role ~= "daemon"

---Run a function only where the workspace keeps sessions, agents and tools.
---@param fn fun(): ...
---@return ...
function M.on_daemon(fn)
  assert(type(fn) == "function", "expected a function")
  if daemon then
    return fn()
  end
end

---Run a function only where there is a screen and a keyboard.
---@param fn fun(): ...
---@return ...
function M.on_client(fn)
  assert(type(fn) == "function", "expected a function")
  if client then
    return fn()
  end
end

local function nothing() end

-- Stands for a registration of the other side. Some return a way to undo them.
local function ignored()
  return nothing
end

---@param name string
local function wrong(name)
  local where, wrapper = "a client", "on_client"
  if not daemon then
    where, wrapper = "the daemon", "on_daemon"
  end
  return function()
    error(
      ("%s is only available in %s (current role: %s); wrap in naive.%s(...)"):format(name, where, naive.role, wrapper),
      2
    )
  end
end

-- Reading a field works, so that init.lua can pass `naive.windows.zoom` to a
-- mapping that this side ignores. Calling it does not.
---@param name string
---@param registrations? table<string, function>
local function unavailable(name, registrations)
  local call = wrong(name)
  return setmetatable(registrations or {}, {
    __index = function()
      return call
    end,
    __call = call,
  })
end

---@param namespace table
---@param name string
---@param keys string[]
local function guard(namespace, name, keys)
  for _, key in ipairs(keys) do
    namespace[key] = wrong(name .. "." .. key)
  end
end

-- Each client shows what the daemon notifies.
local function forward_notices()
  local bridge, last = naive.bridge, 0
  function naive.notify(content, opts)
    last = last + 1
    local id, notice = last, {}
    function notice:update(text, options)
      naive.after_action(function()
        bridge.emit("naive.notify", { id = id, content = text, opts = options })
      end)
    end
    function notice:close()
      naive.after_action(function()
        bridge.emit("naive.notify", { id = id, close = true })
      end)
    end
    notice:update(content, opts)
    return notice
  end
end

local function without_client()
  naive.keymap.set, naive.keymap.del, naive.keymap.hint = nothing, nothing, nothing
  naive.commands.add = nothing
  naive.commands.open = wrong("naive.commands.open")
  naive.colorscheme = nothing

  local ui = naive.ui
  ui.root, ui.redraw, ui.float, ui.panel = nothing, nothing, ignored, nothing
  -- Theme values can name anything here, because nobody draws them.
  ui.highlight = setmetatable({}, {
    __index = function()
      return nothing
    end,
  })
  local input = ui.input
  local ask = wrong("naive.ui.input")
  function ui.input(spec)
    -- A table describes a field. Text asks the user.
    if type(spec) == "string" then
      return ask()
    end
    return input(spec)
  end
  guard(ui, "naive.ui", { "select", "prompt", "picker", "command_line", "close", "is_open", "cursor", "set_cursor" })

  naive.windows = unavailable("naive.windows", { on_open = nothing, on_close = nothing, on_reveal = nothing })
  naive.buffers = unavailable("naive.buffers")
  naive.tabs = unavailable("naive.tabs")
  naive.panels = unavailable("naive.panels")
  naive.clipboard = unavailable("naive.clipboard")
  naive.resources = unavailable("naive.resources", {
    register = ignored,
    _pack = naive.resources._pack,
    _unpack = naive.resources._unpack,
  })
  naive.terminals.on_toggle = nothing
  guard(naive.terminals, "naive.terminals", { "open", "title", "current" })
  -- Drafts and the focused session belong to each client.
  guard(naive.sessions, "naive.sessions", { "focus", "edit", "draft", "set_draft", "submit", "prefetch" })
  guard(naive.requests, "naive.requests", { "list", "approve", "decline" })
  naive.quit = wrong("naive.quit")
  forward_notices()
end

local function without_daemon()
  naive.tools.register, naive.tools.remove = nothing, nothing
  guard(naive.tools, "naive.tools", { "call", "describe", "wait" })
  naive.instructions.add, naive.instructions.remove, naive.instructions.clear = nothing, nothing, nothing
  -- A checkout runs programs next to the sessions.
  guard(naive.sessions, "naive.sessions", { "prepare", "place", "report", "fail" })
end

-- Modules that init.lua can also reach without `require`. A daemon loads the
-- transcript only if init.lua customizes it.
local modules = { transcript = true, defaults = true, checkouts = true, schedules = true }

---Adapt the API to the role, before any other bundled module or init.lua uses it.
function M.install()
  setmetatable(naive, {
    __index = function(_, key)
      if modules[key] then
        return require("naive." .. key)
      end
    end,
  })
  if not client then
    without_client()
  end
  if not daemon then
    without_daemon()
  end
end

---The host adds the registry of agents just before init.lua.
function M.install_backends()
  if daemon then
    return
  end
  local backends, list = naive.backends, naive.backends.list
  local named = {}
  -- Only the daemon starts them. Pickers still offer what init.lua adds.
  function backends.register(name)
    named[name] = true
  end
  backends.setup = nothing
  function backends.list()
    local names, seen = list(), {}
    for _, name in ipairs(names) do
      seen[name] = true
    end
    for name in pairs(named) do
      if not seen[name] then
        names[#names + 1] = name
      end
    end
    table.sort(names)
    return names
  end
end

return M
