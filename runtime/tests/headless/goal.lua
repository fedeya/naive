-- Runs with examples/goal.lua as its configuration.
local app = naive.headless.new({ width = 130, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

-- A new session becomes the coordinator, from the command line or the composer.
for _, keys in ipairs({ "<Esc>:goal Move login<CR>", "i/goal Move login<CR>" }) do
  local new = naive.headless.new()
  new:open("/work/api")
  new:feed(keys)
  new:wait(50)
  new:lua([[
    local sessions = naive.sessions.list()
    assert(#sessions == 1 and sessions[1].links["goal:notes"] and sessions[1].busy)
    assert(naive.sessions.draft(1) == "" and naive.sessions.turns(1)[1].prompt == "Move login")
  ]])
end

-- A used session keeps its conversation.
app:open("/work/api")
app:submit("Explain the login")
app:notify("reply", { session = 1, text = "It uses cookies" })
app:feed("<Esc>:goal Move login<CR>")
app:lua([[
  local session = naive.sessions.list()[2]
  assert(session.active and session.title == "Move login" and not session.parent)
  naive.tools.call(session, nil, "update_goal", { section = "Decisions", add = "Opaque tokens" })
  naive.on("session.before_submit", function(event) context = event.context end)
]])
for _, title in ipairs({ "Port tokens", "Test expiry" }) do
  app:lua(([[
    naive.sessions.create({
      parent = 2, background = true, prompt = %q, title = %q, links = { ["naive:subagent"] = "spawn" },
    })
  ]]):format(title, title))
end
assert(app:lua("=context"):find("> - Opaque tokens", 1, true))
app:notify("reply", { session = 3, text = "Ported" })
app:feed("<Esc>:goal<CR>")
shows("1 of 2 done · 1 working")
shows("• Opaque tokens")
assert(not app:screen():find("Open questions", 1, true))

-- A visible goal follows its tasks. Enter opens the selected one.
app:notify("approval", { session = 4, text = "Run the tests?" })
app:wait(1100)
shows("1 of 2 done · 1 needs you")
app:feed("j<CR>")
assert(app:inspect().session == 4)
app:feed("<Esc>:goal<CR>")
shows("1 of 2 done")
