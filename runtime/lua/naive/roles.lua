return function(lent)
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

local function forward_notices()
  local bridge, last = naive.bridge, 0
  local active = bridge.shared("naive.notify.active")
  function naive.notify(content, opts)
    last = last + 1
    local id, notice, closed = last, {}, false
    local function send(text, options, update)
      naive.after_action(function()
        if closed then return end
        local message = { id = id, content = text, opts = options, update = update }
        if options and (options.duration == 0 or (options.kind == "loading" and not options.duration)) then
          active.set(id, message)
        else
          if active.get(id) then
            active.set(id, nil)
            message.update = false
          end
          bridge.emit("naive.notify", message)
        end
      end)
    end
    function notice:update(text, options)
      send(text, options, true)
    end
    function notice:close()
      closed = true
      naive.after_action(function()
        if active.get(id) then active.set(id, nil) end
        bridge.emit("naive.notify", { id = id, close = true })
      end)
    end
    send(content, opts)
    return notice
  end
end

local function ignored_hook()
  return {
    add = ignored,
    has = function()
      return false
    end,
    run = function(_, event)
      return event
    end,
  }
end

local function ignored_stream()
  return {
    on = ignored,
    emit = nothing,
  }
end

local function without_client()
  naive.hosts = unavailable("naive.hosts")
  naive.keymap.set, naive.keymap.del, naive.keymap.hint = nothing, nothing, nothing
  naive.keymap.group = ignored
  naive.keymap.groups = function()
    return {}
  end
  naive.commands.add = ignored
  naive.commands.open = wrong("naive.commands.open")
  naive.commands.exec = wrong("naive.commands.exec")
  naive.slash.add = ignored
  naive.slash.remove = nothing
  naive.slash.submit = wrong("naive.slash.submit")
  naive.colorscheme = nothing
  naive.markdown.blocks = {}
  naive.markdown.register, naive.markdown.clear = nothing, nothing
  naive.markdown.on_change = ignored

  local ui = naive.ui
  ui.root, ui.redraw, ui.float = nothing, nothing, ignored
  ui.highlight = setmetatable({}, {
    __index = function()
      return nothing
    end,
  })
  local input = ui.input
  local ask = wrong("naive.ui.input")
  function ui.input(spec)
    if type(spec) == "string" then
      return ask()
    end
    return input(spec)
  end
  guard(ui, "naive.ui", { "select", "command_line", "close", "is_open", "cursor", "set_cursor", "pane_bounds", "draft_cursor" })

  naive.windows = unavailable("naive.windows", {
    before_split = ignored_hook(),
    open_group = ignored_hook(),
    close_group = ignored_hook(),
    opened = ignored_stream(),
    closed = ignored_stream(),
    on_reveal = nothing,
  })
  naive.buffers = unavailable("naive.buffers", {
    after_setup = ignored,
  })
  naive.display = unavailable("naive.display", { register = ignored, remove_context = nothing })
  naive.tabs = unavailable("naive.tabs")
  naive.panels = unavailable("naive.panels")
  naive.locations = unavailable("naive.locations", {
    jump = setmetatable({
      add = ignored,
      has = function()
        return false
      end,
      run = function(_, event)
        return event
      end,
    }, { __call = wrong("naive.locations.jump") }),
  })
  naive.statusline = unavailable("naive.statusline", {
    setup = nothing,
    register = nothing,
    add = nothing,
  })
  naive.clipboard = unavailable("naive.clipboard")
  naive.registers = unavailable("naive.registers")
  naive.resources = unavailable("naive.resources", {
    register = ignored,
  })
  naive.terminals.toggle = setmetatable(ignored_hook(), { __call = wrong("naive.terminals.toggle") })
  guard(naive.terminals, "naive.terminals", { "open", "close", "title", "text", "list", "current" })
  guard(naive.sessions, "naive.sessions", { "focus", "edit", "alternate", "draft", "set_draft", "submit", "prefetch" })
  guard(naive.requests, "naive.requests", { "list", "approve", "decline" })
  naive.quit = wrong("naive.quit")
  forward_notices()
end

local function without_daemon()
  guard(naive.bridge, "naive.bridge", { "focused" })
  naive.tools.register, naive.tools.remove = nothing, nothing
  guard(naive.tools, "naive.tools", { "call", "describe", "wait" })
  naive.instructions.add, naive.instructions.remove, naive.instructions.clear = nothing, nothing, nothing
  guard(naive.sessions, "naive.sessions", { "prepare", "place", "report", "fail", "incomplete", "backfill" })
end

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
  local ready = naive.state.atom({})
  naive.backends.options_ready = ready
  local changed = naive.stream.new({ name = "backends.options_changed" })
  naive.backends.options_changed = changed
  local signal = naive.stream.new({ name = "backends.signal" })
  naive.backends.signal = signal
  function M.options_received(backend)
    local before = ready:get()
    if not before[backend] then
      local next = {}
      for name in pairs(before) do next[name] = true end
      next[backend] = true
      ready:set(next)
    end
    changed:emit(backend)
  end
  function M.signal_received(backend, data)
    signal:emit({ backend = backend, data = data })
  end
  naive.slash._bind()
  if client then require("naive.defaults.arguments").install() end
  if daemon then
    return
  end
  local backends, list = naive.backends, naive.backends.list
  local named = {}
  function backends.register(name)
    named[name] = true
  end
  backends.setup = nothing
  function backends.list(host)
    if host then return lent.hosts.backends(host) end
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
end
