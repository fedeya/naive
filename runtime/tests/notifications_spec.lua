local t = require("test")
local ui = naive.ui

local function render(ms, width)
  local views, delay = {}, nil
  local ctx = { width = width or 80, height = 24, elapsed_ms = ms or 0 }
  for i = 1, 3 do
    local view, redraw = require("naive.notifications").render(ctx, i)
    if not view then break end
    views[i], delay = view, redraw or delay
  end
  if #views > 0 then return views, delay end
end

t.it("updates in place and ignores stale expirations", function()
  local timers = {}
  naive.defer = function(ms, callback) timers[ms] = callback end
  local toast = naive.notify("Waiting", { duration = 500 })
  render()
  timers[0]()
  toast:update("Working", { kind = "loading" })
  timers[500]()
  local first, delay = render()
  local next_frame = render(delay)
  t.eq(1, #first)
  assert(first[1].view[1].text[1][1].text ~= next_frame[1].view[1].text[1][1].text)
  toast:update("Done", { kind = "success" })
  local done, idle = render()
  t.eq(nil, idle)
  t.eq("Done", done[1].view[2].text)
  timers[0]()
  timers[3500]()
  toast:close()
  toast:update("Too late")
  t.eq(nil, render())
end)

t.it("stacks UI nodes and clips long labels by cells", function()
  naive.notify("Old")
  naive.notify("Middle")
  local node = ui.column { height = 2, ui.text("Review"), ui.text("3 files") }
  naive.notify(node, { width = 12 })
  local last = naive.notify(("界"):rep(40))
  local views = render(0, 24)
  t.eq(3, #views)
  t.eq(2, views[2].height)
  t.eq(node[1], views[2].view[2][1])
  t.eq(2, node.height)
  assert(views[1].y + views[1].height <= views[2].y)
  assert(naive.str.width(views[1].view[2].text) <= 18)
  last:close()
  t.eq("Old", render()[3].view[2].text)
end)

t.it("identifies completed background turns and ignores interruptions", function()
  naive.scope("github", { clear = true }):close()
  naive.sessions.list = function() return {} end
  naive.scope("delegation", { clear = true }):close()
  naive.scope("schedules", { clear = true }):close()
  naive.scope("sounds", { clear = true }):close()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local session = { id = 1, title = "Review parser", active = false }
  for _, outcome in ipairs({ "failed", "interrupted", "completed" }) do
    t.host.route("session.finish", { session = session, outcome = outcome })
  end
  local views = render()
  t.eq(1, #views)
  t.eq("Agent finished · Review parser", views[1].view[2].text)
end)

t.it("waits silently for background work to finish", function()
  naive.sessions.list = function() return {} end
  naive.scope("delegation", { clear = true }):close()
  naive.scope("schedules", { clear = true }):close()
  naive.scope("github", { clear = true }):close()
  naive.scope("sounds", { clear = true }):close()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local session = { id = 1, title = "Review parser", active = false, background = 1 }
  t.host.route("session.finish", { session = session, outcome = "completed" })
  t.eq(nil, render())
  session.background = 0
  t.host.route("session.background", { session = session })
  t.eq("Agent finished · Review parser", render()[1].view[2].text)
end)

t.it("keeps subagent results silent even after a report", function()
  naive.sessions.list = function() return {} end
  naive.scope("delegation", { clear = true }):close()
  naive.scope("schedules", { clear = true }):close()
  naive.scope("github", { clear = true }):close()
  naive.scope("sounds", { clear = true }):close()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local delegated = {}
  naive.scope("spec"):on(naive.sessions.events.idle, function(event) delegated[#delegated + 1] = event.delegated end)
  local session = { id = 1, title = "Review parser", active = false, background = 0, links = { ["naive:report"] = "pending" } }
  local function finish() t.host.route("session.finish", { session = session, outcome = "completed" }) end
  finish()
  session.background = 1
  finish()
  session.links["naive:report"], session.background = "sent", 0
  t.host.route("session.background", { session = session })
  t.eq(nil, render())
  session.parent, session.links["naive:subagent"] = 2, "spawn"
  finish()
  t.eq(nil, render())
  session.parent, session.links = nil, {}
  finish()
  t.eq("Agent finished · Review parser", render()[1].view[2].text)
  t.eq({ true, true, false, false }, delegated)
end)

t.it("starts expiry on display and brings updated work to the front", function()
  local timers = {}
  naive.defer = function(ms, callback) timers[ms] = callback end
  local job = naive.notify("Checking", { kind = "loading" })
  for i = 1, 3 do naive.notify("Task " .. i, { duration = 0 }) end
  job:update("Build failed", { kind = "error", duration = 500 })
  local notifications = require("naive.notifications")
  t.eq(nil, notifications.render({ dialog = true }, 1))
  t.eq(nil, timers[500])
  t.eq("Build failed", render()[1].view[2].text)
  timers[0]()
  timers[500]()
  t.eq("Task 3", render()[1].view[2].text)
end)

t.it("resolves fractional notification sizes once on resize", function()
  naive.notify(ui.text("Ready", { width = 0.5, height = 0.25 }))
  local first = render(0, 80)[1]
  t.eq(44, first.width)
  t.eq(6, first.height)
  t.eq(nil, first.view[2].width)
  t.eq(24, render(0, 40)[1].width)
end)

t.it("uses the installed provider for commands and agent completions", function(app)
  naive.scope("github", { clear = true }):close()
  naive.sessions.list = function() return {} end
  naive.scope("delegation", { clear = true }):close()
  naive.scope("schedules", { clear = true }):close()
  naive.scope("sounds", { clear = true }):close()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local seen = {}
  naive.notify = function(content, opts)
    seen[#seen + 1] = { content, opts and opts.kind }
  end
  app:feed(":")
  app:filter("sounds")
  app:feed("<CR>")
  t.host.route("session.finish", { session = { id = 1, active = true }, outcome = "completed" })
  t.eq({ { "Agent sounds off" }, { "Agent finished", "success" } }, seen)
  t.eq(nil, render())
end)

t.it("commits multiple messages together and drops failed action output", function(app)
  app:feed(":")
  app:filter([[lua naive.notify("first"); naive.notify("second")]])
  app:feed("<CR>")
  local views = render()
  t.eq("second", views[1].view[2].text)
  t.eq("first", views[2].view[2].text)
  app:feed(":")
  app:filter([[lua naive.notify("discard"); error("failed")]])
  app:feed("<CR>")
  t.eq("second", render()[1].view[2].text)
end)

t.it("shows what a background program reports and skips the focused one", function()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local function notify(focused, title, body)
    t.host.route("terminal.notification", {
      terminal = { id = 1, visible = true, focused = focused }, title = title, body = body,
    })
  end
  notify(true, "", "Seen already")
  notify(false, "", "")
  t.eq(nil, render())
  notify(false, "cargo", "Build finished")
  t.eq("cargo · Build finished", render()[1].view[2].text)
end)

t.it("drops a pending idle announcement on revision change and daemon scope clear", function()
  for _, name in ipairs { "delegation", "schedules", "github", "sounds", "notifications" } do
    naive.scope(name, { clear = true }):close()
  end
  local session = { id = 1, uuid = "one", background = 1, links = {} }
  local stub <close> = t.stub(naive.sessions, { list = t.session_list({ session }) })
  local timers <close> = t.stub(naive, { defer = function(ms, fn) if ms == 0 then fn() end end })
  local turns = {}
  naive.sessions.events.idle:on(function(event) turns[#turns + 1] = event.turn_uuid end)
  local function finish(turn)
    session.background = 1
    t.host.route("session.finish", { session = session, outcome = "completed", turn_uuid = turn })
  end
  local function drain()
    session.background = 0
    t.host.route("session.background", { session = session })
  end
  finish("replaced")
  t.host.route("session.start", { session = session })
  drain()
  finish("completed")
  drain()
  finish("cleared")
  naive.scope("idle", { clear = true }):close()
  drain()
  t.eq({ "completed" }, turns)
end)
