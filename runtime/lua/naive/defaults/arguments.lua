local pickers = require("naive.pickers")
local projects = require("naive.projects")
local M = {}

local function parse(name, tail)
  local values, start = {}, 1
  while true do
    local key, pos = tail:match("^([^%s,=]+)=()", start)
    if not key then
      key, pos = (name == "agent" and start == 1) and "agent" or nil, start
    end
    local value, stop
    if tail:sub(pos, pos) == '"' then
      value, stop = tail:match('^"([^"]*)"?()', pos)
    else
      value, stop = tail:match("^([^%s,]*)()", pos)
    end
    if key and values[key] then return nil, "Duplicate argument · " .. key end
    if stop > #tail then return values, tail:sub(1, pos - 1), key, value end
    if not key or value == "" then return nil, "Expected key=value" end
    values[key] = value
    start = tail:match("^%s*,?%s*()", stop)
    if start == stop then return nil, "Expected a space or comma" end
  end
end

local function quote(value)
  return value:find("[%s,]") and '"' .. value .. '"' or value
end

---@param host string|false
local function directories(ctx, query, host)
  ctx.cache.hosts = ctx.cache.hosts or {}
  local cache = ctx.cache.hosts[host] or {}
  ctx.cache.hosts[host] = cache
  if query:match("^[~.]") or query:find("/", 1, true) then
    return { { id = query, path = query } }
  end
  if not cache.projects and not cache.loading then
    cache.loading = true
    local synchronous = true
    naive.projects.list(function(items)
      local counts = {}
      for _, item in ipairs(items) do counts[item.name] = (counts[item.name] or 0) + 1 end
      cache.projects = {}
      for _, item in ipairs(items) do
        cache.projects[#cache.projects + 1] = {
          id = item.name, path = item.path, ambiguous = counts[item.name] > 1,
        }
      end
      if not synchronous then ctx.refresh() end
    end, { host = host })
    synchronous = false
  end
  return cache.projects
end

local waiting = setmetatable({}, { __mode = "v" })
function M.install()
  naive.scope("arguments", { clear = true }):on(naive.backends.options_changed, function(backend)
    local refresh = waiting[backend]
    if refresh then refresh() end
  end, { desc = "Refresh command arguments" })
end

---@param host string|false
---@param load boolean Start the agent if it has not listed its options. An action can only start one.
local function catalog(ctx, backend, values, session, host, load)
  waiting[backend] = ctx.refresh
  local options = naive.sessions.options(backend, values, session, { host = host })
  local cache = ctx.cache
  cache.requested = cache.requested or {}
  cache.requested[host] = cache.requested[host] or {}
  if load and #options == 0 and not cache.requested[host][backend] then
    cache.requested[host][backend] = true
    naive.sessions.connect(backend, { host = host })
  end
  return options
end

local function complete(name, tail, ctx)
  local values, prefix, key, query = parse(name, tail)
  if not values then return {}, prefix end
  local new, switch, scratch = name == "new", name == "agent", name == "scratch"
  local directory = name == "shell" or name == "edit" or name == "projects" or name == "move"
  if directory then
    if next(values) or key and key ~= "project" then return {}, "Expected a single project" end
    key = "project"
  end
  local backend, project = values.agent, values.project
  values.agent, values.project = nil, nil
  local hosts = naive.hosts.list()
  local mounted = #hosts > 1 and (new or scratch)
  local host = not new and projects.active_host() or false
  local chosen = mounted and values.host or nil
  if chosen then
    values.host = nil
    host = nil
    for _, entry in ipairs(hosts) do
      if host == nil and chosen == (entry.name or entry.label) then host = entry.name or false end
    end
    if host == nil then return {}, "Unknown computer · " .. chosen end
  end
  local session = switch and naive.windows.session() or nil

  ---Check the other arguments against the computer that will run the session.
  ---@param on string|false
  ---@param load boolean
  ---@return {agents: string[], path?: string, options: Naive.SessionOption[], by_id: table<string, Naive.SessionOption>}?
  ---@return string? reason
  local function resolve(on, load)
    local agents = naive.backends.list(on or nil)
    if backend then
      local known = false
      for _, id in ipairs(agents) do if id == backend then known = true end end
      if not known then return nil, "Unknown agent · " .. backend end
    elseif switch and key ~= "agent" then
      return nil, "Choose an agent first"
    end
    if (project or key == "project") and not (new or directory) then return nil, "Unexpected project" end
    local path
    if project then
      local choices = directories(ctx, project, on)
      if not choices then return nil, "Loading projects…" end
      for _, choice in ipairs(choices) do
        if choice.id == project then
          if choice.ambiguous then return nil, "Ambiguous project · use its path" end
          path = choice.path
        end
      end
      if not path then return nil, "Unknown project · " .. project end
    end
    if session == 0 then return nil, "Open a session first" end

    local options = {}
    if next(values) and key == "agent" then return nil, "Choose the agent before its options" end
    if on and not backend and (next(values) or key and key ~= "agent" and key ~= "project" and key ~= "host") then
      return nil, "Choose an agent first"
    end
    if not backend and not key and not next(values) then
      options = on and {} or naive.sessions.options(naive.g.backend, nil, nil, { host = false })
    elseif next(values) or key ~= "agent" and key ~= "project" and key ~= "host" then
      options = catalog(ctx, backend or naive.g.backend, values, session, on, load)
      if #options == 0 and next(values) then return nil, "The agent has not listed its options yet" end
    end
    local by_id = {}
    for _, option in ipairs(options) do by_id[option.id] = option end
    for id, value in pairs(values) do
      if not by_id[id] or by_id[id].value ~= value then return nil, "Invalid option · " .. id .. "=" .. value end
    end
    return { agents = agents, path = path, options = options, by_id = by_id }
  end

  local items = {}
  local function offer(id, detail, insert, run, current)
    items[#items + 1] = {
      label = id, detail = detail, text = name .. " " .. prefix .. insert, run = run, current = current,
    }
  end
  local function apply(agent, cwd, settings)
    if new and chosen then return pickers.new_session(agent, settings, cwd, host) end
    if new then return pickers.new_session(agent, settings, cwd) end
    if switch then
      if session ~= naive.windows.session() then return naive.notify("Session changed") end
      return pickers.agent(agent, settings)
    end
    if scratch then return projects.scratch(agent, settings, host) end
    pickers[name](cwd)
  end

  if key == "host" and mounted then
    local candidates, exact = {}, false
    for _, entry in ipairs(hosts) do
      local id = entry.name or entry.label
      if naive.fuzzy.match(id, query, { case = "ignore" }) then
        candidates[#candidates + 1] = { id = id, on = entry.name or false }
        exact = exact or id == query
      end
    end
    for _, candidate in ipairs(candidates) do
      local id, on = candidate.id, candidate.on
      local found, reason = resolve(on, id == query or not exact and #candidates == 1)
      if not found and id == query then return {}, reason end
      offer(id, reason or on and "Mounted" or "This computer", quote(id), found and function()
        host, chosen = on, id
        apply(backend, found.path, values)
      end)
    end
    return naive.commands.filter(items, query), "Unknown computer"
  end

  local found, reason = resolve(host, true)
  if not found then
    if mounted and not chosen and not key then offer("host", "Choose computer", "host=") end
    return naive.commands.filter(items, query), reason
  end
  local path, options, by_id = found.path, found.options, found.by_id
  if not key then
    if mounted and not chosen and not next(values) then offer("host", "Choose computer", "host=") end
    if new and not project then offer("project", "Choose project", "project=") end
    if not backend and not next(values) then offer("agent", "Choose agent", "agent=") end
    for _, option in ipairs(options) do
      if not values[option.id] then offer(option.id, option.value, option.id .. "=") end
    end
  elseif key == "agent" and not directory then
    for _, agent in ipairs(found.agents) do
      offer(agent, "Agent", agent, function() apply(agent, path, values) end)
    end
  elseif name == "projects" then
    local list = projects.recent()
    local counts = {}
    local function on(session, text) return session.host and session.host .. ":" .. text or text end
    for _, session in ipairs(list) do
      local id = on(session, session.project)
      counts[id] = (counts[id] or 0) + 1
    end
    for _, session in ipairs(list) do
      local root = on(session, session.root)
      local id = query:find("/", 1, true) and root or on(session, session.project)
      local ambiguous = (counts[id] or 0) > 1
      local run
      if not ambiguous then run = function() naive.sessions.focus(session.id) end end
      offer(id, projects.on(session.root, session.host), quote(ambiguous and root or id), run, session.active)
    end
    return naive.commands.filter(items, query, { paths = query:find("/", 1, true) ~= nil }),
      "No matching open project · use :new"
  elseif key == "project" then
    local choices = directories(ctx, query, host)
    if not choices then return {}, "Loading projects…" end
    for _, choice in ipairs(choices) do
      local run
      if not choice.ambiguous then run = function() apply(backend, choice.path, values) end end
      offer(choice.id, choice.path, quote(choice.ambiguous and choice.path or choice.id), run)
    end
    return naive.commands.filter(items, query, { paths = true }), "No matching project · try a path"
  elseif by_id[key] then
    local option = by_id[key]
    for _, choice in ipairs(option.choices) do
      offer(choice.id, choice.label ~= choice.id and choice.label or choice.detail, quote(choice.id), function()
        values[key] = choice.id
        apply(backend, path, values)
      end, choice.id == option.value)
    end
    return naive.commands.filter(items, query), "No matching value for " .. key
  end
  items = naive.commands.filter(items, query)
  if #items == 0 and #options == 0 and not directory and key ~= "agent" then
    return items, "The agent has not listed its options yet"
  end
  return items, key == "agent" and "Unknown agent" or "Unknown argument"
end

function M.command(name, run, desc)
  return naive.commands.add(name, run, {
    desc = desc, complete = function(tail, ctx) return complete(name, tail, ctx) end,
  })
end

function M.options(tail)
  local items = {}
  for _, option in ipairs(naive.sessions.options()) do
    items[#items + 1] = {
      label = option.id, text = "options " .. option.id, detail = option.label,
      run = function() pickers.options(option.id) end,
    }
  end
  return naive.commands.filter(items, tail), "No matching option"
end

return M
