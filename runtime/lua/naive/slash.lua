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

  ---@class Naive.Slash
  local M = {}

  ---@type {name: string, run: fun(ctx: Naive.SlashContext): boolean?, desc: string, hint?: string, args: boolean|"optional", complete?: fun(ctx: Naive.CompletionQuery, refresh?: fun()): Naive.Suggestion[], string?, boolean?}[]
  local entries = {}

  local session_commands = naive.bridge.shared("slash.session")
  local provider_commands = naive.bridge.shared("slash.provider")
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

  ---List local slash commands and any commands published by the session's agent.
  ---@param session? Naive.Session
  ---@return Naive.SlashEntry[]
  function M.list(session)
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
      local provider_list = provider_commands.get(provider, host)
      local by_name = {}
      if type(provider_list) == "table" then
        for _, cmd in ipairs(provider_list) do
          by_name[cmd.name] = cmd
        end
      end
      local scoped = session.uuid and session_commands.get(session.uuid, host)
      local agent_list
      if type(scoped) == "table" and scoped.provider == provider and type(scoped.commands) == "table" then
        agent_list = scoped.commands
      elseif type(provider_list) == "table" then
        agent_list = provider_list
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
      local needle = naive.str.lower(ctx.query)
      ---@type Naive.Suggestion[], Naive.Suggestion?
      local items, exact = {}, nil
      for _, entry in ipairs(M.list(ctx.session)) do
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
      return items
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
      session_uuids[s.id] = s.uuid
      session_commands.set(s.uuid, { provider = s.provider, commands = normalize(data.commands) })
    end)
    scope:on(naive.sessions.events.deleted, function(event)
      local uuid = session_uuids[event.session_id]
      if uuid then
        session_uuids[event.session_id] = nil
        session_commands.set(uuid, nil)
      end
    end)
    if naive.backends and naive.backends.signal then
      scope:on(naive.backends.signal, function(event)
        local data = event.data
        if type(data) ~= "table" or data.kind ~= "slash_commands" or type(data.commands) ~= "table" then
          return
        end
        provider_commands.set(event.backend, normalize(data.commands))
      end)
    end
  end

  return M
end
