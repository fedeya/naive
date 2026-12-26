-- Stop can outlive the click that launched a dialog or scheduled a timer.
for _, how in ipairs({ "direct", "defer", "confirm" }) do
  local app = naive.headless.new({ width = 100, height = 24 })
  app:open("/work/project")
  app:lua(([[
    local how = %q
    naive.transcript.footer = function(ctx)
      if not ctx.interrupt then return end
      local stop = naive.ui.span("Stop run")
      stop.on_click = function()
        if how == "defer" then
          naive.defer(20, ctx.interrupt)
        elseif how == "direct" or naive.ui.select({ "Yes", "No" }, {}) == "Yes" then
          ctx.interrupt()
        end
      end
      return { { stop } }
    end
  ]]):format(how))
  app:submit("first")
  app:feed("<Esc>")
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local x = line:find("Stop run", 1, true)
    if x then app:click(utf8.len(line:sub(1, x - 1)), y); break end
    y = y + 1
  end
  if how == "confirm" then
    assert(app:screen():find("Yes", 1, true))
    app:feed("<CR>")
  end
  app:wait(60)
  app:lua('assert(naive.sessions.list()[1].status == "interrupted", "' .. how .. '")')
end

-- A published Stop still targets its original run. An invalid row must
-- never publish a saved action, even after the footer renders successfully.
local turns = naive.headless.new()
turns:open("/work/project")
turns:lua([[
  naive.transcript.footer = function(ctx)
    if not ctx.interrupt then return end
    if invalid then
      failed = ctx.interrupt
      if invalid == "empty" then return {} end
      return { { { text = false } } }
    end
    first = first or ctx.interrupt
    return { "Stop" }
  end
]])
turns:submit("first")
turns:notify("reply", { session = 1, text = "Finished" })
turns:submit("second")
turns:lua("first()")
turns:lua('assert(naive.sessions.list()[1].status == "working")')
for _, invalid in ipairs({ "empty", "bad span" }) do
  turns:lua(("failed, invalid = nil, %q"):format(invalid))
  if invalid == "bad span" then assert(turns:screen():find("Lua ·", 1, true)) end
  turns:lua("invalid = nil")
  turns:lua("failed()")
  turns:lua('assert(naive.sessions.list()[1].status == "working")')
end

-- A redraw before the timer fires must not strand a paused reader.
local reader = naive.headless.new({ width = 96, height = 22 })
reader:open("/work/project")
reader:lua([[
  naive.transcript.footer = function(ctx)
    if not ctx.follow then return { "Live output" } end
    saved = saved or ctx.follow
    return { "Reading history" }
  end
]])
reader:submit("Explain the change")
reader:notify("reply", { session = 1, text = ("Line of the reply\n\n"):rep(80) })
reader:feed("<Esc><C-k>gg")
assert(reader:screen():find("Reading history", 1, true))
reader:lua("naive.defer(20, saved)")
reader:wait(60)
assert(reader:screen():find("Live output", 1, true))
