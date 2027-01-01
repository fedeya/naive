local t = require("test")
local bridge = naive.bridge

t.it("runs what belongs to either side in a single process", function()
  t.eq("combined", naive.role)
  t.eq({ 1, 2 }, {
    naive.on_daemon(function()
      return 1
    end),
    naive.on_client(function()
      return 2
    end),
  })
  assert(not pcall(naive.on_client, "layout"))
end)

t.it("keeps the listeners of both roles in a single process", function()
  local heard = {}
  local demo = naive.hook.new()
  for _, role in ipairs { "daemon", "client" } do
    naive.scope("demo-" .. role, { role = role }):on(demo, function()
      heard[#heard + 1] = role
    end)
  end
  demo:run({})
  t.eq({ "daemon", "client" }, heard)
  assert(not pcall(naive.scope, "demo", { role = "server" }))
end)

t.it("delivers events in order until a listener stops", function()
  local heard = {}
  local stop = bridge.on("demo.event", function(text)
    heard[#heard + 1] = "first " .. text
  end)
  bridge.on("demo.event", function(text)
    heard[#heard + 1] = "second " .. text
  end)
  bridge.emit("demo.event", "a")
  stop()
  stop()
  bridge.emit("demo.event", "b")
  t.eq({ "first a", "second a", "second b" }, heard)
end)

t.it("copies payloads, so that neither side can change the other's", function()
  local kept
  bridge.on("demo.copy", function(value)
    kept = value
  end)
  local sent = { list = { 1, 2 } }
  bridge.emit("demo.copy", sent)
  kept.list[1] = 9
  t.eq({ 1, 2 }, sent.list)
end)

t.it("refuses payloads that could not reach another process", function()
  local loop = {}
  loop.loop = loop
  for _, value in ipairs { print, { fn = print }, loop, { 1, key = 2 }, { [3] = 1 }, 0 / 0, math.huge, "\255" } do
    assert(not pcall(bridge.emit, "demo.bad", value))
  end
end)

t.it("copies binary replies while keeping call arguments and keys textual", function()
  local bytes = "\0\255é\128"
  local source = { list = { bytes, naive.json.null }, nested = { data = bytes } }
  local stop = bridge.handle("demo.binary", function(single)
    return single and bytes or source
  end)
  assert(bridge.call("demo.binary", true) == bytes)
  local result = bridge.call("demo.binary")
  assert(result.list[1] == bytes and result.list[2] == naive.json.null and result.nested.data == bytes)
  result.list[1] = "changed"
  assert(source.list[1] == bytes)
  assert(not pcall(bridge.call, "demo.binary", bytes))
  stop()
  local remove = bridge.handle("demo.key", function() return { [bytes] = "invalid" } end)
  local value, reason = bridge.call("demo.key")
  assert(value == nil and reason:find("text keys"))
  remove()
end)

t.it("answers calls with a value or a reason", function()
  local stop = bridge.handle("demo.half", function(n)
    if n % 2 == 1 then
      return nil, "Odd"
    end
    return n // 2
  end)
  assert(not pcall(bridge.handle, "demo.half", function() end))
  t.eq(4, (bridge.call("demo.half", 8)))
  t.eq({ nil, "Odd" }, { bridge.call("demo.half", 3) })
  local got
  bridge.call("demo.half", 6, function(result)
    got = result
  end)
  t.eq(3, got)
  local _, reason = bridge.call("demo.half", "text")
  assert(reason:find("arithmetic", 1, true) or reason:find("number", 1, true), reason)
  stop()
  t.eq("Nothing answers demo.half", select(2, bridge.call("demo.half", 8)))
end)

t.it("checks local session focus by uuid in a single process", function()
  local sessions = { here = { active = true }, away = { active = false } }
  naive.sessions.list = function(opts)
    return { sessions[opts.uuid] }
  end
  t.eq(true, bridge.focused("here"))
  t.eq(false, bridge.focused("away"))
  t.eq(false, bridge.focused("missing"))
end)

t.it("clears all shared keys before notifying about each removal once", function()
  local removed, state = {}
  state = bridge.shared("demo.dispose", function(key, value)
    if value == nil then
      t.eq(nil, state.get("one"))
      t.eq(nil, state.get("two"))
      removed[key] = (removed[key] or 0) + 1
    end
  end)
  state.set("one", 1)
  state.set("two", 2)
  state.dispose()
  state.dispose()
  t.eq({ one = 1, two = 1 }, removed)
end)

t.it("shares state that only changes through set", function()
  local changes = {}
  local state = bridge.shared("demo.state", function(key, value)
    changes[#changes + 1] = { key, value }
  end)
  state.set("url", { open = true })
  state.set(7, "seven")
  state.set(7, nil)
  t.eq({ open = true }, state.get("url"))
  t.eq(nil, state.get(7))
  t.eq({ { "url", { open = true } }, { 7, "seven" }, { 7 } }, changes)
end)

t.it("retires shared keys and prevents writes after disposal", function()
  local state = bridge.shared("demo.retire")
  state.set("key", 1)
  state.dispose()
  state.dispose()
  t.eq(nil, state.get("key"))
  assert(not pcall(state.set, "key", 2))
end)

t.it("uses the local disk and programs for the host in a single process", function()
  naive.system = function(command, opts)
    return { code = 0, stdout = command[1] .. opts.cwd }
  end
  naive.fs.read = function(path)
    return "text of " .. path
  end
  t.eq("git/work", naive.host.system({ "git" }, { cwd = "/work" }).stdout)
  t.eq("text of /a", naive.host.read("/a"))
  assert(not naive.host.remote)
  assert(not pcall(naive.host.system, { "git" }, { on_stdout = print }))
end)

t.it("tells which tools agents have", function()
  naive.tools.register("demo", { description = "Demo", run = function() end })
  naive.tools.register("here", { description = "Demo", program = "/bin/x", cwd = "/work", run = function() end })
  t.eq(
    { true, false, true, false },
    { naive.tools.has("demo"), naive.tools.has("here"), naive.tools.has("here", "/work"), naive.tools.has("gone") }
  )
  naive.tools.remove("demo")
  assert(not naive.tools.has("demo"))
  naive.g.mcp = false
  assert(not naive.tools.has("here", "/work"))
end)

t.it("keeps an approval pending when its view is unknown", function()
  local session = { id = 1, uuid = "s1", status = "preparing" }
  naive.sessions.list = function()
    return { session }
  end
  local choice
  naive.task._invoke(function()
    choice = naive.checkouts.approval(session, "Trust?", { { id = "yes", label = "Yes" } }, { view = "missing" })
  end)
  local item = naive.checkouts.pending(session)
  assert(not pcall(item.open))
  t.eq(item, naive.checkouts.pending(session))
  item.open(1)
  t.eq({ "yes", nil }, { choice, naive.checkouts.pending(session) })
end)

t.it("observes a single key even before it exists and on disposal", function()
  local shared, seen = bridge.shared("demo.observe"), {}
  local stop = naive.state.effect(function()
    table.insert(seen, shared.get("k") or "missing")
  end)
  shared.set("other", 5)
  shared.set("k", 7)
  shared.set("k", 7)
  shared.dispose()
  stop()
  t.eq({"missing", 7, "missing"}, seen)
end)
