---@class Naive.Tools
local M = {}
local tools = require("naive.tools.registry")
local registry, names = tools.specs, tools.names

local annotation_fields = {
  title = { key = "title", kind = "string" },
  read_only = { key = "readOnlyHint", kind = "boolean" },
  destructive = { key = "destructiveHint", kind = "boolean" },
  idempotent = { key = "idempotentHint", kind = "boolean" },
  open_world = { key = "openWorldHint", kind = "boolean" },
}

local function wire_annotations(spec)
  if spec == nil then return nil end
  assert(type(spec) == "table", "expected a table for tool annotations")
  local out = {}
  for key, value in pairs(spec) do
    local field = assert(annotation_fields[key], "unknown tool annotation: " .. tostring(key))
    assert(type(value) == field.kind and (field.kind ~= "string" or value:find("%S") ~= nil),
      "invalid tool annotation: " .. key)
    out[field.key] = value
  end
  if next(out) then return out end
end

---@param name string
---@param spec Naive.Tool
function M.register(name, spec)
  assert(type(name) == "string" and #name <= 128 and name:match("^[%w_.-]+$"), "invalid tool name")
  assert(type(spec.run) == "function" and type(spec.description) == "string", "expected a tool description and callback")
  assert(not spec.input_schema or spec.input_schema.type == "object", "expected an object schema")
  wire_annotations(spec.annotations)
  if spec.program then
    assert(type(spec.program) == "string" and spec.program:sub(1, 1) == "/", "expected an absolute program path")
    assert(type(spec.cwd) == "string" and spec.cwd:sub(1, 1) == "/", "program tools require an absolute cwd")
  end
  assert(not registry[name], "duplicate tool: " .. name)
  if spec.instructions then
    naive.instructions.add("tool." .. name, function(ctx)
      if not ctx.tools[name] then return end
      if type(spec.instructions) == "function" then return spec.instructions(ctx) end
      return spec.instructions
    end)
  end
  registry[name] = spec
  names.set(name, spec.cwd or true)
end

function M.remove(name)
  if registry[name] then
    naive.instructions.remove("tool." .. name)
    registry[name] = nil
    names.set(name, nil)
  end
end

---Whether agents have a tool, asked from either side of the workspace.
---@param name string
---@param cwd? string Also count the ones of this directory.
---@param host? string Ask about the agents of a mounted host.
---@return boolean
function M.has(name, cwd, host)
  local where = names.get(name, host)
  return naive.g.mcp ~= false and where ~= nil and (where == true or where == cwd)
end

function M.program(name)
  return registry[name] and registry[name].program
end

local function schema(spec)
  return spec.input_schema or { type = "object", properties = {}, additionalProperties = false }
end

function M.list(cwd)
  local tools = {}
  if naive.g.mcp == false then return tools end
  for name, spec in pairs(registry) do
    if not spec.cwd or spec.cwd == cwd then
      tools[#tools + 1] = {
        name = name, description = spec.description,
        inputSchema = schema(spec),
        annotations = wire_annotations(spec.annotations),
      }
    end
  end
  table.sort(tools, function(a, b) return a.name < b.name end)
  return tools
end

---What instructions and skills receive about a session.
---@param session Naive.Session
---@param model? string
---@return Naive.AgentContext
function M.context(session, model)
  local names = {}
  for _, tool in ipairs(M.list(session.cwd)) do names[tool.name] = true end
  return {
    session = session.id, cwd = session.cwd, project = session.project, root = session.root,
    backend = session.provider, model = model, links = session.links, tools = names,
  }
end

function M.describe(session, model)
  return M.list(session.cwd), naive.instructions.resolve(M.context(session, model))
end

---The context of the session on screen, for the inspectors.
---@return Naive.AgentContext?
function M.active()
  local session = naive.sessions.list({ active = true })[1]
  if session then
    local model
    for _, option in ipairs(session.options or {}) do
      if option.id == "model" then model = option.value end
    end
    return M.context(session, model)
  end
end

local function between(value, minimum, maximum)
  return (not minimum or value >= minimum) and (not maximum or value <= maximum)
end

local function matches_type(kind, value)
  if kind == "null" then return value == naive.json.null end
  if kind == "integer" then return math.type(value) == "integer" end
  if kind == "array" or kind == "object" then
    if type(value) ~= "table" then return false end
    local array = naive.json.is_array(value) or type(next(value)) == "number"
    return array == (kind == "array")
  end
  return (kind == "string" or kind == "boolean" or kind == "number") and type(value) == kind
end

local function validate(field, value, name)
  local invalid = "Invalid " .. name
  if type(field) == "boolean" then
    assert(field, invalid)
    return
  end
  if field.enum then
    local found = false
    for _, choice in ipairs(field.enum) do
      if value == choice then found = true break end
    end
    assert(found, invalid)
  end
  local kind = field.type
  if kind == nil then return end
  if type(kind) == "table" then
    local match
    for _, candidate in ipairs(kind) do
      if matches_type(candidate, value) then match = candidate break end
    end
    kind = assert(match, invalid)
  else
    assert(matches_type(kind, value), invalid)
  end
  if kind == "object" then
    for key, item in pairs(value) do
      assert(type(key) == "string", invalid)
      local child = field.properties and field.properties[key]
      if child == nil then
        child = field.additionalProperties
        assert(child ~= false, "Unknown argument: " .. key)
      end
      if child ~= nil then validate(child, item, key) end
    end
    for _, key in ipairs(field.required or {}) do
      assert(value[key] ~= nil, "Expected " .. key)
    end
  elseif kind == "array" then
    assert(between(#value, field.minItems, field.maxItems), invalid)
    local count = 0
    for key, item in pairs(value) do
      assert(math.type(key) == "integer" and between(key, 1, #value), invalid)
      count = count + 1
      if field.items ~= nil then validate(field.items, item, name) end
    end
    assert(count == #value, invalid)
  elseif kind == "string" then
    if field.pattern == "\\S" then assert(value:find("%S"), invalid) end
    if field.minLength or field.maxLength then
      local len = utf8.len(value)
      assert(len and between(len, field.minLength, field.maxLength), invalid)
    end
  elseif kind == "number" or kind == "integer" then
    assert(between(value, field.minimum, field.maximum), invalid)
  end
end

function M.call(session, model, name, args)
  local spec = registry[name]
  assert(naive.g.mcp ~= false and spec, "Unknown Naive tool")
  assert(not spec.cwd or spec.cwd == session.cwd, "Tool unavailable in this directory")
  validate(schema(spec), args, "arguments")
  local result = spec.run(M.context(session, model), args)
  if result == nil then return "OK" end
  return result
end

naive.on_daemon(function()
  local scope = naive.scope("tools.bridge", { clear = true, role = "daemon" })
  scope:defer(naive.bridge.handle("naive.tools.list", function(cwd)
    local tools = {}
    for i, tool in ipairs(M.list(cwd)) do tools[i] = { name = tool.name, description = tool.description } end
    return tools
  end))
  scope:defer(naive.bridge.handle("naive.instructions.resolve", function(args)
    local session = naive.sessions.list({ uuid = args.session })[1]
    return session and naive.instructions.resolve(M.context(session, args.model)) or ""
  end))
end)

function M.show()
  local session = naive.sessions.list({ active = true })[1]
  local tools, reason = naive.bridge.call("naive.tools.list", naive.projects.current(), nil,
    { host = session and session.host })
  if not tools then return naive.notify(reason or "No tools") end
  naive.ui.select(tools, {
    preset = "wide", header = "Naive MCP tools", empty = "No tools enabled", action = "close",
    format_item = function(tool) return tool.name, tool.description end,
    preview = function(tool) return tool.description end,
  }, function() end)
end

function M.show_instructions()
  local ctx = M.active()
  if not ctx then return naive.notify("Open a session first") end
  local session = naive.sessions.list({ id = ctx.session })[1]
  local text, reason = naive.bridge.call("naive.instructions.resolve", { session = session.uuid, model = ctx.model },
    nil, { host = session.host })
  if not text then return naive.notify(reason or "No instructions") end
  local lines = {}
  for line in text:gmatch("[^\n]+") do lines[#lines + 1] = line end
  naive.ui.select(lines, {
    preset = "wide", header = "Naive instructions", empty = "No instructions", action = "close",
    preview = function(line, size) return naive.ui.markdown(line, size.width) end,
  }, function() end)
end

return M
