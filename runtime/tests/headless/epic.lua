-- Runs with examples/epic.lua as its configuration.
local app = naive.headless.new({ width = 130, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

-- A new session becomes the coordinator, from the command line or the composer.
for _, keys in ipairs({ "<Esc>:epic Move login<CR>", "i/epic Move login<CR>" }) do
  local new = naive.headless.new()
  new:open("/work/api")
  new:feed(keys)
  new:wait(50)
  new:lua([[
    local sessions = naive.sessions.list()
    assert(#sessions == 1 and sessions[1].links["epic:notes"] and sessions[1].busy)
    assert(naive.sessions.draft(1) == "" and naive.sessions.turns(1)[1].prompt == "Move login")
  ]])
end

-- In a conversation the agent starts it, because it knows what was settled.
app:open("/work/api")
app:submit("Explain the login")
app:notify("reply", { session = 1, text = "It uses cookies" })
app:feed("<Esc>:epic<CR>")
app:wait(50)
app:lua([[
  local session = naive.sessions.list()[1]
  assert(#naive.sessions.list() == 1 and naive.sessions.turns(1)[2].prompt == "Turn this work into an epic.")
  naive.tools.call(session, nil, "start_epic",
    { title = "Move login", items = { { section = "Decisions", text = "Opaque tokens" } } })
  naive.on("session.before_submit", function(event) context = event.context end)
]])
shows("◆")
for _, title in ipairs({ "Port tokens", "Test expiry" }) do
  app:lua(([[
    naive.sessions.create({
      parent = 1, background = true, prompt = %q, title = %q, links = { ["naive:subagent"] = "spawn" },
    })
  ]]):format(title, title))
end
assert(app:lua("=context"):find("> - Opaque tokens", 1, true))
app:notify("reply", { session = 2, text = "Ported" })
shows("1/2 done")
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done · 1 working")
shows("• Opaque tokens")
assert(not app:screen():find("Open questions", 1, true))

-- A visible epic follows its tasks. Enter opens the selected one.
app:notify("approval", { session = 3, text = "Run the tests?" })
app:wait(1100)
shows("1 of 2 done · 1 needs you")
app:feed("j<CR>")
assert(app:inspect().session == 3)
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done")
