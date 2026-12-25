-- Runs with examples/goal.lua as its configuration.
local app = naive.headless.new({ width = 130, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

app:open("/work/api")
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
