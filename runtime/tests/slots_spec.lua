local t = require("test")
local ui = naive.ui

-- Reports of failed entries run as separate actions.
local queue = {}
naive.defer = function(ms, callback)
  if ms == 0 then queue[#queue + 1] = callback end
end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)

---@param app TestApp
---@return string
local function screen(app, width)
  local text = {}
  for _, pane in ipairs(app:panes(width or 100, 30)) do
    for _, part in ipairs(pane.spans or {}) do text[#text + 1] = part.text end
    for _, line in ipairs(pane.lines or {}) do text[#text + 1] = line end
  end
  return table.concat(text, "\n")
end

t.describe("Slots", function()
  t.it("runs entries by order and name, and a new entry replaces its namesake", function()
    local slot = ui.slot("spec.order")
    assert(slot == ui.slot("spec.order") and slot ~= ui.slot("spec.other"))
    slot:add("late", function() return "late" end, { order = 90 })
    slot:add("b", function() return "b" end)
    slot:add("a", function() return "a" end)
    slot:add("first", function() return "first" end, { order = 1 })
    slot:add("silent", function() end, { order = 2 })
    t.eq({ "first", "silent", "a", "b", "late" }, slot:names())
    t.eq({ "first", "a", "b", "late" }, slot:collect())
    -- A replacement stays in place unless it asks for another one.
    slot:add("late", function(x) return "again " .. x end)
    t.eq({ "first", "a", "b", "again x" }, slot:collect("x"))
    slot:add("late", function() return "early" end, { order = 0 })
    t.eq("early", slot:collect()[1])
    t.eq(true, slot:remove("late"))
    t.eq(false, slot:remove("late"))
    t.eq({ "first", "a", "b" }, slot:collect())
    for _, bad in ipairs({ { "", function() end }, { "x", "text" }, { "x", function() end, { order = "1" } } }) do
      assert(not pcall(slot.add, slot, table.unpack(bad)))
    end
    assert(not pcall(ui.slot, ""))
  end)

  t.it("removes only the entry that a remover came from", function()
    local slot = ui.slot("spec.remove")
    local remove = slot:add("row", function() return 1 end)
    slot:add("row", function() return 2 end)
    remove()
    t.eq({ 2 }, slot:collect())
  end)

  t.it("lets a layout change what the next entry sees", function()
    local slot = ui.slot("spec.each")
    slot:add("a", function(view) return view.room end, { order = 1 })
    slot:add("b", function(view) return view.room end, { order = 2 })
    slot:add("c", function(view) slot:remove("d") return view.room end, { order = 3 })
    slot:add("d", function() return "still runs in this pass" end, { order = 4 })
    local view, seen = { room = 10 }, {}
    for name, value in slot:each(view) do
      seen[#seen + 1] = name .. "=" .. tostring(value)
      view.room = view.room - 4
    end
    t.eq({ "a=10", "b=6", "c=2", "d=still runs in this pass" }, seen)
    t.eq({ "a", "b", "c" }, slot:names())
  end)

  t.it("skips an entry that fails and reports it once", function(app)
    local slot = ui.slot("spec.failure")
    slot:add("good", function() return "good" end, { order = 1 })
    slot:add("bad", function() error("broken", 0) end, { order = 2 })
    slot:add("after", function() return "after" end, { order = 3 })
    t.eq({ "good", "after" }, slot:collect())
    t.eq({ "good", "after" }, slot:collect())
    t.eq(1, #queue)
    app:feed("Z")
    t.eq("spec.failure · bad: broken", app:notice())
    -- A fixed entry gets a fresh chance.
    slot:add("bad", function() error("again", 0) end)
    slot:collect()
    t.eq(1, #queue)
  end)
end)

t.describe("Bundled slots", function()
  t.it("draws a plugin row above the prompt next to the bundled ones", function(app)
    local prompt = ui.slot("conversation.prompt")
    t.eq({ "recap", "queued", "requests" }, prompt:names())
    local seen
    prompt:add("build", function(ctx, win)
      seen = { session = ctx.session.id, width = ctx.width == win.width, draft = ctx.draft ~= nil }
      return ui.text({ { ui.span("  Build failed · 3 tests") } }, { height = 1 })
    end)
    app:open("/work/demo")
    assert(screen(app):find("Build failed · 3 tests", 1, true))
    t.eq({ session = app:current().id, width = true, draft = true }, seen)
    prompt:remove("build")
    app:feed("Z")
    assert(not screen(app):find("Build failed", 1, true))
    assert(not pcall(require("naive.defaults").setup, { requests = false }))
    assert(not pcall(require("naive.defaults").setup, { queued = function() end }))
  end)

  t.it("puts a heading above each conversation and keeps the position line as the fallback", function(app)
    local heading = ui.slot("conversation.heading")
    t.eq({ "subagents" }, heading:names())
    heading:add("branch", function(ctx, win)
      return ui.text({ { ui.span("  on feature/" .. ctx.session.project) } }, { key = "branch-" .. win.id, height = 1 })
    end)
    app:open("/work/demo")
    assert(screen(app):find("on feature/demo", 1, true))
  end)

  t.it("fits plugin segments in the status line while there is room", function()
    local statusline = require("naive.components.statusline")
    t.eq({
      "mode", "pending", "agent", "terminals", "position", "status", "running", "git", "context",
      "pull_requests", "panel", "notice", "path",
    }, ui.slot("statusline"):names())
    naive.g.statusline_git = false
    local session = {
      id = 1, active = true, status = "done", ready = true, cwd = "/work/app", links = {}, requests = {}, options = {},
    }
    local ctx = { active = 1, session = session, sessions = { session }, terminals = {}, width = 120, height = 24 }
    local rooms = {}
    ui.slot("statusline"):add("build", function(_, view)
      rooms[#rooms + 1] = view.room("left")
      return {
        { side = "left", { ui.span(string.rep("x", 200)) }, { ui.span("build ok") } },
        { side = "right", { ui.span("3 tests") } },
      }
    end, { order = 5 })
    local function text()
      local parts = {}
      for _, node in ipairs(statusline(ctx)) do
        if node.kind == "text" then
          for _, span in ipairs(node.text[1]) do parts[#parts + 1] = span.text end
        end
      end
      return table.concat(parts)
    end
    local wide = text()
    assert(wide:find("build ok", 1, true) and wide:find("3 tests · ✓ Done", 1, true), wide)
    assert(not wide:find("xxx", 1, true), wide)
    ctx.width = 56
    local narrow = text()
    assert(narrow:find("build ok", 1, true) and not narrow:find("Done", 1, true), narrow)
    assert(rooms[1] > rooms[2])
    ui.slot("statusline"):add("build", function() return { side = "middle", { ui.span("x") } } end)
    assert(not pcall(statusline, ctx))
  end)

  t.it("joins the details of a sidebar row from every feature", function(app)
    t.eq({ "pull_requests", "project", "age" }, ui.slot("sidebar.detail"):names())
    ui.slot("sidebar.detail"):add("ticket", function(session) return session.links.ticket end, { order = 15 })
    app:restore({ { title = "task" } })
    local details = {}
    naive.ui.root(function(ctx)
      local list = require("naive.components.sidebar")(ctx)
      for _, session in ipairs(list.items) do
        session.links = { ticket = "LIN-12", ["https://github.com/example/repo/pull/7"] = "open" }
        details[#details + 1] = list.render(session, {})[2][1].text
        session.links = {}
        details[#details + 1] = list.render(session, {})[2][1].text
      end
      return list
    end)
    app:panes(80, 24)
    assert(details[1]:match("^%s+#7 open · LIN%-12 · %S+$"), details[1])
    assert(details[2]:match("^%s+[^·]+$"), details[2])
  end)
end)
