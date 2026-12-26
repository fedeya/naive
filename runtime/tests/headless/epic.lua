-- Runs with naive.pack.add("naive.epic") as its configuration.
local app = naive.headless.new({ width = 130, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

-- The command defers submission. On busy machines a single frame can take
-- longer than the delay between setting the draft and submitting it.
local function wait_turn(client, count)
  for _ = 1, 40 do
    if client:inspect().turns == count then return end
    client:wait(25)
  end
  assert(client:inspect().turns == count, client:screen())
end

-- A new session becomes the coordinator, from the command line or the composer.
for _, keys in ipairs({ "<Esc>:epic Move login<CR>", "i/epic Move login<CR>" }) do
  local new = naive.headless.new()
  new:open("/work/api")
  new:feed(keys)
  wait_turn(new, 1)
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
wait_turn(app, 2)
app:lua([[
  local session = naive.sessions.list()[1]
  assert(#naive.sessions.list() == 1 and naive.sessions.turns(1)[2].prompt == "Turn this work into an epic.")
  naive.tools.call(session, nil, "start_epic",
    { title = "Move login", items = {
      { section = "Decisions", text = "Opaque tokens" }, { section = "Open questions", text = "Drop /v1? I recommend keeping it" },
      { section = "Plan", text = ("Replace the cookie middleware in every service "):rep(3) .. "last" },
    } })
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
assert(app:screen():find("◆ [^\n]*1/2"), app:screen())
app:lua([[
  local markdown = naive.ui.markdown
  wraps = 0
  naive.ui.markdown = function(text, ...)
    if text:find("Replace the cookie", 1, true) then wraps = wraps + 1 end
    return markdown(text, ...)
  end
]])
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done · 1 working · 1 question")
local function hides(text) assert(not app:screen():find(text, 1, true), app:screen()) end

-- Questions and open tasks are on top. Finished tasks, decisions and long items fold.
assert(app:screen():find("Open questions  1.*Drop /v1.*Tasks  1.*Test expiry.*▸ 1 done.*Plan  1.*▸ Replace.*▸ Decisions  1"),
  app:screen())
hides("last")
hides("Opaque tokens")
app:feed("G<CR>")
shows("• Opaque tokens")
app:feed("kk<CR>")
shows("last")
-- Any row of an open item folds it again.
app:feed("j<CR>")
hides("last")

-- A visible epic follows its tasks. Enter opens the selected one.
app:lua([[
  naive.emit("session.signal", { session = naive.sessions.list({ id = 1 })[1], data = { kind = "token_usage", tokens = 1200 } })
  naive.emit("session.signal", { session = naive.sessions.list({ id = 2 })[1], data = { kind = "token_usage", tokens = 5000 } })
]])
app:notify("approval", { session = 3, text = "Run the tests?" })
app:wait(1100)
shows("1 of 2 done · 1 needs you")
shows("6.2k tokens · 1.2k coordinator")
assert(app:lua("=wraps") == "1")
app:resize(150, 30)
assert(app:lua("=wraps") == "2")
app:resize(130, 30)
shows("▸ Replace")
app:feed("ggjjjj<CR>")
assert(app:inspect().session == 3)
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done")
app:feed("ggjjjjj<CR>")
assert(app:screen():find("▾ 1 done[^\n]*\n[^\n]*✓ Port tokens"), app:screen())

-- The next prompt of a task has what changed in the notes, once.
local notes = naive.headless.new()
notes:open("/work/api")
notes:submit("Explain the login")
notes:notify("reply", { session = 1, text = "It uses cookies" })
notes:lua([[
  naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Move login" })
  naive.on("session.before_submit", function(event) context = event.context end)
  naive.sessions.create({ parent = 1, background = true, prompt = "Port tokens", title = "Port tokens",
    links = { ["naive:subagent"] = "spawn" } })
]])
notes:notify("reply", { session = 2, text = "Ported" })
notes:lua([[naive.tools.call(naive.sessions.list()[1], nil, "update_epic", { section = "Decisions", add = "Keep /v1" })]])
local function prompt()
  notes:lua([[
    context = nil
    naive.sessions.follow_up(2, "Go on")
  ]])
  notes:notify("reply", { session = 2, text = "Done" })
end
prompt()
notes:lua([[assert(context:find("changed since you last saw them:\n%- Decisions: Keep /v1$"), context)]])
prompt()
notes:lua("assert(context == nil, context)")
