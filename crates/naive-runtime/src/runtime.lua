---@class Naive.Lent
---@field split_size? fun(key:string): number?, string?
---@field outside_render fun(name: string)
---@field load fun(publish: function, key: string|integer, value: any)
---@field optional table<string, Naive.PluginSource>
---@field file_index fun(path: string): fun(query: string, limit: integer): function
---@field worker fun(done: function): userdata, fun()
---@field pending fun(): Naive.Pending?
---@field hints table<Naive.Mapping, string>
---@field startup? {scopes: table, tools: table, instructions: table, instructions_cleared?: boolean, user_counts?: table}
---@field append fun(list: table, entry: table)
---@field resolve_keys fun(edits: Naive.KeyEdit[])
---@field session? integer
---@field interruptible? fun(id: integer): integer?
---@field title? fun(resource: Naive.TerminalResource): string?
---@field terminal_text? fun(resource: Naive.TerminalResource, lines?: integer): string?
---@field terminal_id? fun(resource: Naive.TerminalResource): integer?
---@field passive function[]
---@field options? fun(backend?: string, overrides?: table<string,string>, session?: integer): Naive.SessionOption[]
---@field option_snapshot fun(template: Naive.SessionOption[]): table
---@field sessions? fun(writable: boolean, link_prefix?: string, id?: integer, active: boolean, uuid?: string): Naive.Session[]
---@field turns? fun(id: integer, last: integer, items: integer, output: boolean, through: integer): Naive.Turn[]?, string?
---@field draft? fun(id: integer): string
---@field revision? fun(id: integer): integer
---@type Naive.Lent
local lent = ...
local outside = lent.outside_render
local function guard(api, prefix, names)
  if not api then return end
  for _, name in ipairs(names) do
    local fn, label = api[name], prefix .. "." .. name
    if fn then
      api[name] = function(...)
        outside(label)
        return fn(...)
      end
    end
  end
end
guard(naive.fs, "naive.fs", { "stat", "list", "read", "write", "mkdir", "tempdir", "remove",
  "rename", "copy", "symlink", "readlink", "realpath", "chmod", "lock" })
guard(naive.registers, "naive.registers", { "set" })
guard(naive.runtimepath, "naive.runtimepath", { "find", "add" })
guard(io, "io", { "open", "popen", "lines", "input", "output", "tmpfile", "write", "read" })
guard(os, "os", { "execute", "remove", "rename", "tmpname", "exit" })

---@param load fun(key: string|integer, value: any)
---@param limit? integer
---@return fun(key: string|integer, value?: any) request
---@return fun(key: string|integer): boolean pending
function naive.ui.loader(load, limit)
  outside("naive.ui.loader")
  assert(type(load) == "function", "expected a loader")
  assert(limit == nil or (math.type(limit) == "integer" and limit > 0), "expected a positive limit")
  local queued, size = {}, 0
  local function publish(key, value)
    if queued[key] then
      queued[key].value = value
      return
    end
    if limit and size >= limit then return end
    size = size + 1
    local item = { value = value }
    queued[key] = item
    naive.defer(0, function()
      queued[key], size = nil, size - 1
      load(key, item.value)
    end)
  end
  return function(key, value)
    assert(type(key) == "string" or math.type(key) == "integer", "expected a string or integer key")
    lent.load(publish, key, value)
  end, function(key) return queued[key] ~= nil end
end

lent.startup = { scopes = {}, tools = {}, instructions = {} }

function lent.auto_boot()
  lent.startup.user_counts = {}
  require("naive.defaults")._auto()
  lent.startup = nil
end

function lent.append(list, entry)
  local counts = lent.startup and lent.startup.user_counts
  if counts then
    counts[list] = counts[list] or #list
    table.insert(list, #list - counts[list] + 1, entry)
  else
    list[#list + 1] = entry
  end
end

local function boot(name)
  local api = require(name)(lent)
  package.loaded[name] = api
  return api
end

local roles = boot("naive.roles")
naive.on_daemon, naive.on_client = roles.on_daemon, roles.on_client
lent.session_status = require("naive.activity").of

---@class Naive.Pending: Naive.KeyBatch
---@field float? Naive.Float
---@field close? boolean
---@field quit? boolean
---@field restart? {force?: boolean, data?: string}
---@field processes? table[]
---@field net? table[]
---@field discover? {host?: string, done: fun(paths: string[])}[]
---@field load? {id: integer, done: fun(), older?: integer}
---@field open? {path?: string, resource?: Naive.TerminalResource, window?: boolean, fresh?: boolean, argv?: string[], split?: Naive.Split, create?: boolean, prepare?: boolean, project?: string, backend?: string}
---@field prepare? integer
---@field place? {id: integer, cwd: string, project?: string}
---@field setup? {id: integer, step?: string, reason?: string}
---@field wait? {ms: integer, done: fun()}
---@field commit? function[]
---@field layout? fun()
---@field redraw? boolean
---@field clipboard? string
---@field edit? boolean
---@field releases? {key: string, split: boolean}[]
---@field focus_group? string
---@field panel? Naive.Direction
---@field window? {action: string, amount?: integer, direction?: Naive.Direction, cursor?: integer, selection?: integer, target?: userdata}
---@field interrupt? {id: integer, index: integer}
---@field response? {handle: Naive.RequestHandle, action: string}
---@field options? {id: string, value: string}[]
---@field backend? {id: integer, from: string, name: string, remember: boolean, options: table<string,string>}
---@field connect? {name: string, host?: string}
---@field draft? {id: integer, text?: string, submit?: boolean, follow_up?: string, steer?: string, origin?: Naive.Origin}
---@field focus? integer
---@field follow? boolean
---@field list_cursor? {list: string, id: Naive.Id, anchor?: Naive.Id}
---@field links? {id: integer, key: string, state?: string}[]
---@field relations? table[]
---@field stages? {id: integer, name?: string}[]
---@field deleted? integer[]
---@field close_terminals? integer[]
---@field value? unknown
---@type Naive.Pending?, Naive.Request[]?, Naive.Float?
local pending, displayed, shown
function lent.pending() return pending end
---@param key "float"|"close"|"quit"|"restart"|"discover"|"load"|"search"|"backfill"|"sync"|"open"|"edit"|"focus_group"|"panel"|"mode"|"panel_scroll"|"panel_fold"|"alternate"|"window"|"interrupt"|"response"|"draft"|"focus"|"backend"|"prepare"|"place"|"move"|"setup"|"promote"|"prefetch"|"list_cursor"|"connect"
---@param value table|function|integer|string|boolean
local function request(key, value)
  assert(pending, "call this function from an action callback")
  assert(not pending[key], "duplicate request: " .. key)
  pending[key] = value
end

function lent.interrupt(id, index, draw)
  return function()
    if draw.published then request("interrupt", { id = id, index = index }) end
  end
end

function lent.follow(target, draw)
  return function()
    if draw.published then request("window", { action = "follow", target = target }) end
  end
end

function naive.ui.set_cursor(list, id, anchor)
  request("list_cursor", { list = list, id = id, anchor = anchor })
end

local text = lent.draft_keys
text.passthrough = { y = true, ['"'] = true }
text.normal = {
  i = "insert", a = "append", I = "first_insert", A = "end_insert",
  o = "below", O = "above", R = "replace", X = "backspace", J = "join",
  ["~"] = "case", x = "cut", s = "substitute", D = "cut_end", C = "change_end",
  u = "undo", ["\18"] = "redo",
}
text.visual = { x = "delete", s = "change", I = "block_insert", A = "block_append" }
text.operators = { d = "delete", c = "change" }
require("naive.text_keys")(text)
text.field_motions = { j = "row_down", k = "row_up", gj = "down", gk = "up" }
text.field_operator_motions = { j = "down", k = "up", gj = "row_down", gk = "row_up" }
text.arguments.r = "replace_char"
text.normal["."], text.visual["."] = "repeat", "ignore"

text.copied = require("naive.defaults.registers").yanked
local context = {}
function context:motion(to, shape, rule)
  return { kind = "motion", last = to, shape = shape, rule = rule }
end
function context:range(first, last, shape, rule, opts)
  local range = { kind = "range", first = first, last = last, shape = shape, rule = rule }
  if opts then
    assert(self.document, "a structured range needs a document")
    assert(type(opts.export) == "function", "expected an export function")
    assert(opts.validate == nil or type(opts.validate) == "function", "expected a validate function")
    range.export, range.validate = opts.export, opts.validate
  end
  return range
end
function context:operator(run, opts)
  assert(type(run) == "function")
  return { kind = "operator", run = run, default = opts and opts.default }
end
function context:no_target() return {kind = "none"} end
function context:handled() return {kind = "handled"} end
function lent.key_context(ctx)
  if ctx.anchor then ctx.selection = { anchor = ctx.anchor, head = ctx.cursor, shape = ctx.shape } end
  return setmetatable(ctx, { __index = context })
end

function lent.key_action(run, ctx, valid, finish)
  if valid and not valid() then return end
  if ctx.host and ctx.host ~= "root" then
    ctx.window = naive.windows.get(ctx.host)
    if not ctx.window then return end
  end
  local result, last = run(ctx)
  if valid then naive.ui.redraw() end
  local current = ctx.reader and ctx.mode == "o" and lent.resume_motion(ctx, result) or nil
  if not valid or valid() or current then
    local apply = finish(ctx.reader and ctx.reader.result or result, last, current)
    if apply then apply() end
    if valid then lent.commit_reader(ctx) end
  end
end

function lent.key_operator(run, ctx, value)
  value.register = ctx.register
  if not value.count then value.count, value.count_given = ctx.count, ctx.count_given end
  value.source, value.buffer, value.revision = value.text, ctx.buffer, ctx.revision
  run(value)
  if ctx.reader then naive.ui.redraw() end
end

function lent.run_command(text)
  return naive.commands.exec(text)
end

function naive.quit()
  request("quit", true)
end

local events = require("naive.events")
events.outside_render = outside
naive.state = boot("naive.state")
naive.ui.demand = lent.state.demand
function lent.track(root, render, ...)
  return lent.state.render(lent.load, root, render, ...)
end
naive.ui.highlight = boot("naive.ui.theme")
naive.scope = boot("naive.scope")
naive.hook = require("naive.hook")
naive.stream = require("naive.stream")
local tasks = require("naive.task")
naive.task = tasks

function naive.sleep(ms)
  tasks.wait(function(done)
    naive.defer(ms, done)
    return function() naive.cancel_timer(done) end
  end)
end

naive.clipboard = {}
---@param text string
function naive.clipboard.write(text)
  assert(pending, "call this function from an action callback")
  assert(type(text) == "string", "expected text to copy")
  assert(#text <= 1048576, "text is too long to copy")
  pending.clipboard = text
end

naive.image = { cached = lent.image_cached }
function lent.image_visibility(pending)
  if naive.image.on_missing then naive.image.on_missing(pending) end
end
local function await_worker(poll)
  local guard <close> = setmetatable({}, { __close = function() poll(true) end })
  while true do
    local ready, value = tasks.wait(function(done)
      local wake, cancel = lent.worker(done)
      local ok, finished, result = pcall(poll, false, wake)
      if not ok or finished then
        cancel()
        if not ok then error(finished, 0) end
        done(true, result)
      end
      return cancel
    end)
    if ready then return value end
  end
end
function naive.image.decode(source)
  outside("naive.image.decode")
  return await_worker(lent.decode_image(source))
end
function naive.image.original(thumbnail)
  outside("naive.image.original")
  return await_worker(lent.original_image(thumbnail))
end
function naive.image.frames(source)
  outside("naive.image.frames")
  return await_worker(lent.frames_image(source))
end
naive.image.resolution = lent.image_resolution

naive.paths = require("naive.paths")
function naive.fs.index(path)
  outside("naive.fs.index")
  local search = lent.file_index(path)
  return function(query, limit)
    outside("file search")
    return await_worker(search(query, limit))
  end
end

---@param opts? {force?: boolean, data?: string}
function naive.restart(opts)
  opts = opts or {}
  assert(opts.data == nil or (type(opts.data) == "string" and #opts.data <= 65536
    and not opts.data:find("%z")), "invalid restart data")
  request("restart", { force = opts.force, data = lent.resources.pack(opts.data) })
end

naive.bridge = boot("naive.bridge")
guard(naive.bridge, "naive.bridge", { "emit", "on", "handle", "call", "shared" })
naive.host = boot("naive.host")
if naive.role ~= "daemon" then
  naive.hosts = boot("naive.hosts")
  guard(naive.hosts, "naive.hosts", { "connect", "disconnect" })
end
naive.instructions = boot("naive.instructions")
naive.tools = boot("naive.tools")
naive.skills = require("naive.skills")
naive.pack = require("naive.pack")(lent.optional)
local options = require("naive.options")
naive.o, naive.bo = options.global, options.buffer
naive.commands = boot("naive.commands")
naive.agent = require("naive.agent")
naive.ui.command_line = require("naive.ui.command_line")
naive.ui.select = require("naive.ui.select")
local redraw
---Schedule a frame when an action changes state read by a Lua renderer.
function naive.ui.redraw()
  outside("naive.ui.redraw")
  redraw = true
end

lent.passive = {}
function naive.ui.float(spec)
  outside("naive.ui.float")
  assert(type(spec) == "table", "ui.float needs a view or renderer")
  local render = spec.render
  if not render and spec.view then render = function() return spec end end
  assert(type(render) == "function", "ui.float needs a view or renderer")
  if spec.focusable == false then
    assert(not (spec.keys or spec.on_change or spec.on_close or spec.text or spec.mode),
      "Passive floats cannot own dialog input")
    local function draw(ctx) return render(ctx) end
    table.insert(lent.passive, draw)
    naive.ui.redraw()
    return function()
      outside("closing a passive float")
      for i, entry in ipairs(lent.passive) do
        if entry == draw then
          table.remove(lent.passive, i)
          naive.ui.redraw()
          return
        end
      end
    end
  end
  if not spec.render then spec.render = render end
  request("float", spec)
end
function naive.ui.close()
  assert(pending, "call this function from an action callback")
  pending.float = nil
  pending.close = true
end
---@param spec Naive.Float
---@return boolean
function naive.ui.is_open(spec)
  assert(pending, "call this function from an action callback")
  if pending.float then return pending.float == spec end
  return not pending.close and shown == spec
end

---@param spec table
local function process(spec)
  assert(pending, "call this function from an action callback")
  pending.processes = pending.processes or {}
  table.insert(pending.processes, spec)
end

local Process = {}
Process.__index = Process
---@param self Naive.Process
function Process.kill(self) process({ id = self.id, kill = true }) end

---@param self Naive.Process
---@param text string
function Process.write(self, text)
  assert(self.writable, "start the process with stdin = true to write")
  assert(type(text) == "string", "expected text to write")
  process({ id = self.id, write = text })
end

---@param self Naive.Process
function Process.close_stdin(self)
  assert(self.writable, "start the process with stdin = true to close stdin")
  process({ id = self.id, close_stdin = true })
end

local processes = 0
---@param command string[]
---@param opts? Naive.ProcessOptions
---@param on_exit fun(result: Naive.ProcessResult)
---@return Naive.Process
local function start(command, opts, on_exit)
  assert(type(command) == "table" and type(command[1]) == "string" and command[1] ~= "",
    "expected a program followed by its arguments")
  opts = opts or {}
  assert(opts.stdin == nil or opts.stdin_path == nil, "choose either stdin or stdin_path")
  if opts.foreground then
    assert(naive.role ~= "daemon" and not (opts.stdin or opts.stdin_path or opts.on_stdout or opts.binary or opts.service), "foreground requires a local terminal and inherited stdin and stdout")
  end
  processes = processes + 1
  process({
    id = processes, command = command, cwd = opts.cwd or naive.projects.current(),
    env = opts.env, stdin = opts.stdin, stdin_path = opts.stdin_path, timeout = opts.timeout,
    foreground = opts.foreground, service = opts.service, binary = opts.binary, on_stdout = opts.on_stdout, on_stderr = opts.on_stderr,
    on_exit = on_exit,
  })
  return setmetatable({ id = processes, writable = opts.stdin == true }, Process)
end

---@overload fun(command: string[], opts?: Naive.ProcessOptions): Naive.ProcessResult
---@param command string[]
---@param opts Naive.ProcessOptions?
---@param on_exit fun(result: Naive.ProcessResult)
---@return Naive.Process
function naive.system(command, opts, on_exit)
  outside("naive.system")
  if on_exit then return start(command, opts, on_exit) end
  assert(not opts or opts.stdin ~= true, "stdin = true requires an exit callback")
  return tasks.wait(function(done)
    local child = start(command, opts, done)
    return function() process({ id = child.id, kill = true, cancelled = true }) end
  end)
end

local sockets, opened_sockets = {}, 0

---@param spec table
local function net(spec)
  outside("naive.net")
  assert(pending, "call this function from an action callback")
  pending.net = pending.net or {}
  table.insert(pending.net, spec)
end

local Socket = {}
Socket.__index = Socket
---@param self Naive.Socket
---@param data string
function Socket.write(self, data)
  assert(type(data) == "string", "expected data to write")
  assert(not self.listening, "a listener cannot write")
  if not self.closed then net({ id = self.id, action = "write", data = data }) end
end

---@param self Naive.Socket
function Socket.close(self)
  if self.closed then return end
  net({ id = self.id, action = "close" })
  naive.after_action(function() self.closed = true end)
end

local handler_names = { on_open = true, on_data = true, on_end = true, on_close = true }
local function check_handlers(handlers, names)
  assert(type(handlers) == "table", "expected a table of handlers")
  for name in pairs(names) do
    assert(handlers[name] == nil or type(handlers[name]) == "function", "expected a function for " .. name)
  end
  return handlers
end

---@param address Naive.Address
local function check_port(address)
  assert(math.type(address.port) == "integer" and address.port >= 0 and address.port <= 65535,
    "expected a port between 0 and 65535")
end

---@param action "connect"|"listen"
local function open_socket(action, address, handlers)
  assert(type(address) == "table" and (address.path == nil) ~= (address.port == nil),
    "expected an address with a port or a path")
  if address.path then
    assert(type(address.path) == "string" and address.path:sub(1, 1) == "/", "expected an absolute socket path")
  else
    check_port(address)
  end
  assert(handlers.tls == nil or type(handlers.tls) == "boolean", "expected tls to be true or false")
  assert(not handlers.tls or action == "connect" and address.port, "only a connection to a host and port can use TLS")
  opened_sockets = opened_sockets + 1
  local socket = setmetatable({ id = opened_sockets, listening = action == "listen" or nil }, Socket)
  net({
    id = socket.id, action = action, path = address.path, host = address.host or "127.0.0.1", port = address.port,
    timeout = handlers.timeout or 10000, tls = handlers.tls == true,
  })
  naive.after_action(function() sockets[socket.id] = { socket = socket, handlers = handlers } end)
  return socket
end

naive.net = {}
---@param address Naive.Address
---@param handlers Naive.ConnectOptions
---@return Naive.Socket
function naive.net.connect(address, handlers)
  return open_socket("connect", address, check_handlers(handlers, handler_names))
end

---@param address Naive.Address
---@param handlers Naive.ListenOptions
---@return Naive.Listener
function naive.net.listen(address, handlers)
  check_handlers(handlers, { on_open = true, on_connection = true, on_close = true })
  assert(handlers.on_connection, "a listener needs on_connection")
  return open_socket("listen", address, handlers)
end

local HttpRequest = {}
HttpRequest.__index = HttpRequest
---@param self Naive.HttpRequest
function HttpRequest.cancel(self)
  if not self.finished then net({ id = self.id, action = "close", cancelled = true }) end
end

---@param url string
---@param opts Naive.RequestOptions
---@param done fun(response: Naive.Response)
local function send(url, opts, done)
  assert(type(url) == "string" and url:find("^[Hh][Tt][Tt][Pp][Ss]?://[^/]"), "expected an HTTP or HTTPS address")
  assert(opts.body == nil or type(opts.body) == "string", "expected the body as text")
  assert(opts.on_data == nil or type(opts.on_data) == "function", "expected a function for on_data")
  local headers = {}
  for name, value in pairs(opts.headers or {}) do
    assert(type(name) == "string" and (type(value) == "string" or type(value) == "number"), "expected header names and values")
    headers[name] = tostring(value)
  end
  opened_sockets = opened_sockets + 1
  local handle = setmetatable({ id = opened_sockets }, HttpRequest)
  net({
    id = handle.id, action = "http", url = url, headers = headers, body = opts.body,
    method = (opts.method or (opts.body and "POST" or "GET")):upper(),
    timeout = opts.timeout or 30000, max_bytes = opts.max_bytes or 16 * 1024 * 1024,
    redirect = opts.redirect ~= false, stream = opts.on_data ~= nil,
  })
  naive.after_action(function() sockets[handle.id] = { request = handle, on_data = opts.on_data, done = done } end)
  return handle
end

---@param url string
---@param opts? Naive.RequestOptions
---@param done? fun(response: Naive.Response)
---@return Naive.Response|Naive.HttpRequest
function naive.net.request(url, opts, done)
  opts = opts or {}
  if done then return send(url, opts, done) end
  return tasks.wait(function(resume)
    local handle = send(url, opts, resume)
    return function() handle:cancel() end
  end)
end

local function respond(id, entry, kind, value)
  if kind == "head" then
    entry.response = value
  elseif kind == "data" then
    return entry.on_data(value, entry.response)
  elseif kind == "done" then
    sockets[id], entry.request.finished = nil, true
    return entry.done(value)
  end
end

local Datagrams = { close = Socket.close }
Datagrams.__index = Datagrams
---@param self Naive.Datagrams
---@param data string
---@param to Naive.Address
function Datagrams.send(self, data, to)
  assert(type(data) == "string", "expected data to send")
  assert(type(to) == "table" and to.path == nil, "expected an address with a port")
  check_port(to)
  if self.closed then return end
  net({ id = self.id, action = "send", data = data, host = to.host or "127.0.0.1", port = to.port })
end

---@param address Naive.Address
---@param handlers Naive.UdpOptions
---@return Naive.Datagrams
function naive.net.udp(address, handlers)
  check_handlers(handlers, { on_open = true, on_message = true, on_error = true, on_close = true })
  assert(type(address) == "table" and address.path == nil, "expected an address with a port")
  check_port(address)
  opened_sockets = opened_sockets + 1
  local socket = setmetatable({ id = opened_sockets }, Datagrams)
  net({
    id = socket.id, action = "udp", host = address.host or "127.0.0.1", port = address.port,
    broadcast = handlers.broadcast == true,
  })
  naive.after_action(function() sockets[socket.id] = { socket = socket, handlers = handlers } end)
  return socket
end

local function accept(listener, id)
  local socket = setmetatable({ id = id }, Socket)
  local ok, handlers = pcall(function()
    local handlers = not listener.socket.closed and listener.handlers.on_connection(socket)
    return handlers and check_handlers(handlers, handler_names)
  end)
  if not ok then
    pending = {}
    naive.notify("Lua · " .. tostring(handlers))
  end
  if not ok or not handlers then return socket:close() end
  sockets[id] = { socket = socket, handlers = handlers }
  net({ id = id, action = "read" })
end

local list = require("naive.projects").list
---@param done? fun(projects: Naive.Project[])
---@param opts? { host?: string|boolean }
---@return Naive.Project[]?
function naive.projects.list(done, opts)
  if done then return list(done, opts) end
  return tasks.wait(function(resume) return list(resume, opts) end)
end

---@param done? fun(paths: string[])
---@param opts? { host?: string }
---@return string[]?
function naive.projects.scan(done, opts)
  local function scan(callback)
    assert(pending, "call this function from an action callback")
    local host = opts and opts.host
    pending.discover = pending.discover or {}
    for _, prior in ipairs(pending.discover) do
      assert(prior.host ~= host, "duplicate request: discover")
    end
    table.insert(pending.discover, { host = host, done = callback })
  end
  if done then return scan(done) end
  return tasks.wait(scan)
end
naive.projects.resume = require("naive.projects").resume
---@param path string
---@param opts? { host?: string }
function naive.projects.open(path, opts)
  request("open", { path = path, host = opts and opts.host })
end

---@param resource Naive.TerminalResource
function naive.terminals.title(resource)
  return lent.title and lent.title(resource)
end

---@param resource Naive.TerminalResource
---@param opts? {lines?: integer}
function naive.terminals.text(resource, opts)
  return lent.terminal_text and lent.terminal_text(resource, opts and opts.lines)
end

---@param resource Naive.TerminalResource
function naive.terminals.close(resource)
  outside("naive.terminals.close")
  assert(pending, "call this function from an action callback")
  local id = assert(lent.terminal_id, "call this function from an action callback")(resource)
  if not id then return false end
  pending.close_terminals = pending.close_terminals or {}
  for _, item in ipairs(pending.close_terminals) do
    if item == id then return false end
  end
  table.insert(pending.close_terminals, id)
  return true
end

---@param opts? Naive.TerminalOptions
function naive.terminals.open(opts)
  opts = opts or {}
  assert(opts.split == nil or opts.split == "right" or opts.split == "down", "expected right or down")
  assert(not ((opts.tab or opts.window) and opts.split), "choose a window or a split")
  if opts.resource and not opts.tab and not opts.window and not opts.fresh then
    return request("open", { resource = opts.resource, split = opts.split })
  end
  local session = naive.sessions.list({ active = true })[1]
  if not opts.cwd then
    if session and not session.ready then
      if session.status == "new" then
        return naive.notify("Run :here to open a terminal in the project directory")
      end
      return naive.notify("This session is not ready yet")
    end
  end
  local path = opts.cwd or naive.projects.current() or "."
  local host = opts.host
  if host == nil and session then host = session.host end
  request("open", { host = host or nil, path = path, argv = opts.command or {}, split = opts.split, window = opts.tab or opts.window, fresh = opts.fresh })
end

function naive.windows.session()
  return (assert(lent.session, "call from an action callback"))
end

function naive.after_action(callback)
  if not pending then return callback() end
  pending.commit = pending.commit or {}
  table.insert(pending.commit, callback)
end
function naive.windows.split_size(key)
  return assert(lent.split_size, "call from an action callback")(key)
end
function naive.windows.resource(key)
  return assert(lent.window_resource, "call from an action callback")(key)
end

---@param direction Naive.Direction
---@return boolean
function naive.panels.focus(direction)
  local found = naive.panels.neighbor(direction)
  request("panel", direction)
  return found
end

function naive.panels.insert()
  request("mode", "insert")
end

function naive.panels.normal()
  request("mode", "normal")
end

local scroll_steps = {
  up = true, down = true, half_up = true, half_down = true,
  page_up = true, page_down = true, top = true, bottom = true,
}
---@param step "up"|"down"|"half_up"|"half_down"|"page_up"|"page_down"|"top"|"bottom"
function naive.panels.scroll(step)
  assert(scroll_steps[step], "expected up, down, half_up, half_down, page_up, page_down, top or bottom")
  request("panel_scroll", step)
end

function naive.panels.toggle_fold()
  request("panel_fold", true)
end

function naive.sessions.alternate()
  request("alternate", true)
end

function naive.windows.focus_group(key) request("focus_group", key) end

local function release(key, split)
  assert(pending, "call this function from an action callback")
  pending.releases = pending.releases or {}
  table.insert(pending.releases, { key = key, split = split })
end

function naive.windows.release_split(key) release(key, true) end
function naive.windows.release(key) release(key, false) end
function naive.sessions.edit() request("edit", true) end

---@param id? Naive.SessionId
---@return boolean
function naive.sessions.interrupt(id)
  id = type(id) == "number" and id or lent.session
  local index = id ~= 0 and assert(lent.interruptible, "call from an action callback")(id)
  if not index then return false end
  request("interrupt", { id = id, index = index })
  return true
end

local hooks = {}
local providers = { checkout = {}, pickers = {} }

local function register_provider(name, provider)
  outside("session provider registration")
  local stack = providers[name]
  local entry = { provider = provider }
  lent.append(stack, entry)
  hooks[name] = stack[#stack].provider
  return function()
    outside("session provider cleanup")
    for i, registered in ipairs(stack) do
      if registered == entry then
        table.remove(stack, i)
        local active = stack[#stack]
        hooks[name] = active and active.provider
        return
      end
    end
  end
end

function naive.sessions.set_checkout(provider)
  assert(type(provider.prepare) == "function", "expected a checkout prepare callback")
  assert(provider.created == nil or type(provider.created) == "function", "expected a checkout created callback")
  assert(provider.on_submit == nil or type(provider.on_submit) == "function", "expected a checkout submit callback")
  return register_provider("checkout", provider)
end

function naive.sessions.set_pickers(provider)
  assert(type(provider.projects) == "function" and type(provider.new_session) == "function", "expected session pickers")
  return register_provider("pickers", provider)
end

naive.restarted = naive.stream.new({ name = "restarted" })
function hooks.restart(data)
  local payload = lent.resources.unpack(data)
  if payload then naive.restarted:emit(payload) end
end
function hooks.net(id, kind, value, peer)
  local entry = sockets[id]
  if kind == "close" then sockets[id] = nil end
  if not entry then return end
  if entry.request then return respond(id, entry, kind, value) end
  local socket, handlers = entry.socket, entry.handlers
  if kind == "accept" then return accept(entry, value) end
  if kind == "close" then
    socket.closed = true
    return handlers.on_close and handlers.on_close(value)
  end
  if socket.closed then return end
  if kind == "end" then
    if handlers.on_end then return handlers.on_end() end
    return socket:close()
  end
  local handler = handlers["on_" .. kind]
  if handler then return handler(value, peer) end
end

naive.windows.before_split = naive.hook.new({ name = "windows.before_split" })
naive.windows.open_group = naive.hook.new({ name = "windows.open_group", reverse = true })
naive.windows.close_group = naive.hook.new({ name = "windows.close_group", reverse = true })
local opened = {}
local function register_window(session, key, startup)
  opened[key] = opened[key] or session
  naive.windows.opened:emit({ session = session, key = key, startup = startup })
end
function hooks.handles_split(key, candidate)
  local event = naive.windows.before_split:run({ key = key, candidate = candidate, handled = false })
  return event.handled == true
end
function hooks.open(session, key, startup, target, direction)
  register_window(session, key, startup)
  naive.windows.open_group:run({ session = session, key = key, startup = startup, target = target, direction = direction })
end
function hooks.close(key)
  local session = opened[key] or 0
  opened[key] = nil
  naive.windows.closed:emit({ session = session, key = key })
  naive.windows.close_group:run({ session = session, key = key })
end
naive.sessions.before_enter = naive.hook.new({ name = "sessions.before_enter" })
naive.sessions.before_delete = naive.hook.new({ name = "sessions.before_delete" })
function hooks.enter(event)
  if naive.role == "daemon" then return true end
  naive.sessions.before_enter:run(event)
  return event.start
end
function hooks.delete(session)
  naive.sessions.events.deleted:emit({ session_id = session })
  if naive.role == "daemon" then return {} end
  local event = naive.sessions.before_delete:run({ session_id = session, release = {} })
  return event.release
end
naive.terminals.toggle = naive.hook.callable("terminals.toggle", function(session)
  if naive.role == "daemon" then return end
  local id = session
  if id == nil then
    local active = naive.windows.session()
    id = active > 0 and active or nil
  end
  naive.terminals.toggle:run({ session_id = id })
end, { reverse = true })
function hooks.toggle(session)
  if naive.role == "daemon" then return end
  naive.terminals.toggle:run({ session_id = session })
end

local function layout(callback)
  assert(pending, "call this function from an action callback")
  assert(not pending.layout, "duplicate request: window")
  pending.layout = callback
end

local workspace
naive.resources, workspace = require("naive.resources")(lent, function(spec)
  request("window", spec)
end, layout)
if naive.role ~= "daemon" then
  naive.tabs, naive.display = workspace.tabs, workspace.display
  workspace.opened = register_window
end

---@param direction Naive.Split
function naive.windows.split(direction)
  assert(direction == "right" or direction == "down", "expected right or down")
  local win = assert(naive.windows.current(), "Focus a window first")
  local width, height = direction == "right" and 25 or 12, direction == "down" and 9 or 4
  assert(win.width and win.width >= width and win.height and win.height >= height, "Not enough space to split this window")
  return naive.windows.open(win.primary or win.resource, { split = direction })
end
---@param cursor integer
---@param selection? integer
function naive.windows.set_turn(cursor, selection)
  assert(math.type(cursor) == "integer" and cursor > 0, "expected a turn index")
  assert(selection == nil or (math.type(selection) == "integer" and selection > 0), "expected a selection index")
  local win = naive.windows.current()
  if win and win.state and win.state.set_turn and win.state.set_turn(cursor, selection) then return end
  naive.notify("Turn outside loaded history")
end

local function move_turn(step)
  local win = naive.windows.current()
  local at = win and (win.cursor or win.anchor_turn)
  if not at or not win.state or not win.state.set_turn then return end
  local anchor = win.selection_start
  if step == 0 then
    if anchor then anchor = nil else anchor = at end
  end
  win.state.set_turn(math.max(1, at + step), anchor)
end

function naive.windows.previous_turn()
  move_turn(-1)
end

function naive.windows.next_turn()
  move_turn(1)
end

function naive.windows.select_turn()
  move_turn(0)
end

---@param amount integer
function naive.windows.resize(amount)
  assert(math.type(amount) == "integer" and math.abs(amount) <= 100,
    "expected an integer percentage from -100 to 100")
  request("window", { action = "resize", amount = amount })
end

---@param direction Naive.Direction
---@param cells integer
function naive.windows.resize_cells(direction, cells)
  assert(math.type(cells) == "integer" and cells > 0 and cells <= 65535,
    "expected an integer cell count from 1 to 65535")
  request("window", { action = "resize_cells", direction = direction, amount = cells })
end

for _, action in ipairs({ "swap", "zoom" }) do
  naive.windows[action] = function()
    layout(function()
      local owner = naive.ui.layout_owner
      assert(owner and owner.action and owner.action(action, pending and pending.panel), "Only one window")
    end)
  end
end

function hooks.zoom() naive.windows.zoom() end

---@return Naive.Request[]
function naive.requests.list()
  assert(pending, "call this function from an action callback")
  return displayed or {}
end

function lent.option_snapshot(template)
  local function options(session)
    local list = {}
    for i, item in ipairs(template) do
      local choices = {}
      for j, choice in ipairs(item.choices) do
        choices[j] = { id = choice.id, label = choice.label, detail = choice.detail }
      end
      list[i] = { id = item.id, name = item.name, value = item.value, label = item.label, choices = choices }
    end
    rawset(session, "options", list)
    return list
  end
  return {
    __index = function(session, key)
      if key == "options" then return options(session) end
    end,
    __pairs = function(session)
      if rawget(session, "options") == nil then options(session) end
      return next, session, nil
    end,
  }
end

---@param opts? {writable?: boolean, link_prefix?: string, id?: integer, active?: boolean, uuid?: string}
---@return Naive.Session[]
function naive.sessions.list(opts)
  local list = assert(lent.sessions, "sessions are only available while a callback runs")
  return list(opts and opts.writable or false, opts and opts.link_prefix, opts and opts.id,
    opts and opts.active or false, opts and opts.uuid)
end

---@param item Naive.Request
---@param action string
---@param text? string
function naive.requests.respond(item, action, text)
  assert(type(item) == "table" and item.handle, "expected a request")
  assert(type(action) == "string", "expected an action ID")
  assert(text == nil or type(text) == "string", "expected response text")
  request("response", { handle = item.handle, action = action, text = text })
end

---@param id string
local function answer_first(id)
  local item = naive.requests.list()[1]
  if not item or item.responding then return end
  for _, action in ipairs(item.actions) do
    if action.id == id then return naive.requests.respond(item, id) end
  end
end

function naive.requests.approve() answer_first("approve") end
function naive.requests.decline() answer_first("decline") end

---@param id Naive.SessionId
---@return Naive.SessionId
local function session_id(id)
  assert(math.type(id) == "integer" and id > 0, "expected a positive session ID")
  return id
end

---@param id Naive.SessionId
---@param opts? {last?: integer, through?: integer, items?: integer, output?: boolean}
---@return Naive.Turn[]? turns
---@return string? reason
function naive.sessions.turns(id, opts)
  opts = opts or {}
  local turns = assert(lent.turns, "sessions are only available while a callback runs")
  return turns(session_id(id), opts.last or math.maxinteger, opts.items or math.maxinteger,
    opts.output == true, opts.through or math.maxinteger, opts.offsets)
end

---@param id Naive.SessionId
---@return integer
function naive.sessions.revision(id)
  local revision = assert(lent.revision, "sessions are only available while a callback runs")
  return (revision(session_id(id)))
end

function naive.sessions.revisions(id)
  local revision = assert(lent.revision, "sessions are only available while a callback runs")
  return revision(session_id(id))
end

---@param id Naive.SessionId
---@param done? fun()
function naive.sessions.load(id, done)
  local function load(resume) request("load", { id = session_id(id), done = resume }) end
  if done then return load(done) end
  tasks.wait(load)
end

---@overload fun(query: string, done: Naive.SearchCallback)
---@param query string
---@param opts? Naive.SearchOptions
---@param done? Naive.SearchCallback
---@return Naive.SearchPage? page
---@return string? reason
function naive.sessions.search(query, opts, done)
  if type(opts) == "function" then done, opts = opts, nil end
  opts = opts or {}
  assert(type(query) == "string", "expected a search query")
  local limit, offset = opts.limit or 20, opts.offset or 0
  assert(math.type(limit) == "integer" and limit > 0, "expected a positive limit")
  assert(math.type(offset) == "integer" and offset >= 0, "expected a nonnegative offset")
  local function search(resume)
    request("search", { query = query, sessions = opts.sessions, limit = math.min(limit, 100), offset = offset, done = resume })
  end
  if done then return search(done) end
  return tasks.wait(search)
end

---@param spec table
---@param done? fun(relations: Naive.TurnRelation[]?, reason: string?)
local function relations(spec, done)
  local function stage(resume)
    assert(pending, "call this function from an action callback")
    spec.done = resume
    pending.relations = pending.relations or {}
    table.insert(pending.relations, spec)
  end
  if done then return stage(done) end
  return tasks.wait(stage)
end

---@param relation Naive.NewTurnRelation
---@param done? Naive.RelateCallback
---@return Naive.TurnRelation? relation
---@return string? reason
function naive.sessions.relate_turns(relation, done)
  assert(type(relation.from) == "string" and type(relation.to) == "string", "expected two turn UUIDs")
  assert(type(relation.kind) == "string" and relation.kind ~= "", "expected a relation kind")
  local spec = { from = relation.from, to = relation.to, kind = relation.kind, data = relation.data }
  if done then
    return relations(spec, function(saved, reason) return done(saved and saved[1], reason) end)
  end
  local saved, reason = relations(spec)
  return saved and saved[1], reason
end

local directions = { outgoing = true, incoming = true, both = true }

---@param query Naive.TurnRelationQuery
---@param done? Naive.TurnRelationsCallback
---@return Naive.TurnRelation[]? relations
---@return string? reason
function naive.sessions.turn_relations(query, done)
  assert(query.turns or query.sessions, "expected turns or sessions")
  local direction = query.direction or "both"
  assert(directions[direction], "expected outgoing, incoming or both")
  assert(query.kind == nil or type(query.kind) == "string", "expected a relation kind")
  local limit, offset = query.limit, query.offset
  assert(limit == nil or math.type(limit) == "integer" and limit > 0, "expected a positive limit")
  assert(offset == nil or math.type(offset) == "integer" and offset >= 0, "expected a nonnegative offset")
  return relations({
    turns = query.turns, sessions = query.sessions, direction = direction, kind = query.kind,
    limit = limit, offset = offset,
  }, done)
end

function naive.sessions.incomplete(done)
  local function list(resume) request("backfill", { done = resume }) end
  if done then return list(done) end
  return tasks.wait(list)
end

function naive.sessions.backfill(id, done)
  local function page(resume) request("backfill", { id = session_id(id), done = resume }) end
  if done then return page(done) end
  return tasks.wait(page)
end

---@param id Naive.SessionId
---@param done? fun(count: integer?, reason: string?)
function naive.sessions.sync(id, done)
  local function sync(resume) request("sync", { id = session_id(id), done = resume }) end
  if done then return sync(done) end
  return tasks.wait(sync)
end

---@param id Naive.SessionId
---@param limit integer
---@param done? fun(changed: boolean, more: boolean)
---@return boolean changed
---@return boolean has_older
function naive.sessions.load_older(id, limit, done)
  assert(math.type(limit) == "integer" and limit > 0, "expected a positive page size")
  local function load(resume) request("load", { id = session_id(id), older = limit, done = resume }) end
  if done then return load(done) end
  return tasks.wait(load)
end

---@param id Naive.SessionId?
function naive.sessions.prefetch(id)
  request("prefetch", id and session_id(id) or 0)
end

---@param opts? {origin?: Naive.Origin}
---@return Naive.Origin?
local function origin(opts)
  local value = opts and opts.origin
  assert(value == nil or type(value) == "table" and type(value.kind) == "string", "expected an origin with a kind")
  return value
end

---@param id Naive.SessionId
function naive.sessions.submit(id)
  request("draft", { id = session_id(id), submit = true })
end

---@param id Naive.SessionId
---@param text string
---@param opts? {origin?: Naive.Origin}
function naive.sessions.follow_up(id, text, opts)
  assert(type(text) == "string" and text:find("%S"), "expected a follow-up prompt")
  request("draft", { id = session_id(id), follow_up = text, origin = origin(opts) })
end

---@param id Naive.SessionId
---@param text string
---@param opts? {origin?: Naive.Origin}
function naive.sessions.steer(id, text, opts)
  assert(type(text) == "string" and text:find("%S"), "expected a message")
  request("draft", { id = session_id(id), steer = text, origin = origin(opts) })
end

---@param id Naive.SessionId
function naive.sessions.draft(id)
  return assert(lent.draft, "sessions are only available while a callback runs")(session_id(id))
end

---@param id Naive.SessionId
---@param text string
---@param opts? {undo?: boolean}
function naive.sessions.set_draft(id, text, opts)
  assert(type(text) == "string", "expected draft text")
  request("draft", { id = session_id(id), text = text, undo = opts and opts.undo })
end

---@param id string
---@param value string
function naive.sessions.set_option(id, value)
  assert(type(id) == "string" and type(value) == "string", "expected an option and a value")
  assert(pending, "call this function from an action callback")
  pending.options = pending.options or {}
  table.insert(pending.options, { id = id, value = value })
end

---@param id Naive.SessionId
---@param opts? {follow?: boolean}
function naive.sessions.focus(id, opts)
  request("focus", session_id(id))
  if opts and opts.follow then pending.follow = true end
end
---@param id Naive.SessionId
---@param name? string
function naive.sessions.set_stage(id, name)
  assert(name == nil or type(name) == "string" and name ~= "", "expected the name of a stage")
  assert(pending, "call this function from an action callback")
  pending.stages = pending.stages or {}
  table.insert(pending.stages, { id = session_id(id), name = name })
end

---@param id Naive.SessionId
---@param title string
---@return string title As stored, without the spaces around it.
function naive.sessions.set_title(id, title)
  assert(type(title) == "string", "expected a title")
  title = title:match("^%s*(.-)%s*$")
  local length = utf8.len(title)
  assert(length and length > 0 and length <= 80 and not title:find("%c"),
    "expected a single line of up to 80 characters")
  assert(pending, "call this function from an action callback")
  pending.titles = pending.titles or {}
  table.insert(pending.titles, { id = session_id(id), title = title })
  return title
end

---@param id Naive.SessionId
---@param key string
---@param state? string
function naive.sessions.set_link(id, key, state)
  assert(pending, "call this function from an action callback")
  assert(type(key) == "string" and key ~= "", "expected a link key")
  assert(state == nil or type(state) == "string" and state ~= "", "expected a link state")
  pending.links = pending.links or {}
  table.insert(pending.links, { id = session_id(id), key = key, state = state })
end

---@param id Naive.SessionId
function naive.sessions.promote(id)
  request("promote", session_id(id))
end

---@param id Naive.SessionId
function naive.sessions.delete(id)
  assert(pending, "call this function from an action callback")
  pending.deleted = pending.deleted or {}
  table.insert(pending.deleted, session_id(id))
end

---@param name string
local function check_backend(name, host)
  for _, known in ipairs(naive.backends.list(host)) do
    if known == name then return end
  end
  error("unknown backend: " .. tostring(name))
end

---@param opts? {host?: string|false}
function naive.sessions.options(backend, overrides, session, opts)
  if not lent.options then return {} end
  return lent.options(backend, overrides, session, opts and opts.host or nil)
end

function naive.sessions.connect(name, opts)
  local host = opts and opts.host
  if host == nil then
    local session = naive.sessions.list({ active = true })[1]
    host = session and session.host
  end
  if host == false then host = nil end
  check_backend(name, host)
  request("connect", { name = name, host = host })
end

---@param opts Naive.CreateSession
---@param done? fun(session?: Naive.Session, reason?: string)
function naive.sessions.create(opts, done)
  assert(done == nil or type(done) == "function", "expected a creation callback")
  local parent = opts.parent and session_id(opts.parent)
  local host = opts.host
  if parent then
    local source = assert(naive.sessions.list({ id = parent })[1], "unknown parent")
    assert(host == nil or host == source.host, "parent belongs to another host")
    host = source.host
  end
  if host then assert(lent.hosts and lent.hosts.connected(host), "unknown host") end
  if opts.backend and not host then check_backend(opts.backend) end
  if not opts.cwd then
    assert(parent and not opts.project, "expected a directory or a parent session")
    return request("open", {
      inherit = parent, backend = opts.backend, prompt = opts.prompt,
      native_id = opts.native_id, title = opts.title, links = opts.links,
      consume = opts.consume, background = opts.background, options = opts.options, done = done,
      prepare = opts.prepare, detached = opts.detached,
    })
  end
  assert(not (opts.consume or opts.detached), "consume and detached require an inherited directory")
  if opts.native_id then
    assert(type(opts.native_id) == "string" and opts.backend, "expected a conversation ID and its backend")
    assert(not (parent or opts.prompt or opts.options or opts.prepare),
      "an existing conversation only takes a title, links, project and background")
  end
  request("open", {
    path = opts.cwd, host = host, create = true, parent = parent, project = opts.project, native_id = opts.native_id,
    backend = opts.backend, prepare = opts.prepare, options = opts.options, title = opts.title,
    links = opts.links, prompt = opts.prompt, background = opts.background, done = done,
    launch = (opts.native_id or opts.prompt or opts.background or done) and true or false,
  })
end

---@param id Naive.SessionId
function naive.sessions.prepare(id)
  request("prepare", session_id(id))
end

---@param id Naive.SessionId
---@param checkout Naive.Checkout
function naive.sessions.place(id, checkout)
  assert(type(checkout.cwd) == "string", "expected a directory")
  request("place", { id = session_id(id), cwd = checkout.cwd, project = checkout.project })
end
---@param id Naive.SessionId
---@param opts {cwd: string, project?: string|boolean, followed?: boolean}
---@param done? fun(moved: boolean, reason?: string)
function naive.sessions.move(id, opts, done)
  assert(done == nil or type(done) == "function", "expected a move callback")
  assert(type(opts.cwd) == "string" and opts.cwd ~= "", "expected a directory")
  assert(opts.project == nil or type(opts.project) == "boolean"
    or (type(opts.project) == "string" and opts.project:sub(1, 1) == "/"),
    "expected a boolean or an absolute project path")
  request("move", {
    id = session_id(id), cwd = opts.cwd, project = opts.project,
    followed = opts.followed == true, done = done,
  })
end
---@param id Naive.SessionId
---@param step string
function naive.sessions.report(id, step)
  request("setup", { id = session_id(id), step = tostring(step) })
end
---@param id Naive.SessionId
---@param reason string
function naive.sessions.fail(id, reason)
  request("setup", { id = session_id(id), reason = tostring(reason) })
end

---@param name string
---@param options? table<string,string>
function naive.sessions.set_backend(name, options)
  local session = naive.sessions.list({ active = true })[1]
  if not (session and session.host) then check_backend(name) end
  if session then
    local id, from = session.id, session.provider
    local remember = true
    if from ~= name then
      local event = naive.sessions.before_backend_change:run({ session = session, from = from, to = name })
      if event.cancelled then return end
      remember = event.remember == true
    elseif not options or not next(options) then
      return
    end
    request("backend", { id = id, from = from, name = name, remember = remember, options = options or {} })
    return
  end
  error("Open a session first")
end

function naive.try_action(callback)
  assert(pending, "call this function from an action callback")
  for key in pairs(pending) do
    assert(key == "close", "run the action before making other requests")
  end
  local previous = pending
  pending = { close = previous.close }
  local ok, value = pcall(callback)
  if not ok then pending = previous end
  naive.ui.redraw()
  local busy = pending.float or pending.layout or pending.focus_group or pending.window or pending.focus or pending.list_cursor or pending.open
    or pending.discover or pending.draft or pending.response
  return ok, value, not not busy
end

local calling_tool = false
---@param ms integer
---@param done fun(): unknown
function naive.tools.wait(ms, done)
  assert(calling_tool, "call this function from a tool")
  assert(math.type(ms) == "integer" and ms >= 0 and type(done) == "function", "expected a delay and a callback")
  request("wait", { ms = ms, done = done })
end

---@param callback function
---@param requests Naive.Request[]?
---@param float Naive.Float?
---@param tool boolean
---@param ... unknown
---@return Naive.Pending
local function invoke(callback, requests, float, tool, ...)
  redraw = false
  pending, displayed, shown = {}, requests, float
  local ok, value
  if tool then
    calling_tool = true
    ok, value = pcall(callback, ...)
    calling_tool = false
  else
    ok, value = pcall(tasks._invoke, callback, ...)
  end
  if ok and pending.layout then
    local applied, err = pcall(pending.layout)
    if not applied then ok, value = false, err end
  end
  if ok and lent.finish_buffers then ok, value = pcall(lent.finish_buffers, value) end
  local result = pending
  pending, displayed, shown = nil, nil, nil
  if not ok then
    for _, spec in ipairs(result.processes or {}) do
      if spec.cancelled then naive.defer(0, function() process(spec) end) end
    end
    for _, spec in ipairs(result.net or {}) do
      if spec.cancelled then naive.defer(0, function() net(spec) end) end
    end
    error(value, 0)
  end
  if result.edits then lent.resolve_keys(result.edits) end
  if result.open and (result.open.argv or result.open.resource) then
    naive.terminals.open_requested:emit({ session_id = lent.session })
  end
  for _, commit in ipairs(result.commit or {}) do commit() end
  if redraw then result.redraw = true end
  result.value = value
  return result
end

naive.sessions.before_submit = naive.hook.new({ name = "sessions.before_submit" })
naive.sessions.before_prepare = naive.hook.new({ name = "sessions.before_prepare" })
naive.sessions.before_backend_change = naive.hook.new({ name = "sessions.before_backend_change" })
naive.registers.put = naive.hook.new({ name = "registers.put" })
naive.terminals.bell = naive.stream.new({ name = "terminals.bell", deferred = true })
naive.terminals.notification = naive.stream.new({ name = "terminals.notification", deferred = true })
naive.terminals.open_requested = naive.stream.new({ name = "terminals.open_requested", deferred = true })
naive.windows.opened = naive.stream.new({ name = "windows.opened", deferred = true })
naive.windows.closed = naive.stream.new({ name = "windows.closed", deferred = true })
naive.ui.selection = naive.stream.new({ name = "ui.selection", deferred = true })
naive.registers.yank = naive.stream.new({ name = "registers.yank", deferred = true })
naive.sessions.events = {
  created = naive.stream.new({ name = "sessions.events.created", deferred = true }),
  started = naive.stream.new({ name = "sessions.events.started", deferred = true }),
  finished = naive.stream.new({ name = "sessions.events.finished", deferred = true }),
  synced = naive.stream.new({ name = "sessions.events.synced", deferred = true }),
  request = naive.stream.new({ name = "sessions.events.request", deferred = true }),
  signal = naive.stream.new({ name = "sessions.events.signal", deferred = true }),
  moved = naive.stream.new({ name = "sessions.events.moved", deferred = true }),
  idle = naive.stream.new({ name = "sessions.events.idle", deferred = true }),
  directory_requested = naive.stream.new({ name = "sessions.events.directory_requested", deferred = true }),
  deleted = naive.stream.new({ name = "sessions.events.deleted", deferred = true }),
}
options._bind()
naive.workspace = boot("naive.workspace")
naive.remote = require("naive.remote")
if naive.role ~= "daemon" then naive.locations = require("naive.locations") end

function hooks.before_submit(event, state)
  state.task = tasks.spawn(function() naive.sessions.before_submit:run(event) end)
  local ok, err = pcall(state.task.join, state.task)
  state.done = true
  if not ok and not state.cancelled then
    state.error = tostring(err)
    error(err, 0)
  end
end

function hooks.cancel_submit(state)
  state.cancelled = true
  state.task:cancel()
end

local impulses = {
  ["terminal.bell"] = naive.terminals.bell,
  ["terminal.notification"] = naive.terminals.notification,
  ["selection.finish"] = naive.ui.selection,
  ["session.create"] = naive.sessions.events.created,
  ["session.start"] = naive.sessions.events.started,
  ["session.finish"] = naive.sessions.events.finished,
  ["session.synced"] = naive.sessions.events.synced,
  ["session.request"] = naive.sessions.events.request,
  ["session.signal"] = naive.sessions.events.signal,
  ["session.moved"] = naive.sessions.events.moved,
  ["session.directory"] = naive.sessions.events.directory_requested,
}

local function route(name, event)
  local stream = impulses[name]
  if stream then return stream:emit(event) end
  naive.defer(0, function()
    if name == "storage.ready" then
      naive.workspace.storage_ready:set(true)
    elseif name == "workspace.start" then
      naive.workspace.started:set(true)
    elseif name == "workspace.focus" then
      naive.state.batch(function()
        naive.workspace.attached:set(event.attached)
        naive.workspace.focused:set(event.focused)
      end)
    elseif name == "backend.options" then
      roles.options_received(event.backend)
    else
      lent.workspace.update(name:sub(9), event)
    end
  end, true)
end
hooks.route = route
lent.route = route

local fields = {
  ["session.start"] = "untitled", ["session.backend_changed"] = "from", ["session.request"] = "request_id",
  ["session.finish"] = "outcome", ["session.directory"] = "cwd", ["session.signal"] = "data",
  ["session.moved"] = "from",
}
local extras = {
  ["session.start"] = "turn_uuid", ["session.finish"] = "turn_uuid", ["session.moved"] = "followed",
}
local more = {
  ["session.moved"] = "from_root",
}
return invoke, function(name, session, value, extra, third)
  local event = { session = session }
  if fields[name] then event[fields[name]] = value end
  if extras[name] then event[extras[name]] = extra end
  if more[name] then event[more[name]] = third end
  route(name, event)
end, hooks
