---@class Naive.Tools
local M = {}
local registry = {}
local names = naive.bridge.shared("naive.tools")

---@param name string
---@param spec Naive.Tool
function M.register(name, spec)
  assert(type(name) == "string" and #name <= 128 and name:match("^[%w_.-]+$"), "invalid tool name")
  assert(type(spec.run) == "function" and type(spec.description) == "string", "expected a tool description and callback")
  assert(not spec.input_schema or spec.input_schema.type == "object", "expected an object schema")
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
---@return boolean
function M.has(name, cwd)
  local where = names.get(name)
  return naive.g.mcp ~= false and where ~= nil and (where == true or where == cwd)
end

function M.program(name)
  return registry[name] and registry[name].program
end

function M.list(cwd)
  local tools = {}
  if naive.g.mcp == false then return tools end
  for name, spec in pairs(registry) do
    if not spec.cwd or spec.cwd == cwd then
      tools[#tools + 1] = {
        name = name, description = spec.description,
        inputSchema = spec.input_schema or { type = "object", properties = {}, additionalProperties = false },
      }
    end
  end
  table.sort(tools, function(a, b) return a.name < b.name end)
  return tools
end

---What instructions, servers and skills receive about a session.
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

---@return table[] tools, string? instructions, table<string, Naive.McpServer>? servers
function M.describe(session, model)
  local ctx = M.context(session, model)
  local tools = M.list(session.cwd)
  local ok, instructions = pcall(naive.instructions.resolve, ctx)
  if not ok then
    naive.mcp.prune(ctx)
    error(instructions, 0)
  end
  return tools, instructions, naive.mcp.prepare(ctx)
end

---@param session? Naive.Session
---@return Naive.AgentContext?
function M.inspect(session)
  if session then
    local model
    for _, option in ipairs(session.options or {}) do
      if option.id == "model" then model = option.value end
    end
    return M.context(session, model)
  end
end

---The context of the session on screen, for the inspectors.
---@return Naive.AgentContext?
function M.active()
  return M.inspect(naive.sessions.list({ active = true })[1])
end

function M.call(session, model, name, args)
  local spec = registry[name]
  assert(naive.g.mcp ~= false and spec, "Unknown Naive tool")
  assert(not spec.cwd or spec.cwd == session.cwd, "Tool unavailable in this directory")
  local result = spec.run(M.context(session, model), args)
  if result == nil then return "OK" end
  return result
end

naive.on_daemon(function()
  naive.bridge.handle("naive.tools.list", function(cwd)
    local tools = {}
    for i, tool in ipairs(M.list(cwd)) do tools[i] = { name = tool.name, description = tool.description } end
    return tools
  end)
  naive.bridge.handle("naive.instructions.resolve", function(args)
    local session = naive.sessions.list({ uuid = args.session })[1]
    return session and naive.instructions.resolve(M.context(session, args.model)) or ""
  end)
end)

function M.show()
  local tools, reason = naive.bridge.call("naive.tools.list", naive.projects.current())
  if not tools then return naive.notify(reason or "No tools") end
  naive.ui.select(tools, {
    header = "Naive MCP tools", empty = "No tools enabled", action = "close",
    format_item = function(tool) return tool.name, tool.description end,
    preview = function(tool) return tool.description end,
  }, function() end)
end

function M.show_instructions()
  local ctx = M.active()
  if not ctx then return naive.notify("Open a session first") end
  local session = naive.sessions.list({ id = ctx.session })[1]
  local text, reason = naive.bridge.call("naive.instructions.resolve", { session = session.uuid, model = ctx.model })
  if not text then return naive.notify(reason or "No instructions") end
  local lines = {}
  for line in text:gmatch("[^\n]+") do lines[#lines + 1] = line end
  naive.ui.select(lines, {
    header = "Naive instructions", empty = "No instructions", action = "close",
    preview = function(line, size) return naive.ui.markdown(line, size.width) end,
  }, function() end)
end

return M
