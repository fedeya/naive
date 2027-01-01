return function()
  ---@class Naive.SlashContext
  ---@field session Naive.SessionId Active session ID.
  ---@field args string Argument text after the command name, with leading whitespace removed.
  ---@field text string Complete draft text submitted.

  ---@class Naive.SlashEntry
  ---@field name string Command name without a leading `/`.
  ---@field desc string Short single-line description.
  ---@field hint? string Optional argument hint.
  ---@field kind "local"|"agent"
  ---@field source? string Provider name for agent commands.

  ---@class Naive.SlashOptions
  ---@field desc? string Short description.
  ---@field hint? string Optional argument hint.
  ---@field args? boolean|"optional" Whether the command accepts arguments.
  ---@field complete? fun(ctx: Naive.CompletionQuery, refresh?: fun()): Naive.Suggestion[], string?, boolean?

  ---@class Naive.SlashDiscoveryContext
  ---@field provider string Backend ID.
  ---@field cwd string Working directory of the session.
  ---@field host? string Remote host name, or nil for the local machine.

  ---@alias Naive.SlashProvider fun(ctx: Naive.SlashDiscoveryContext, done: fun(commands?: table[]))

  ---@class Naive.Slash
  local M = {}

  ---@type {name: string, run: fun(ctx: Naive.SlashContext): boolean?, desc: string, hint?: string, args: boolean|"optional", complete?: fun(ctx: Naive.CompletionQuery, refresh?: fun()): Naive.Suggestion[], string?, boolean?}[]
  local entries = {}

  local session_commands = naive.bridge.shared("slash.session")
  local cwd_commands = naive.bridge.shared("slash.cwd")
  ---@type table<integer, string>
  local session_uuids = {}

  ---@param text unknown
  ---@param max? integer
  ---@return string
  local function clean_text(text, max)
    if type(text) ~= "string" then
      return ""
    end
    local line = text:gsub("%s+", " "):match("^%s*(.-)%s*$") or ""
    if max and #line > max then
      local cut = utf8.offset(line, 0, max) or max
      line = line:sub(1, math.max(1, cut - 1)):gsub("%s+$", "") .. "…"
    end
    return line
  end

  ---@param raw unknown
  ---@return {name: string, desc: string, hint?: string}[]
  local function normalize(raw)
    local list, seen = {}, {}
    if type(raw) ~= "table" then
      return list
    end
    for _, item in ipairs(raw) do
      local name, desc, hint
      if type(item) == "string" then
        name, desc = item, ""
      elseif type(item) == "table" and type(item.name) == "string" then
        name = item.name
        desc = clean_text(item.desc or item.description, 160)
        local raw_hint =
          clean_text(item.hint or item.argumentHint or (type(item.input) == "table" and item.input.hint), 80)
        if raw_hint ~= "" then
          hint = raw_hint
        end
      end
      if name then
        name = name:gsub("^/+", "")
        if name ~= "" and not name:find("%s") and not seen[name] then
          seen[name] = true
          list[#list + 1] = { name = name, desc = desc or "", hint = hint }
        end
      end
    end
    return list
  end

  ---@param list {name: string, desc: string, hint?: string}[]
  ---@return boolean
  local function has_descriptions(list)
    for _, item in ipairs(list) do
      if item.desc ~= "" or item.hint ~= nil then
        return true
      end
    end
    return false
  end

  ---@param provider string
  ---@param cwd? string
  ---@return string?
  local function cwd_key(provider, cwd)
    if type(cwd) ~= "string" or cwd == "" then
      return nil
    end
    return provider .. "\n" .. cwd
  end

  ---@param session? Naive.Session
  ---@param fallback_cwd? string
  ---@return string?
  local function session_cwd(session, fallback_cwd)
    if type(fallback_cwd) == "string" and fallback_cwd ~= "" then
      return fallback_cwd
    end
    if type(session) ~= "table" then
      return nil
    end
    local cwd = session.ready and session.cwd or session.root or session.cwd
    if type(cwd) == "string" and cwd ~= "" then
      return cwd
    end
  end

  ---@param host? string
  ---@param provider string
  ---@param cwd string
  ---@return string
  local function discovery_key(host, provider, cwd)
    return (host or "") .. "\0" .. provider .. "\0" .. cwd
  end

  ---@param ctx Naive.SlashDiscoveryContext
  ---@param done fun(commands?: table[])
  local function discover_claude(ctx, done)
    local init = naive.json.encode {
      type = "control_request",
      request_id = "init",
      request = { subtype = "initialize" },
    } .. "\n"
    naive.host.system({
      "claude",
      "-p",
      "--input-format",
      "stream-json",
      "--output-format",
      "stream-json",
      "--verbose",
      "--no-session-persistence",
      "--strict-mcp-config",
      "--setting-sources",
      "user,project,local",
      "--settings",
      '{"disableAllHooks":true}',
    }, {
      cwd = ctx.cwd,
      host = ctx.host,
      stdin = init,
      timeout = 10000,
    }, function(result)
      if result.error or type(result.stdout) ~= "string" or result.stdout == "" then
        return done(nil)
      end
      for line in result.stdout:gmatch("[^\r\n]+") do
        local ok, msg = pcall(naive.json.decode, line)
        if ok and type(msg) == "table" and msg.type == "control_response" and type(msg.response) == "table" then
          local payload = msg.response.response
          if type(payload) == "table" and type(payload.commands) == "table" then
            return done(payload.commands)
          end
        end
      end
      done(nil)
    end)
  end

  ---@type table<string, Naive.SlashProvider>
  local providers = {
    claude = discover_claude,
  }

  ---@type table<string, {id: integer, key: string, ctx: Naive.SlashDiscoveryContext, commands?: table[], started: boolean, pending: boolean, waiting: fun()[], expire: fun()}>
  local discovered = {}
  local next_discovery = 0

  ---@param backend string
  local function clear_discovered(backend)
    for key, entry in pairs(discovered) do
      if entry.ctx.provider == backend then
        discovered[key] = nil
      end
    end
  end

  ---Register, replace or disable (`fn == nil`) background slash-command discovery for a backend.
  ---@param backend string
  ---@param fn? Naive.SlashProvider
  ---@return fun() remove
  function M.provider(backend, fn)
    assert(type(backend) == "string" and backend ~= "", "expected a backend name")
    assert(fn == nil or type(fn) == "function", "expected a slash provider callback or nil")
    local previous = providers[backend]
    providers[backend] = fn
    clear_discovered(backend)
    return function()
      if providers[backend] == fn then
        providers[backend] = previous
        clear_discovered(backend)
      end
    end
  end

  local function finish_discovery(entry, raw)
    entry.pending = false
    if raw ~= nil then
      entry.commands = normalize(raw)
    end
    local waiting = entry.waiting
    entry.waiting = {}
    naive.defer(raw ~= nil and 300000 or 15000, entry.expire)
    for _, update in ipairs(waiting) do
      update()
    end
    if naive.role ~= "daemon" and naive.ui and naive.ui.redraw then
      naive.ui.redraw()
    end
  end

  local request_discovery = naive.role ~= "daemon"
      and naive.ui
      and naive.ui.loader
      and naive.ui.loader(function(_, entry)
        if entry.started then
          return
        end
        entry.started = true
        local provider = providers[entry.ctx.provider]
        if not provider then
          return finish_discovery(entry, nil)
        end
        local settled = false
        local ok = pcall(provider, entry.ctx, function(raw)
          if settled then
            return
          end
          settled = true
          finish_discovery(entry, raw)
        end)
        if not ok and not settled then
          settled = true
          finish_discovery(entry, nil)
        end
      end)
    or nil

  ---@param session? Naive.Session
  ---@param fallback_cwd? string
  ---@param refresh? fun()
  ---@return boolean pending
  local function ensure_discovered(session, fallback_cwd, refresh)
    if not request_discovery or type(session) ~= "table" or type(session.provider) ~= "string" then
      return false
    end
    if not providers[session.provider] then
      return false
    end
    local cwd = session_cwd(session, fallback_cwd)
    if not cwd then
      return false
    end
    local key = discovery_key(session.host, session.provider, cwd)
    local entry = discovered[key]
    if not entry then
      next_discovery = next_discovery + 1
      entry = {
        id = next_discovery,
        key = key,
        ctx = { provider = session.provider, cwd = cwd, host = session.host },
        started = false,
        pending = true,
        waiting = {},
        expire = function()
          if discovered[key] == entry then
            discovered[key] = nil
          end
        end,
      }
      discovered[key] = entry
    end
    if entry.pending and refresh then
      entry.waiting[#entry.waiting + 1] = refresh
    end
    if not entry.started then
      request_discovery(entry.id, entry)
    end
    return entry.pending
  end

  ---Warm the background slash-command cache for a session outside rendering.
  ---@param session Naive.Session
  function M.warm(session)
    ensure_discovered(session)
  end

  ---@param name string
  local function find_local(name)
    for _, entry in ipairs(entries) do
      if entry.name == name then
        return entry
      end
    end
  end

  ---Register a local slash command handled by Naive in the prompt composer.
  ---@param name string
  ---@param run fun(ctx: Naive.SlashContext): boolean?
  ---@param opts? string|Naive.SlashOptions
  ---@return fun() remove
  function M.add(name, run, opts)
    local desc = opts
    if type(opts) == "table" then
      desc = opts.desc
    end
    assert(desc == nil or type(desc) == "string", "expected a slash command description")
    assert(type(name) == "string" and name:match("^[%a][%w_.:-]*$"), "expected a slash command name")
    assert(type(run) == "function", "expected a slash command callback")
    assert(not find_local(name), "duplicate slash command: " .. name)
    local options = type(opts) == "table" and opts or {}
    assert(options.hint == nil or type(options.hint) == "string", "expected a slash command hint")
    assert(options.complete == nil or type(options.complete) == "function", "expected a slash command completer")
    assert(
      options.args == nil or type(options.args) == "boolean" or options.args == "optional",
      "expected args to be boolean or 'optional'"
    )
    local entry = {
      name = name,
      run = run,
      desc = desc or "",
      hint = options.hint,
      args = options.args or false,
      complete = options.complete,
    }
    entries[#entries + 1] = entry
    return function()
      for i, item in ipairs(entries) do
        if item == entry then
          table.remove(entries, i)
          break
        end
      end
    end
  end

  ---Remove a registered local slash command by name.
  ---@param name string
  ---@return boolean removed
  function M.remove(name)
    for i, item in ipairs(entries) do
      if item.name == name then
        table.remove(entries, i)
        return true
      end
    end
    return false
  end

  ---List local slash commands and any commands known for the session's agent.
  ---@param session? Naive.Session
  ---@param fallback_cwd? string
  ---@return Naive.SlashEntry[]
  function M.list(session, fallback_cwd)
    ---@type Naive.SlashEntry[], table<string, true>
    local items, seen = {}, {}
    for _, entry in ipairs(entries) do
      seen[entry.name] = true
      items[#items + 1] = {
        name = entry.name,
        desc = entry.desc,
        hint = entry.hint,
        kind = "local",
      }
    end
    if type(session) == "table" and type(session.provider) == "string" then
      local provider = session.provider
      local host = session.host
      local cwd = session_cwd(session, fallback_cwd)
      local ckey = cwd_key(provider, cwd)
      local cached_cwd = ckey and cwd_commands.get(ckey, host)
      local warm = cwd and discovered[discovery_key(host, provider, cwd)]
      local warm_list = warm and warm.commands or nil

      local by_name = {}
      local function merge_meta(source_list)
        if type(source_list) ~= "table" then
          return
        end
        for _, cmd in ipairs(source_list) do
          local prev = by_name[cmd.name]
          if not prev or (prev.desc == "" and cmd.desc ~= "") or (not prev.hint and cmd.hint) then
            by_name[cmd.name] = {
              name = cmd.name,
              desc = cmd.desc ~= "" and cmd.desc or (prev and prev.desc or ""),
              hint = cmd.hint or (prev and prev.hint),
            }
          end
        end
      end
      merge_meta(cached_cwd)
      merge_meta(warm_list)

      local scoped = session.uuid and session_commands.get(session.uuid, host)
      local agent_list
      if type(scoped) == "table" and scoped.provider == provider and type(scoped.commands) == "table" then
        agent_list = scoped.commands
      elseif type(warm_list) == "table" and #warm_list > 0 then
        agent_list = warm_list
      elseif type(cached_cwd) == "table" then
        agent_list = cached_cwd
      end
      if agent_list then
        for _, cmd in ipairs(agent_list) do
          if not seen[cmd.name] then
            seen[cmd.name] = true
            local base = by_name[cmd.name]
            local desc = cmd.desc ~= "" and cmd.desc or (base and base.desc or "")
            local hint = cmd.hint or (base and base.hint)
            items[#items + 1] = {
              name = cmd.name,
              desc = desc,
              hint = hint,
              kind = "agent",
              source = provider,
            }
          end
        end
      end
    end
    return items
  end

  ---Handle a submitted prompt if it invokes a local slash command.
  ---Returns `"consume"` when the composer should clear the draft, `true` when
  ---handled while keeping/managing the draft, or `false` to send to the agent.
  ---@param session_id Naive.SessionId
  ---@param text string
  ---@return "consume"|boolean
  function M.submit(session_id, text)
    if type(text) ~= "string" or text:sub(1, 1) ~= "/" then
      return false
    end
    local name, rest = text:match("^/(%S+)(.*)$")
    if not name then
      return false
    end
    local entry = find_local(name)
    if not entry then
      return false
    end
    local args = rest:gsub("^%s+", "")
    if entry.args == false and args ~= "" then
      return false
    end
    local handled = entry.run { session = session_id, args = args, text = text }
    if handled == false then
      return true
    end
    return "consume"
  end

  ---@type Naive.CompletionSource
  M.source = {
    name = "slash",
    trigger = "/",
    scope = "start",
    complete = function(ctx, refresh)
      if ctx.query:find("\n", 1, true) then
        return {}
      end
      local name, tail = ctx.query:match("^(%S+)%s+(.*)$")
      if name then
        local entry = find_local(name)
        if entry and entry.complete then
          local arg_ctx = setmetatable({ query = tail, trigger = "/" .. name .. " " }, { __index = ctx })
          return entry.complete(arg_ctx, refresh)
        end
        return {}
      end
      if ctx.query:find("/", 1, true) then
        return {}
      end
      local pending = ensure_discovered(ctx.session, ctx.cwd, refresh)
      local needle = naive.str.lower(ctx.query)
      ---@type Naive.Suggestion[], Naive.Suggestion?
      local items, exact = {}, nil
      for _, entry in ipairs(M.list(ctx.session, ctx.cwd)) do
        local lower = naive.str.lower(entry.name)
        if lower:sub(1, #needle) == needle then
          local local_cmd = entry.kind == "local" and find_local(entry.name) or nil
          local space = (
            local_cmd and (local_cmd.args == true or local_cmd.args == "optional" or local_cmd.complete ~= nil)
          ) or (entry.kind == "agent" and entry.hint ~= nil)
          local detail = entry.desc
          if detail == "" then
            detail = entry.hint or (entry.source and (entry.source .. " command") or "")
          end
          local suggestion = {
            label = "/" .. entry.name,
            insert = "/" .. entry.name .. (space and " " or ""),
            detail = detail,
          }
          if not exact and lower == needle then
            exact = suggestion
          else
            items[#items + 1] = suggestion
          end
        end
      end
      if exact then
        table.insert(items, 1, exact)
      end
      return items, nil, pending
    end,
  }

  function M._bind()
    local scope = naive.scope("slash.signals", { clear = true, role = "daemon" })
    scope:on(naive.sessions.events.signal, function(event)
      local s, data = event.session, event.data
      if type(data) ~= "table" or data.kind ~= "slash_commands" or type(data.commands) ~= "table" then
        return
      end
      if not s.busy and s.conversation_provider ~= nil and s.provider ~= s.conversation_provider then
        return
      end
      local list = normalize(data.commands)
      session_uuids[s.id] = s.uuid
      session_commands.set(s.uuid, { provider = s.provider, commands = list })
      local ckey = cwd_key(s.provider, session_cwd(s))
      if ckey and #list > 0 then
        local existing = cwd_commands.get(ckey)
        if type(existing) ~= "table" or #existing == 0 or has_descriptions(list) or not has_descriptions(existing) then
          cwd_commands.set(ckey, list)
        end
      end
    end)
    scope:on(naive.sessions.events.deleted, function(event)
      local uuid = session_uuids[event.session_id]
      if uuid then
        session_uuids[event.session_id] = nil
        session_commands.set(uuid, nil)
      end
    end)
  end

  return M
end
