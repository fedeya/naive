local t = require("test")
local transcript = naive.transcript
local views = transcript.views
local ui = naive.ui

t.describe("Transcript verbosity", function()
  t.it("completes and validates the setting before opening a session", function(app)
    app:feed(":")
    app:filter("set ver")
    app:feed("<Tab>")
    local dialog = app:dialog()
    t.eq("set verbosity=", dialog.text)
    assert(dialog.rows[1]:find("● full"))
    app:filter("set verbosity=bad")
    app:feed("<CR>")
    assert(app:dialog().rows[1]:find("No matching value"))
    t.eq(views.full, transcript.render)
    app:filter("set verbosity compact")
    app:feed("<CR>")
    t.eq(nil, app:dialog())
    t.eq(views.compact, transcript.render)

    app:open("/a")
    for _, step in ipairs { { "compact", "minimal" }, { "minimal", "full" } } do
      app:feed(":")
      app:filter("set verbosity=")
      local choices = table.concat(app:dialog().rows, "\n")
      assert(choices:find("● " .. step[1], 1, true), choices)
      app:filter("set verbosity=" .. step[2])
      app:feed("<CR>")
      t.eq(nil, app:dialog())
      t.eq(views[step[2]], transcript.render)
    end
  end)

  t.it("restores a custom projection after switching views", function(app)
    local function custom() return {} end
    transcript.render = custom
    for _, view in ipairs { "compact", "custom" } do
      app:feed(":")
      app:filter("set verbosity=" .. view)
      app:feed("<CR>")
      t.eq(nil, app:dialog())
      t.eq(view == "custom" and custom or views.compact, transcript.render)
    end
  end)
end)

local prompt = { id = "prompt", kind = "prompt", status = "completed" }
local command = { id = "a", kind = "command", status = "completed" }
local tool = { id = "b", kind = "tool", status = "completed" }
local message = { id = "reply", kind = "message", status = "completed" }
local running = { id = "c", kind = "command", status = "running" }
local failed = { id = "d", kind = "tool", status = "failed" }

t.it("compact folds adjacent successful calls and keeps the first call's key as the group grows", function()
  local turn = { prompt = prompt, items = { command, tool } }
  local children = { ui.item(command), ui.item(tool) }
  t.eq({
    ui.item(prompt),
    ui.fold { key = "calls:a", summary = "2 tool calls", children = children },
  }, views.compact(turn))
  local extra = { id = "e", kind = "command", status = "completed" }
  table.insert(turn.items, extra)
  table.insert(children, ui.item(extra))
  t.eq({
    ui.item(prompt),
    ui.fold { key = "calls:a", summary = "3 tool calls", children = children },
  }, views.compact(turn))
end)

t.it("compact keeps single calls separate across messages and unfinished or failed calls", function()
  for _, separator in ipairs { message, running, failed } do
    local turn = { prompt = prompt, items = { command, separator, tool } }
    t.eq({ ui.item(prompt), ui.item(command), ui.item(separator), ui.item(tool) }, views.compact(turn))
  end
end)

t.it("minimal hides completed activity but keeps prompts, messages and non-completed calls", function()
  local followup = { id = "followup", kind = "prompt", status = "completed" }
  local thinking = { id = "thought", kind = "thinking", status = "completed" }
  local turn = { prompt = prompt, items = { thinking, command, failed, message, followup, tool, running } }
  t.eq({
    ui.item(prompt), ui.item(failed), ui.item(message), ui.item(followup), ui.item(running),
  }, views.minimal(turn))
end)
