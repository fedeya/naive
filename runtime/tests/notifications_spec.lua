local t = require("test")
local ui = naive.ui

local function render(ms, width)
  return ui.overlays({ width = width or 80, height = 24, elapsed_ms = ms or 0 })
end

t.it("updates in place and ignores stale expirations", function()
  local timers = {}
  naive.defer = function(ms, callback) timers[ms] = callback end
  local toast = ui.toast("Waiting", { duration = 500 })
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
  assert(views[2].view[2] == node)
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
