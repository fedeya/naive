local retry_policy = require("naive.remote.retry")
local store = require("naive.remote.store")

return function(M, shared)
  local ui = naive.ui
  local delays, permanent = retry_policy.delays, retry_policy.permanent
  local load = store.load
  local save = store.save
  local unique = store.unique
  local default_port = shared.default_port
  local options = shared.options
  local transports = shared.transports
  local transport = shared.transport
  local fail = shared.fail
  local guarded = shared.guarded

  local function route(computer, auto)
    local value = transport(computer.transport).connect(computer.address, computer.port, auto)
    if auto and value == nil then
      return
    end
    return require("naive.remote.route")(value, "transport " .. computer.transport)
  end

  ---@param computer Naive.RemoteComputer
  local function open(computer)
    local command = { naive.executable }
    for _, arg in ipairs(naive.config_args or {}) do
      table.insert(command, arg)
    end
    table.insert(command, "connect")
    table.insert(command, "--")
    table.insert(command, computer.name)
    local reason
    local result = naive.system(command, {
      cwd = ".",
      foreground = true,
      on_stderr = function(lines)
        for _, line in ipairs(lines) do
          if line:find("%S") then
            reason = line:gsub("^naive: ", "")
          end
        end
      end,
    })
    if result.error or result.code ~= 0 then
      fail(result.error or reason or "Disconnected from " .. computer.name)
    end
  end

  ---The mounted computers by name.
  ---@return string[]
  local function mounted()
    local names = {}
    for _, host in ipairs(naive.hosts.list()) do
      names[#names + 1] = host.name
    end
    return names
  end

  ---@param name string
  local function is_mounted(name)
    for _, other in ipairs(mounted()) do
      if other == name then
        return true
      end
    end
    return false
  end

  ---@param name string
  ---@return Naive.Session[]
  local function sessions_on(name)
    local list = {}
    for _, session in ipairs(naive.sessions.list()) do
      if session.host == name then
        list[#list + 1] = session
      end
    end
    return list
  end

  ---Go to the session that was on view last in a mounted computer, or start one.
  ---@param name string
  local function visit(name)
    local best
    for _, session in ipairs(sessions_on(name)) do
      if
        not best
        or session.visited > best.visited
        or (session.visited == best.visited and session.updated_at > best.updated_at)
      then
        best = session
      end
    end
    if best then
      return naive.sessions.focus(best.id)
    end
    require("naive.pickers").new_session(nil, nil, nil, name)
  end

  local mounts, failures = {}, {}
  local stable_seconds = 20

  local function persist(computer, wanted)
    save(function(saved)
      saved.mounted[computer.key] = wanted
    end)
  end

  local function cancel(state)
    if state.timer then
      naive.cancel_timer(state.timer)
      state.timer = nil
    end
    if state.notice then
      state.notice:close()
      state.notice = nil
    end
  end

  local dial
  local function schedule(state, delay)
    local function retry()
      if mounts[state.computer.name] == state and state.timer == retry then
        state.timer = nil
        dial(state)
      end
    end
    state.timer = retry
    naive.defer(delay, retry)
  end

  local function lost(state, reason)
    local computer = state.computer
    local name = computer.name
    if mounts[name] ~= state then
      return
    end
    cancel(state)
    state.dialing = false
    failures[computer.key] = tostring(reason or "Disconnected")
    if not state.saved or permanent(reason) then
      mounts[name] = nil
      if state.saved then
        persist(computer, nil)
      end
      return fail(name .. " · " .. failures[computer.key])
    end
    if state.connected_at then
      if os.time() - state.connected_at >= stable_seconds then
        state.step = 0
      end
      state.connected_at = nil
      local message = "Disconnected from " .. name .. ", reconnecting…"
      naive.notify(message, { height = naive.str.width(message) > 48 and 2 or 1 })
    end
    state.step = math.min(state.step + 1, #delays)
    schedule(state, delays[state.step])
  end

  local function saved_pairing(computer)
    local saved = load()
    for _, current in ipairs(saved.computers) do
      if current.key == computer.key and current.name == computer.name then
        return current, saved.mounted[computer.key]
      end
    end
  end

  dial = function(state, explicit)
    local computer = state.computer
    local name = computer.name
    local ok, reason = pcall(function()
      if state.saved then
        local wanted
        computer, wanted = saved_pairing(computer)
        if not computer or not (wanted or explicit) then
          failures[state.computer.key], mounts[name] = nil, nil
          return
        end
        state.computer = computer
        if not wanted then
          state.saved, state.step, failures[computer.key] = false, 0, nil
        end
      end
      if not state.saved then
        state.notice = naive.notify("Connecting to " .. name, { kind = "loading" })
      end
      local target = route(computer)
      if mounts[name] ~= state then
        return
      end
      target.name, target.key = name, computer.key
      state.dialing = true
      naive.hosts.connect(
        target,
        guarded(function(connected, error)
          if mounts[name] ~= state then
            return
          end
          if not connected then
            return lost(state, error)
          end
          cancel(state)
          state.dialing, state.connected_at = false, os.time()
          failures[computer.key] = nil
          if state.saved then
            return
          end
          state.saved = true
          persist(computer, true)
          local count = #sessions_on(name)
          local detail = count == 0 and "use :new to start a session there"
            or count .. (count == 1 and " session" or " sessions")
          naive.notify("Connected to " .. name .. " · " .. detail, { kind = "success" })
        end)
      )
    end)
    if not ok then
      lost(state, reason)
    end
  end

  local function mount(computer, saved)
    local name = computer.name
    local previous = mounts[name]
    if previous then
      if not previous.timer then
        return naive.notify("Already connecting to " .. name)
      end
      cancel(previous)
      return dial(previous, not saved)
    end
    local state = { computer = computer, saved = saved, step = 0 }
    mounts[name] = state
    if saved then
      schedule(state, 0)
    else
      dial(state)
    end
  end

  local function restore_mounts()
    if naive.role ~= "client" or naive.host.remote then
      return
    end
    local group = naive.scope("remote.mounts", { clear = true, role = "client" })
    local function disconnect()
      for _, state in pairs(mounts) do
        cancel(state)
      end
      mounts = {}
    end
    group:defer(disconnect)
    group:watch(
      naive.bridge.connected,
      guarded(function(connected)
        if not connected then
          return disconnect()
        end
        local saved = load()
        for _, computer in ipairs(saved.computers) do
          if saved.mounted[computer.key] and not is_mounted(computer.name) then
            mount(computer, true)
          end
        end
      end),
      { immediate = true }
    )
    group:watch(
      naive.hosts.connections,
      guarded(function(current, previous)
        for name in pairs(previous) do
          local state = mounts[name]
          if not current[name] and state and state.connected_at then
            lost(state, naive.hosts.last_error(name))
          end
        end
      end)
    )
  end

  local function status(name)
    if is_mounted(name) then
      return "mounted"
    end
    local state = mounts[name]
    if state then
      return state.saved and "reconnecting…" or "connecting…"
    end
    return "paired"
  end

  local function detail(computer)
    local reason = failures[computer.key]
    local label = status(computer.name)
    if not reason or not mounts[computer.name] then
      label = label .. " · " .. computer.transport
    end
    if reason then
      return label .. " · " .. reason:gsub("%c", " ")
    end
    return label
  end

  ---Only a client of the daemon can hold several computers. A standalone window
  ---hands its terminal to the other one instead.
  ---@param computer Naive.RemoteComputer
  local function attach(computer)
    if naive.role ~= "client" then
      return open(computer)
    end
    if is_mounted(computer.name) then
      return visit(computer.name)
    end
    return mount(computer)
  end

  ---Take a computer out of the workspace, or stop connecting to it.
  ---@param name string
  local function leave(name)
    local state = mounts[name]
    mounts[name] = nil
    if state then
      failures[state.computer.key] = nil
      cancel(state)
    end
    if is_mounted(name) or state and state.dialing then
      naive.hosts.disconnect(name)
    end
  end

  ---@param name string
  local function detach(name)
    local state = mounts[name]
    leave(name)
    if state and state.saved then
      persist(state.computer, nil)
    end
    naive.notify((is_mounted(name) and "Disconnected from " or "Stopped connecting to ") .. name)
  end

  ---The computers that `:disconnect` can leave, including those still connecting.
  ---@return string[]
  local function attached()
    local names = mounted()
    for name in pairs(mounts) do
      if not is_mounted(name) then
        names[#names + 1] = name
      end
    end
    table.sort(names)
    return names
  end

  local function remember(computer)
    save(function(saved)
      local taken = {}
      for i = #saved.computers, 1, -1 do
        local other = saved.computers[i]
        if other.key == computer.key then
          computer.name = other.name
          table.remove(saved.computers, i)
        end
        taken[other.name] = other.key ~= computer.key
      end
      computer.name = unique(computer.name, taken)
      table.insert(saved.computers, computer)
    end)
  end

  ---@param host {address: string, transport: string, port: integer, label: string}
  local function enroll(host, code)
    local auto = code == nil
    local invitation = route(host, auto)
    if not invitation then
      return
    end
    invitation.code, invitation.name = code, options.name
    local command = { naive.executable, "remote", "pair" }
    if auto then
      command[4] = "--auto"
    end
    local result = naive.system(command, {
      cwd = "/",
      stdin = naive.json.encode(invitation),
      timeout = 30000,
    })
    local paired = result.code == 0 and naive.json.decode(result.stdout)
    if not paired then
      local reason = result.error or result.stderr:match("^naive: (.-)%s*$") or "Could not pair"
      if auto and reason == "Pairing code required" then
        return
      end
      error(reason, 0)
    end
    local computer = {
      name = paired.name:gsub("%s+", "-"),
      key = paired.key,
      transport = host.transport,
      address = host.address,
      port = host.port,
    }
    remember(computer)
    return computer
  end

  local function pair(host)
    if options.auto_pair and transport(host.transport).authorize then
      local notice = naive.notify("Pairing with " .. naive.str.truncate(host.label, 40) .. "…", { kind = "loading" })
      local ok, computer = pcall(enroll, host)
      notice:close()
      if not ok then
        error(computer, 0)
      end
      if computer then
        naive.notify("Paired with " .. computer.name, { kind = "success" })
        return attach(computer)
      end
    end
    local code = ui.input("Code that :share shows on " .. naive.str.truncate(host.label, 40))
    if code and code:find("%S") then
      attach(enroll(host, code))
    end
  end

  local function parse(text)
    local name, rest = text:match("^([%w_-]+):(.+)$")
    if not (name and transports[name]) then
      name, rest = options.transport, text
    end
    local address, port = rest:match("^([^:]+):(%d+)$")
    return {
      transport = name,
      address = address or rest,
      port = tonumber(port) or default_port,
      label = address or rest,
    }
  end

  local function known(text)
    local host = parse(text)
    local computers = M.computers()
    for _, computer in ipairs(computers) do
      if computer.name == text then
        return computer
      end
    end
    for _, computer in ipairs(computers) do
      if computer.transport == host.transport and computer.address == host.address and computer.port == host.port then
        return computer
      end
    end
  end

  function M.resolve(input)
    local ok, result = pcall(function()
      local args = naive.json.decode(input)
      local computer = known(args.host)
      if not computer then
        if type(args.code) ~= "string" then
          return { prompt = true }
        end
        computer = enroll(parse(args.host), args.code)
      end
      local target = route(computer)
      target.name, target.key = computer.name, computer.key
      return target
    end)
    return naive.json.encode(ok and result or { error = tostring(result) })
  end

  local function forget(computer)
    failures[computer.key] = nil
    save(function(saved)
      for i = #saved.computers, 1, -1 do
        if saved.computers[i].key == computer.key then
          table.remove(saved.computers, i)
          saved.mounted[computer.key] = nil
        end
      end
    end)
    leave(computer.name)
    naive.notify("Forgot " .. computer.name .. " · it still allows this computer until you remove it there")
  end

  local function choose()
    local items, seen = {}, {}
    for _, computer in ipairs(M.computers()) do
      local item = {
        computer = computer,
        label = computer.name,
        mounted = is_mounted(computer.name),
        detail = detail(computer),
      }
      items[#items + 1] = item
      seen[computer.transport .. ":" .. computer.address] = item
    end
    local problem
    local source = transports[options.transport]
    if source and source.hosts then
      local ok, hosts = pcall(source.hosts)
      if not ok then
        problem, hosts = hosts, {}
      end
      table.sort(hosts, function(a, b)
        if a.online ~= b.online then
          return a.online == true
        end
        return a.name < b.name
      end)
      for _, host in ipairs(hosts) do
        local known = seen[options.transport .. ":" .. host.address]
        local offline = host.online == false and " · offline" or ""
        if known then
          if not known.mounted and not failures[known.computer.key] then
            known.detail = known.detail .. offline
          end
        else
          items[#items + 1] = {
            label = host.name,
            detail = "not paired" .. offline,
            host = { transport = options.transport, address = host.address, port = default_port, label = host.name },
          }
        end
      end
    end
    if #items == 0 and problem then
      error(problem, 0)
    end
    local item = ui.select(items, {
      preset = "select",
      header = "Connect",
      action = "connect",
      empty = "Run :share on the other computer first",
      format_item = function(item)
        return item.label, item.detail, item.mounted
      end,
      actions = {
        {
          key = "<C-d>",
          desc = "disconnect",
          run = function(item)
            if item.computer and (is_mounted(item.label) or mounts[item.label]) then
              detach(item.label)
            else
              naive.notify("Not connected to " .. item.label)
            end
          end,
        },
        {
          key = "<C-x>",
          desc = "forget",
          run = function(item)
            if item.computer then
              forget(item.computer)
            else
              naive.notify("Not paired yet")
            end
          end,
        },
      },
    })
    if item and item.computer then
      return attach(item.computer)
    end
    if item then
      return pair(item.host)
    end
  end

  ---Show the sessions of another computer next to yours, pairing with it the first
  ---time. For a connected one, go to its last session. A standalone window opens
  ---the other computer in this terminal instead.
  ---@param text? string Name of a paired computer, or [transport:]address[:port]
  M.connect = guarded(function(text)
    if not naive.executable then
      error("Cannot find the Naive executable", 0)
    end
    if naive.host.remote then
      error("Return to your local workspace to connect", 0)
    end
    if not text or not text:find("%S") then
      return choose()
    end
    text = text:match("^%s*(.-)%s*$")
    local computer = known(text)
    if computer then
      return attach(computer)
    end
    return pair(parse(text))
  end)

  ---Take the sessions of another computer out of this workspace. They keep running there.
  ---@param text? string Name of a connected computer. Without it, the only one, or a choice.
  M.disconnect = guarded(function(text)
    local name = text and text:match("^%s*(.-)%s*$") or ""
    local names = attached()
    if name ~= "" then
      for _, other in ipairs(names) do
        if other == name then
          return detach(name)
        end
      end
      error("Not connected to " .. name, 0)
    end
    if #names == 0 then
      return naive.notify("No other computer is connected")
    end
    local choice = names[1]
    if names[2] then
      choice = ui.select(names, { preset = "select", header = "Disconnect", action = "disconnect" })
    end
    if choice then
      detach(choice)
    end
  end)

  ---@type Naive.CommandComplete
  function M.complete(tail)
    local items = {}
    for _, computer in ipairs(M.computers()) do
      if computer.name:sub(1, #tail) == tail then
        items[#items + 1] = {
          label = computer.name,
          detail = detail(computer),
          text = "connect " .. computer.name,
          run = function()
            M.connect(computer.name)
          end,
        }
      end
    end
    if tail:find("%S") and not (items[1] and items[1].label == tail) then
      items[#items + 1] = {
        label = tail,
        detail = "Pair with this address",
        text = "connect " .. tail,
        run = function()
          M.connect(tail)
        end,
      }
    end
    return items, "Type the address that :share shows on the other computer"
  end

  ---@type Naive.CommandComplete
  function M.complete_disconnect(tail)
    local items = {}
    for _, name in ipairs(attached()) do
      if name:sub(1, #tail) == tail then
        items[#items + 1] = {
          label = name,
          text = "disconnect " .. name,
          run = function()
            M.disconnect(name)
          end,
        }
      end
    end
    return items, "No other computer is connected"
  end

  local dialog

  local function call(action, key)
    local result, reason = naive.bridge.call("naive.remote.share", { action = action, key = key })
    if reason then
      error(reason, 0)
    end
    return result
  end

  local function invite()
    local invitation = call("invite")
    local code, address = invitation.code, invitation.address
    local function copy(text)
      return function()
        naive.clipboard.write(text)
        naive.notify("Copied")
      end
    end
    local offset, last = 0, 0
    local function scroll(step)
      offset = math.max(0, math.min(last, offset + step))
    end
    local function down()
      scroll(1)
    end
    local function up()
      scroll(-1)
    end
    dialog = {
      mode = "normal",
      keys = {
        n = {
          ["<Esc>"] = ui.close,
          q = ui.close,
          y = copy(code),
          c = copy(":connect " .. address),
          j = down,
          k = up,
          ["<Down>"] = down,
          ["<Up>"] = up,
        },
      },
      render = function(ctx)
        local command = "  :connect " .. address
        local width = math.min(ctx.width, math.max(64, naive.str.width(command) + 4))
        local columns = math.max(1, width - 4)
        local function contents(spaced)
          local lines, rows = {}, 0
          for _, line in ipairs {
            { "On the other computer, run" },
            { command, "accent" },
            {
              invitation.auto and "Your transport can approve pairing. Otherwise use this code."
                or "Enter this code on the other computer.",
            },
            { "  " .. code .. "  ·  single use, 10 minutes", "accent", true },
            { "That computer will be able to do everything you can do here.", "muted" },
          } do
            if spaced and rows > 0 then
              lines[#lines + 1], rows = "", rows + 1
            end
            lines[#lines + 1] = { ui.span(table.unpack(line)) }
            rows = rows + math.max(1, #ui.markdown(line[1], columns), math.ceil(naive.str.width(line[1]) / columns))
          end
          return lines, rows
        end
        local lines, rows = contents(true)
        if rows + 2 > ctx.height then
          lines, rows = contents(false)
        end
        local hints = { { "y", "copy code" }, { "c", "copy command" }, { "Esc", "close" } }
        if rows + 2 > ctx.height then
          table.insert(hints, 1, { "j/k", "scroll" })
        end
        local view = ui.card.float(ctx, {
          ui.text(lines, { wrap = true, offset = math.min(offset, last), on_scroll = scroll }),
          width = width,
          rows = rows,
          inset = true,
          title = "Connect a computer",
          hints = hints,
        })
        last = math.max(0, rows - view.rows)
        return view
      end,
    }
    ui.float(dialog)
  end

  local function devices()
    local list = call("devices")
    local device = ui.select(list, {
      preset = "dropdown",
      header = "Computers that can connect",
      empty = "No paired computers",
      action = "remove",
      format_item = function(item)
        return item.name,
          (item.connected and "connected · " or "") .. "paired " .. os.date("%Y-%m-%d %H:%M", item.paired)
      end,
    })
    if not device then
      return
    end
    if
      ui.select(
        { "Cancel", "Remove access" },
        { preset = "select", header = "Remove " .. device.name .. "?", action = "confirm" }
      ) ~= "Remove access"
    then
      return
    end
    local result = call("revoke", device.key)
    local message = "Blocked the key for " .. device.name .. "." .. (result.hint and " " .. result.hint or "")
    naive.notify(message, { height = math.ceil(naive.str.width(message) / 48) })
  end

  local function disconnect_everybody()
    call("stop")
    naive.notify("Other computers can no longer connect")
  end

  M.share = guarded(function()
    if naive.host.remote then
      error("Sharing is only available on the local computer", 0)
    end
    local status = call("status")
    if not status then
      return invite()
    end
    local items = status == "retrying" and { { "Retry sharing", "Try now", invite } }
      or {
        { "Connect a computer", "Show a code", invite },
        { "Paired computers", "See or remove them", devices },
      }
    items[#items + 1] = { "Stop sharing", "Disconnect everybody", disconnect_everybody }
    local choice = ui.select(items, {
      preset = "select",
      header = "Share",
      action = "choose",
      format_item = function(item)
        return item[1], item[2]
      end,
    })
    if choice then
      choice[3]()
    end
  end)

  return function()
    restore_mounts()
    local scope = naive.scope("remote", { clear = true, role = "client" })
    scope:defer(naive.bridge.on("naive.remote.paired", function()
      if dialog and ui.is_open(dialog) then
        ui.close()
      end
      dialog = nil
    end))
  end
end
