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
app:feed("k<CR>")
shows("last")
-- Any row of an open item folds it again.
app:feed("gj<CR>")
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
assert(app:lua("=wraps") == "1")
app:resize(130, 30)
shows("▸ Replace")
app:feed("gg3j<CR>")
assert(app:inspect().session == 3)
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done")
app:feed("gg4j<CR>")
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

-- Two widths of one resource. The editor and the incoming tasks are synthetic.
local readers = naive.headless.new { width = 170, height = 18 }
readers:open("/work/reports")
readers:submit("Plan rollout")
readers:notify("reply", { session = 1, text = "OK" })
local note = ("Check the **login** flow with `tokens` and 界 before the rollout. "):rep(3) .. "End."
readers:lua(([[
  local epic = require("naive.epic")
  epic.setup { poll_ms = 100, folded = { Decisions = false, Risks = true } }
  naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Release", items = {
    { section = "Plan", text = %q },
    { section = "Decisions", text = "Keep tokens" },
  } })
]]):format(note))
readers:lua([[
  local epic = require("naive.epic")
  local path = epic.path(naive.sessions.list()[1].links["epic:notes"])
  assert(naive.fs.write(path, naive.fs.read(path) .. "\n## Risks\n- Later\n"))
  require("naive.editor").open = function(file) assert(file == path); edited = true; return true end
  function add(title)
    naive.sessions.create { parent = 1, background = true, title = title, prompt = title,
      links = { ["naive:subagent"] = "spawn" } }
  end
  add("First")
]])
readers:lua([[add("Second")]])
readers:feed("<Esc>:epics<CR>")
readers:lua([[
  local win = naive.windows.current()
  first, resource = win.id, win.resource
  buffer = naive.buffers.get_or_create(resource, "outline")
  naive.keymap.set({"n","x"}, "X", function(ctx)
    state = { cursor = ctx.cursor, anchor = ctx.anchor, top = ctx.top, window = ctx.window.id }
  end, {buffer=buffer})
  naive.keymap.set("n", "J", "gj")
  naive.windows.focus(naive.windows.list()[1].id)
]])
readers:lua([[
  naive.windows.open(resource, {split="right"})
]])
readers:lua([[
  second = naive.windows.current().id
  assert(second ~= first)
  assert(naive.windows.current().resource == resource)
  revision = buffer.revision
]])
assert(readers:screen():find("• Keep tokens", 1, true) and readers:screen():find("▸ Risks", 1, true))
readers:feed("gg4j<CR>JX")
readers:lua("assert(state.cursor.byte > 0 and state.window == second); wrapped = state.cursor")
readers:feed("gkX")
readers:lua("assert(state.cursor.byte == 0 and state.cursor.item == wrapped.item)")
readers:feed("jX")
readers:lua("assert(state.cursor.item ~= wrapped.item)")
readers:feed("k0wviwy")
assert(readers:inspect().clipboard == "the", readers:screen())
readers:feed("0Vy")
assert(readers:inspect().clipboard == note:gsub("[*`]", ""))
-- Put the top of the viewport inside the selected line.
readers:resize(170, 10)
readers:feed("gg4j0v5gjX")
readers:lua([[
  assert(state.anchor and state.cursor.byte > 0 and revision == buffer.revision)
  before = state
  assert(naive.ui.selection().anchor)
  naive.windows.focus(first)
]])
readers:feed("gg3j<CR>X")
readers:lua([[
  assert(state.window == first and state.cursor.item:find("Plan"))
  add("Inserted")
]])
-- Let the scheduled poll run, then test deletion before the next one.
readers:lua([[require("naive.epic").poll_ms = 60000]])
readers:wait(200)
readers:lua("naive.windows.focus(second)")
readers:feed("X")
readers:lua([[
  assert(buffer.revision == revision+1 and state.top.item == wrapped.item and state.top.byte > 0)
  for _, key in ipairs({"cursor","anchor","top"}) do
    local x,y = before[key], state[key]
    assert(x.item == y.item and x.line == y.line and x.byte == y.byte, key)
  end
]])
readers:resize(195, 18)
readers:feed("X")
readers:lua([[
  assert(state.window == second and state.anchor.byte == 0 and state.cursor.byte == before.cursor.byte)
]])
readers:feed("<Esc>gg4j<CR><CR>jX")
readers:lua("assert(state.cursor.item == wrapped.item and not state.anchor)")
assert(readers:screen():find("▾ Check") and readers:screen():find("▸ Plan"), readers:screen())
readers:feed("egg2j")
readers:lua([[assert(edited); naive.sessions.set_link(3, "naive:subagent")]])
readers:feed("<CR>")
assert(readers:inspect().session == 1, readers:screen())
readers:feed("gg2j<CR>")
assert(readers:inspect().session == 4, readers:screen())
readers:lua("naive.sessions.focus(1)")
readers:lua("naive.windows.focus(first)")
local wide, narrow
for _, w in ipairs(readers:inspect().windows) do
  if w.title == "Epic" then
    if w.id == readers:inspect().focused then wide = w.bounds else narrow = w.bounds end
  end
end
assert(wide[3] > narrow[3])
-- Open the section in the wider reader. Its nested note stays closed.
readers:click(wide[1]+5, wide[2]+3)
assert(readers:screen():find("▸ Check") and readers:screen():find("▾ Check"), readers:screen())
readers:lua([[naive.sessions.set_link(4, "naive:subagent")]])
readers:click(wide[1]+8, wide[2]+2)
assert(readers:inspect().session == 1, readers:screen())
readers:click(wide[1]+8, wide[2]+1)
assert(readers:inspect().session == 2, readers:screen())
readers:lua("naive.sessions.focus(1)")
readers:lua("naive.windows.focus(first)")
readers:feed("q")
readers:lua("assert(not naive.windows.get(first) and naive.windows.get(second))")
