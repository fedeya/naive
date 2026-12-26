-- Commands and saved steps use the same registry. Only trusted plugin code
-- selects the backend. A JSON fixture supplies data, never a module to load.
local M = { actions = {}, backend = "naive.preview.backend" }

local function dimensions(size)
  local w, h = size:match("^(%d+)x(%d+)$")
  assert(w, "expected WIDTHxHEIGHT")
  return tonumber(w), tonumber(h)
end

local reserved = {
  run = true, watch = true, smoke = true, input = true, actions = true,
  fixture = true, replay = true,
    cell = cell, inspect = true, screen = true, save = true,
  reload = true, start = true, lua = true, perf = true,
}

function M.register(name, fields, description, run)
  assert(name:match("^[a-z][a-z0-9_]*$") and not reserved[name], "invalid preview action " .. name)
  M.actions[name] = { fields = fields, description = description, run = run }
end

function M.field_type(key)
  if key == "x" or key == "y" or key == "to_x" or key == "to_y" or key == "ms" then return "integer" end
  return "string"
end

function M.validate(fields, args)
  local expected = {}
  for _, key in ipairs(fields) do
    expected[key] = true
    local v = args[key]
    if M.field_type(key) == "integer" then
      assert(math.type(v) == "integer" and v >= 0, "invalid " .. key)
    else
      assert(type(v) == "string", "invalid " .. key)
    end
    if key == "size" then dimensions(v) end
  end
  for key in pairs(args) do assert(expected[key], "unexpected argument " .. key) end
end

M.register("keys", { "keys" }, "Press keys such as <leader>s, <Esc> or <CR>.",
  function(app, a) app:feed(a.keys) end)
M.register("type", { "text" }, "Type literal text into the preview.",
  function(app, a) app:type(a.text) end)
M.register("resize", { "size" }, "Resize to WIDTHxHEIGHT.",
  function(app, a) app:resize(dimensions(a.size)) end)
M.register("click", { "x", "y" }, "Click a zero-based preview cell.",
  function(app, a) app:click(a.x, a.y) end)
M.register("drag", { "x", "y", "to_x", "to_y" }, "Drag between two preview cells to select text.",
  function(app, a) app:drag(a.x, a.y, a.to_x, a.to_y) end)
M.register("scroll", { "x", "y", "direction" }, "Scroll up or down at a preview cell.",
  function(app, a) app:scroll(a.x, a.y, a.direction) end)
M.register("wait", { "ms" }, "Wait up to 5000 ms for a delayed action.",
  function(app, a) app:wait(a.ms) end)
for name, description in pairs({
  agent = "Simulate a running subagent.",
  reply = "Finish a simulated turn with a message.",
  error = "Fail a simulated turn.",
  approval = "Request approval in a simulated turn.",
}) do
  M.register(name, { "text" }, description, function(app, a)
    app:notify(name, { session = app:inspect().session, text = a.text })
  end)
end

function M.defaults()
  if naive.recording then return { size = "160x45" } end
  return { size = "100x30", projects = { "/work/alpha", "/work/beta", "/work/gamma" } }
end

function M.seed(app, session)
  local null = naive.json and naive.json.null
  assert(type(session.path) == "string", "expected session path")
  for key, value in pairs(session) do
    assert(key == "path" or key == "prompt" or key == "reply" or key == "error" or key == "approval",
      "unknown session field " .. key)
    assert(value == null or type(value) == "string", "invalid session " .. key)
  end
  local result
  for _, name in ipairs({ "reply", "error", "approval" }) do
    if session[name] and session[name] ~= null then
      assert(not result and type(session.prompt) == "string", "Use one result per prompt")
      result = name
    end
  end
  app:open(session.path)
  if session.prompt and session.prompt ~= null then app:submit(session.prompt) end
  if result then M.actions[result].run(app, { text = session[result] }) end
end

function M.replay(state, cell)
  local width, height = dimensions(state.size)
  local app = naive.headless.new({
    width = width, height = height, projects = state.projects, backend = M.backend, replay = true,
  })
  if naive.recording then
    assert(not state.sessions, "A session replay only accepts size and input steps")
  elseif not state.sessions or #state.sessions == 0 then
    app:picker()
  end
  for _, session in ipairs(state.sessions or {}) do M.seed(app, session) end
  for _, step in ipairs(state.steps or {}) do
    local name, fields = next(step)
    assert(name and not next(step, name), "expected one action per step")
    if name == "input" then
      app:input(fields)
    else
      local action = assert(M.actions[name], "unknown action " .. name)
      assert(type(fields) == "table", "expected action arguments")
      M.validate(action.fields, fields)
      action.run(app, fields)
    end
  end
  return app
end

local function parse(name, args)
  local action = assert(M.actions[name], "unknown preview command " .. name)
  assert(#args == #action.fields, "expected " .. table.concat(action.fields, " "))
  local fields = {}
  for i, key in ipairs(action.fields) do
    local value = args[i]
    if M.field_type(key) == "integer" then
      assert(value:match("^%d+$"), "invalid " .. key)
      value = tonumber(value)
    end
    fields[key] = value
  end
  return { [name] = fields }
end

local function help()
  local rows = { "start [--size WIDTHxHEIGHT]", "fixture JSON", "replay FILE", "save",
    "--session UUID    Read local history in a separate preview.",
    "perf [--text] [--count N] [--budget MS] [ACTION ARGS...]",
    "screen [--svg|--native]", "inspect", "reload", "watch", "run FILE", "lua CODE    Run once in the preview UI and print results and screen." }
  for name, action in pairs(M.actions) do
    rows[#rows + 1] = name .. " " .. table.concat(action.fields, " ") .. "    " .. action.description
  end
  table.sort(rows)
  return table.concat(rows, "\n")
end

M.svg = require("naive.preview.svg")

-- Only a session viewer keeps its controller between events. Invalidate its
-- in-memory client if a separate command replaced the saved steps.
local previous, current

function M.execute(command, args, saved, input)
  local json = naive.json
  local state = M.defaults()
  local step, benchmark
  if command == "start" then
    if #args == 1 and args[1]:match("^%-%-size=") then
      state.size = args[1]:sub(8)
    elseif #args > 0 then
      assert(#args == 2 and args[1] == "--size", "expected --size WIDTHxHEIGHT")
      state.size = args[2]
    end
    saved = nil
  elseif command == "fixture" then
    assert(#args == 1, "expected scenario JSON")
    saved = args[1]
  elseif command == "replay" then
    assert(#args == 1, "expected scenario file")
    local file <close> = assert(io.open(args[1], "r"))
    saved = assert(file:read("a"))
  elseif command == "screen" then
    assert(#args == 0 or (#args == 1 and (args[1] == "--svg" or args[1] == "--native")),
      "expected screen [--svg|--native]")
  elseif command == "perf" then
    benchmark = require("naive.preview.perf").options(args, parse)
  elseif command == "lua" then
    assert(#args == 1, "expected lua CODE")
  elseif command == "input" then
    step = { input = assert(input, "expected a viewer event") }
  elseif command == "save" or command == "inspect" or command == "reload" or command == "actions" then
    assert(#args == 0, "unexpected arguments")
    if command == "actions" then saved = nil end
  else
    step = parse(command, args)
  end
  local resume = command == "input" and current and saved == previous
  if saved then
    local data = assert(json.decode(saved))
    assert(type(data) == "table" and not json.is_array(data), "expected a scenario object")
    for key, value in pairs(data) do
      assert(state[key] ~= nil or key == "sessions" or key == "steps", "unknown scenario field " .. key)
      if key == "projects" or key == "sessions" or key == "steps" then
        assert(json.is_array(value), "expected array for " .. key)
      end
      state[key] = value
    end
  end
  if step then
    state.steps = state.steps or {}
    table.insert(state.steps, step)
  end
  local native = command == "screen" and args[1] == "--native" or benchmark and benchmark.native
  local app
  if resume then
    app = current
    app:input(input)
  else
    app = M.replay(state, native and { 9, 18 } or naive.viewer_cell)
  end
  if naive.recording then
    current, previous = app, saved
    if command == "input" or command == "reload" then
      previous = json.encode(state)
      return app, app:screen(), previous
    end
  end
  if benchmark then
    return app, json.encode(require("naive.preview.perf").run(app, benchmark, M.actions))
  end
  if command == "lua" then
    local output = app:lua(args[1])
    return app, (output ~= "" and output .. "\n" or "") .. app:screen()
  end
  if command == "inspect" then return app, json.encode(app:inspect()) end
  if command == "save" then return app, json.encode(state) end
  if command == "actions" then return app, help() end
  if command == "screen" then return app, args[1] and M.svg(app, native) or app:screen() end
  return app, app:screen(), json.encode(state)
end

return M
