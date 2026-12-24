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
  local toast = ui.toast("Waiting", { duration = 500 })
  render()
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
  timers[3500]()
  toast:close()
  toast:update("Too late")
  t.eq(nil, render())
end)

t.it("stacks UI nodes and clips long labels by cells", function()
  ui.toast("Old")
  ui.toast("Middle")
  local node = ui.column { height = 2, ui.text("Review"), ui.text("3 files") }
  ui.toast(node, { width = 12 })
  local last = ui.toast(("界"):rep(40))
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
  naive.group("github"):clear()
  naive.group("sounds"):clear()
  naive.defer = function(ms, callback) if ms == 0 then callback() end end
  local session = { id = 1, title = "Review parser", active = false }
  for _, outcome in ipairs({ "failed", "interrupted", "completed" }) do
    naive.emit("session.finish", { session = session, outcome = outcome })
  end
  local views = render()
  t.eq(1, #views)
  t.eq("Agent finished · Review parser", views[1].view[2].text)
end)

t.it("starts expiry on display and brings updated work to the front", function()
  local timers = {}
  naive.defer = function(ms, callback) timers[ms] = callback end
  local job = ui.toast("Checking", { kind = "loading" })
  for i = 1, 3 do ui.toast("Task " .. i, { duration = 0 }) end
  job:update("Build failed", { kind = "error", duration = 500 })
  local notifications = require("naive.notifications")
  t.eq(nil, notifications.render({ dialog = true }, 1))
  t.eq(nil, timers[500])
  t.eq("Build failed", render()[1].view[2].text)
  timers[500]()
  t.eq("Task 3", render()[1].view[2].text)
end)

t.it("resolves fractional notification sizes once on resize", function()
  ui.toast(ui.text("Ready", { width = 0.5, height = 0.25 }))
  local first = render(0, 80)[1]
  t.eq(44, first.width)
  t.eq(6, first.height)
  t.eq(nil, first.view[2].width)
  t.eq(24, render(0, 40)[1].width)
end)
