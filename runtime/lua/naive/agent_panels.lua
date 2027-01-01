local bridge = naive.bridge
local M = {}

---@class Naive.AgentPanelSpec
---@field scheme string URI scheme allowed for this panel, such as `"diff"` or `"epic"`.
---@field description? string Short description shown to agents in `open_panel`.
---@field target? string Optional description of the `target` argument.
---@field resolve? fun(ctx: Naive.AgentContext, target?: string): string Validate arguments on the daemon and return a URI with `scheme`.
---@field open? fun(session: Naive.Session, uri: string) Optional client opener replacing `resources.get_or_create` + `windows.open`.

local panels = {}
local schemes = {}
local tool_spec

local function scheme_of(uri)
  if type(uri) ~= "string" then
    return nil
  end
  return uri:match("^([%a][%w+.-]*):")
end

local function refresh_tool()
  if not tool_spec then
    return
  end
  local names, lines, targets = {}, {}, {}
  for name, entry in pairs(panels) do
    if entry.resolve then
      names[#names + 1] = name
    end
  end
  table.sort(names)
  for _, name in ipairs(names) do
    local entry = panels[name]
    lines[#lines + 1] = name .. ": " .. (entry.description or entry.scheme)
    if entry.target then
      targets[#targets + 1] = name .. " (" .. entry.target .. ")"
    end
  end
  tool_spec.description = "Open a Naive panel beside this conversation without taking focus. Available panels: "
    .. (#lines > 0 and table.concat(lines, " ") or "none registered.")
  local panel_prop = tool_spec.input_schema.properties.panel
  panel_prop.enum = #names > 0 and names or nil
  local target_prop = tool_spec.input_schema.properties.target
  target_prop.description = #targets > 0 and ("Optional panel target: " .. table.concat(targets, "; "))
    or "Optional panel-specific target."
end

---@param name string
---@param spec Naive.AgentPanelSpec
---@return fun() remove
function M.register(name, spec)
  assert(type(name) == "string" and name:match("^[%w_.-]+$"), "invalid panel name")
  assert(type(spec) == "table", "expected panel spec")
  assert(type(spec.scheme) == "string" and spec.scheme:match("^[%a][%w+.-]*$"), "expected a valid URI scheme")
  assert(spec.resolve == nil or type(spec.resolve) == "function", "expected a resolve function")
  assert(spec.open == nil or type(spec.open) == "function", "expected an open function")
  local existing = panels[name]
  local previous_scheme = existing and existing.scheme or nil
  existing = existing or {}
  existing.scheme = spec.scheme
  if spec.description ~= nil then
    assert(type(spec.description) == "string" and spec.description:find("%S"), "expected panel description")
    existing.description = spec.description
  end
  if spec.target ~= nil then
    assert(type(spec.target) == "string" and spec.target:find("%S"), "expected target description")
    existing.target = spec.target
  end
  if spec.resolve ~= nil then
    existing.resolve = spec.resolve
  end
  if spec.open ~= nil then
    existing.open = spec.open
  end
  panels[name] = existing
  if previous_scheme ~= spec.scheme then
    if previous_scheme then
      local count = (schemes[previous_scheme] or 1) - 1
      schemes[previous_scheme] = count > 0 and count or nil
    end
    schemes[spec.scheme] = (schemes[spec.scheme] or 0) + 1
  end
  refresh_tool()
  return function()
    if panels[name] == existing then
      M.remove(name)
    end
  end
end

---@param name string
function M.remove(name)
  local existing = panels[name]
  if not existing then
    return
  end
  panels[name] = nil
  local count = (schemes[existing.scheme] or 1) - 1
  schemes[existing.scheme] = count > 0 and count or nil
  refresh_tool()
end

---@param session_id Naive.SessionId
---@param uri string
---@param panel? string
function M.present(session_id, uri, panel)
  local scheme = assert(scheme_of(uri), "expected a resource URI")
  assert(schemes[scheme], "panel scheme is not registered: " .. scheme)
  local session = naive.sessions.list({ id = session_id })[1]
  if not session then
    return
  end
  local uuid = session.uuid
  naive.defer(0, function()
    bridge.emit("naive.panel.open", { session = uuid, uri = uri, panel = panel })
  end, true)
end

naive.on_daemon(function()
  if tool_spec then
    return
  end
  tool_spec = {
    description = "Open a Naive panel beside this conversation without taking focus.",
    instructions = "Use open_panel only when the user asks to open or view a panel (such as a diff, pull request, or epic), or when presenting a specific review or artifact they asked for. Do not open panels proactively for routine work. Panels open beside the conversation without taking focus.",
    annotations = {
      title = "Open panel",
      read_only = true,
      destructive = false,
      idempotent = true,
      open_world = false,
    },
    input_schema = {
      type = "object",
      required = { "panel" },
      additionalProperties = false,
      properties = {
        panel = { type = "string", description = "Registered panel name to open." },
        target = { type = "string", description = "Optional panel-specific target." },
      },
    },
    run = function(ctx, args)
      for key in pairs(args) do
        assert(key == "panel" or key == "target", "Unknown argument: " .. key)
      end
      assert(type(args.panel) == "string" and args.panel:find("%S"), "Expected panel name")
      assert(
        args.target == nil or (type(args.target) == "string" and args.target:find("%S")),
        "Expected a non-empty target string"
      )
      local entry = assert(
        panels[args.panel] and panels[args.panel].resolve and panels[args.panel],
        "Unknown panel: " .. args.panel
      )
      local uri = assert(entry.resolve(ctx, args.target), "Panel is unavailable")
      assert(scheme_of(uri) == entry.scheme, "Panel resolver returned an unexpected URI scheme")
      M.present(ctx.session, uri, args.panel)
      return { panel = args.panel, uri = uri, opened = true }
    end,
  }
  refresh_tool()
  naive.tools.register("open_panel", tool_spec)
end)

naive.on_client(function()
  local scope = naive.scope("agent_panels", { clear = true, role = "client" })
  scope:defer(bridge.on("naive.panel.open", function(event, host)
    if type(event) ~= "table" or type(event.uri) ~= "string" or type(event.session) ~= "string" then
      return
    end
    local scheme = scheme_of(event.uri)
    if not scheme or not schemes[scheme] then
      return
    end
    local owner
    for _, session in ipairs(naive.sessions.list { uuid = event.session }) do
      if session.host == host then
        owner = session
        break
      end
    end
    if not owner then
      return
    end
    local entry = event.panel and panels[event.panel]
    if entry and entry.scheme == scheme and entry.open then
      pcall(entry.open, owner, event.uri)
      return
    end
    pcall(function()
      local resource = naive.resources.get_or_create { uri = event.uri, session = owner.id }
      naive.windows.open(resource, {
        session = owner.id,
        focus = false,
        origin = "agent",
        reuse = true,
      })
    end)
  end, { host = true }))
end)

return M
