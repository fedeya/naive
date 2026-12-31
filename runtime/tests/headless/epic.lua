local app = naive.headless.new({ width = 230, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), app:screen()) end

local function wait_turn(client, count)
  for _ = 1, 40 do
    if client:inspect().turns == count then return end
    client:wait(25)
  end
  assert(client:inspect().turns == count, client:screen())
end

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
      { section = "Decisions", text = "Opaque tokens" },
      { section = "Plan", text = ("Replace the cookie middleware in every service "):rep(3) .. "last" },
    } })
]])
app:lua([[
  local epic = require("naive.epic")
  local path = epic.path(naive.sessions.list()[1].links[epic.links.notes])
  assert(naive.fs.write(path,naive.fs.read(path) .. "\n- Drop /v1? I recommend keeping it\n"))
  naive.sessions.before_submit:add(function(event) context = event.context end)
]])
assert(app:screen():find("● Explain the login[^\n]*\n  Project root +◆"), app:screen())
for _, title in ipairs({ "Port tokens", "Test expiry" }) do
  app:lua(([[
    naive.sessions.create({
      parent = 1, background = true, prompt = %q, title = %q, links = { ["naive:subagent"] = "spawn" },
    })
  ]]):format(title, title))
end
assert(app:lua("=context"):find("> - Opaque tokens", 1, true))
app:notify("reply", { session = 2, text = "Ported" })
assert(app:screen():find("● Explain the login[^\n]*\n  Project root +◆ 1/2"), app:screen())
app:lua([[
  local markdown = naive.ui.markdown
  wraps = 0
  naive.ui.markdown = function(text, ...)
    if text:find("Replace the cookie", 1, true) then wraps = wraps + 1 end
    return markdown(text, ...)
  end
]])
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done · 1 working · 1 decision")
local function hides(text) assert(not app:screen():find(text, 1, true), app:screen()) end

assert(app:screen():find("Needs your decision  1.*Drop /v1.*Tasks  1.*Test expiry.*▸ 1 done.*Plan  1.*▸ Replace.*▸ Decisions  1"),
  app:screen())
assert(app:screen():find("Drop /v1[^\n]*\n[^\n]*│ *\n[^\n]*▾ Tasks"), app:screen())
app:feed("ggza")
assert(app:screen():find("▸ Needs your decision[^\n]*\n[^\n]*▾ Tasks"), app:screen())
app:feed("zajVjjy")
app:wait(20)
assert(app:inspect().clipboard:find("keeping it\n\nTasks", 1, true), app:inspect().clipboard)
hides("last")
hides("Opaque tokens")
app:feed("G<CR>")
shows("• Opaque tokens")
app:feed("2k<CR>")
shows("last")
app:feed("j<CR>")
hides("last")

app:lua([[
  naive.sessions.events.signal:emit({ session = naive.sessions.list({ id = 1 })[1], data = { kind = "token_usage", tokens = 1200 } })
  naive.sessions.events.signal:emit({ session = naive.sessions.list({ id = 2 })[1], data = { kind = "token_usage", tokens = 5000 } })
]])
app:notify("approval", { session = 3, text = "Run the tests?" })
app:wait(1100)
shows("1 of 2 done · 1 needs you")
shows("6.2k tokens · 1.2k coordinator")
assert(app:lua("=wraps") == "1")
app:resize(150, 30)
assert(app:lua("=wraps") == "1")
app:resize(230, 30)
shows("▸ Replace")
app:feed("gg4j<CR>")
assert(app:inspect().session == 3)
app:feed("<Esc>:epics<CR>")
shows("1 of 2 done")
app:feed("gg6j<CR>")
assert(app:screen():find("▾ 1 done[^\n]*\n[^\n]*✓ Port tokens"), app:screen())

local notes = naive.headless.new()
notes:open("/work/api")
notes:submit("Explain the login")
notes:notify("reply", { session = 1, text = "It uses cookies" })
notes:lua([[
  naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Move login" })
  naive.sessions.before_submit:add(function(event) context = event.context end)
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
  naive.keymap.set("n", "J", "j")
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
readers:feed("gg5jV")
readers:resize(190, 18)
readers:lua("assert(naive.ui.document_state(naive.ui.cursor().list).anchor)")
readers:feed("y")
readers:wait(20)
assert(readers:screen():find("Copied visible preview only", 1, true), readers:screen())
assert(readers:inspect().clipboard:find("^Check the login") and not readers:inspect().clipboard:find("…"))
readers:resize(170, 18)
readers:feed("gg5j<CR>JX")
readers:lua("assert(state.cursor.byte > 0 and state.window == second); wrapped = state.cursor")
readers:feed("kX")
readers:lua("assert(state.cursor.byte == 0 and state.cursor.item == wrapped.item)")
readers:feed("gjX")
readers:lua("assert(state.cursor.item ~= wrapped.item)")
readers:feed("gk0wviwy")
readers:wait(20)
assert(readers:inspect().clipboard == "the", readers:screen())
readers:feed("0Vy")
readers:wait(20)
assert(readers:inspect().clipboard == note:gsub("[*`]", ""))
readers:resize(170, 10)
readers:feed("gg5j0v5jX")
readers:lua([[
  assert(state.anchor and state.cursor.byte > 0 and revision == buffer.revision)
  before = state
  assert(naive.ui.document_state(naive.ui.cursor().list).anchor)
  naive.windows.focus(first)
]])
readers:feed("gg4j<CR>X")
readers:lua([[
  assert(state.window == first and state.cursor.item:find("Plan"))
  add("Inserted")
]])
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
readers:feed("<Esc>gg5j<CR><CR>jX")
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
readers:click(wide[1]+5, wide[2]+4)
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

local outline = naive.headless.new { width = 139, height = 30 }
outline:open("/work/reports")
outline:submit("Review rollout")
outline:notify("reply", { session = 1, text = "Ready" })
outline:lua([[
  require("naive.epic").setup { poll_ms = 60 }
  naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Rollout" })
]])
outline:lua([=[
  local path = require("naive.epic").path(naive.sessions.list()[1].links["epic:notes"])
  function save(text) assert(naive.fs.write(path, "# Rollout\n## Plan\n" .. text)) end
  save([[> Keep **login** available while the new token service rolls out across every region.

1. Check the status of each replica before routing live traffic.
2. Confirm the migration.

---

| Region | Deployment | Next step |
| --- | --- | --- |
| East | Ready | Switch traffic after the approval |
| West | Running | Wait for the last replica to catch up |

```make
	build
```]])
]=])
outline:feed("<Esc>:epics<CR>jza")
local screen = outline:screen()
assert(screen:find("▎ Keep login") and screen:find("▎  rolls") and screen:find("        live traffic"), screen)
assert(not screen:find("┌") and screen:find("Deployment: Ready") and screen:find("Region: West"), screen)
local _, rules = screen:gsub(("─"):rep(50), "")
assert(rules == 2, screen)
outline:feed("02wviw")
outline:lua([[
  local resource = naive.windows.current().resource
  doc = naive.buffers.get_or_create(resource, "outline")
  revision = doc.revision
  function tokens()
    naive.sessions.events.signal:emit({ session = naive.sessions.list()[1], data = { kind = "token_usage", tokens = 1200 } })
  end
  tokens()
]])
local function wait_tokens(expected)
  for _ = 1, 40 do
    if outline:screen():find(expected, 1, true) then return end
    outline:wait(25)
  end
  assert(outline:screen():find(expected, 1, true), outline:screen())
end
wait_tokens("1.2k tokens")
outline:lua("assert(doc.revision == revision and naive.ui.document_state(naive.ui.cursor().list).anchor)")
outline:feed("y")
outline:wait(20)
assert(outline:inspect().clipboard == "login")
outline:feed("0wy")
outline:lua("tokens()")
wait_tokens("2.4k tokens")
outline:feed("iw")
outline:wait(20)
assert(outline:inspect().clipboard == "Keep")
outline:feed("gg0jVy")
outline:wait(20)
assert(outline:inspect().clipboard == "> Keep login available while the new token service rolls out across every region.")
outline:feed("gg10gj03wviw")
outline:resize(171, 30)
outline:feed("y")
outline:wait(20)
assert(outline:inspect().clipboard == "Switch")
outline:feed("GVy")
outline:wait(20)
assert(outline:inspect().clipboard == "\tbuild", outline:inspect().clipboard)
outline:lua([[save("bad " .. string.char(255))]])
outline:wait(150)
outline:lua("assert(doc.revision == revision)")
outline:lua([[save("- Recovered after the next valid save")]])
outline:wait(150)
assert(outline:screen():find("Recovered after the next valid save"), outline:screen())

local function task_client()
  local client = naive.headless.new { width = 120, height = 20 }
  client:open("/work/api")
  client:submit("Start")
  client:notify("reply", { session = 1, text = "Ready" })
  client:lua([[
    require("naive.epic").setup { poll_ms = 60000 }
    naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Launch" })
    function spawn(title)
      naive.sessions.create { parent = 1, background = true, prompt = title, title = title,
        links = { ["naive:subagent"] = "spawn" } }
    end
  ]])
  client:lua([[spawn("One task")]])
  client:lua([[spawn("Other task")]])
  client:feed("<Esc>:epics<CR>")
  return client
end
for _, click in ipairs({ false, true }) do
  local client = task_client()
  client:feed("j")
  client:notify("reply", { session = 3, text = "Done" })
  if click then client:click(85, 4) else client:feed("<CR>") end
  assert(client:inspect().session == 2, client:screen())
end
for _, field in ipairs({ "id", "uuid" }) do
  local client = task_client()
  client:feed("j")
  client:lua(([[
    local tasks = require("naive.epic").tasks
    require("naive.epic").tasks = function(...)
      local result = tasks(...)
      result[1].session.%s = %s
      return result
    end
  ]]):format(field, field == "id" and "3" or '"another-uuid"'))
  client:feed("<CR>")
  assert(client:inspect().session == 1, client:screen())
end

do
  local app = naive.headless.new({ width = 187, height = 32 })
  local function shows(text)
    assert(app:screen():find(text, 1, true), app:screen())
  end
  app:open("/work/corte")
  app:submit("Build the film")
  app:notify("reply", { session = 1, text = "Ready" })
  app:lua([[
    local epic = require("naive.epic")
    epic.setup { poll_ms=100 }
    local lead = naive.sessions.list({id=1})[1]
    naive.tools.call(lead,nil,"start_epic",{title="Studio",items={
      {section="Plan",text="[x] Camera — matches the storyboard"},
      {section="Plan",text="[~] Water — compare the two renders"},
      {section="Plan",text="[!] Export — waiting for color approval"},
      {section="Plan",text="[ ] Sound — no clicks at cuts"},
    }})
    function update(id, section, add, remove, options, blocks, recommendation)
      local owner = naive.sessions.list({id=id})[1]
      return naive.tools.call(owner,nil,"update_epic",{section=section,add=add,remove=remove,options=options,
        blocks=blocks,recommendation=recommendation})
    end
    naive.sessions.create { parent=1, background=true, title="Water", prompt="Render water",
      links={["naive:subagent"]="spawn"} }
  ]])
  app:lua([[
    question="Which pass?"
    review="Check the [video](out/water.mp4) and [PR](https://github.com/example/demo/pull/7)"
    update(2,"Open questions",question,nil,{"First pass","Second pass"},"Final water render","Second pass")
    pr="https://github.com/example/demo/pull/9"
    naive.sessions.set_link(1,pr,"open")
    naive.sessions.set_link(2,"https://github.com/example/demo/pull/7","merged")
  ]])
  app:lua([[
    update(2,"Reviews",review)
    require("naive.links").register(function(path) opened=path;return true end)
  ]])
  app:lua([[assert(not update(1,"Open questions",question,nil,nil,"Export","First pass").updated)]])
  app:notify("reply", { session = 2, text = "Two passes" })
  app:lua('naive.sessions.follow_up(2,"Unrelated follow-up")')
  app:notify("reply", { session = 2, text = "Done" })
  app:lua('naive.sessions.set_draft(1,"Keep this draft")')
  app:feed("<Esc>:epics<CR>")
  shows("1/4 deliverables")
  shows("3 left")
  shows("1 active")
  shows("1 blocked")
  shows("Needs your decision  1")
  shows("Blocks  Final water render")
  shows("2 Second pass (recommended)")
  shows("Reviews  1")
  shows("Pull requests  2")
  shows("#9 open")
  shows("#7 merged")
  shows("2 PRs · 1 open · 1 merged")
  app:feed("gpza")
  assert(not app:screen():find("#7 merged",1,true),app:screen())
  app:feed("gggpj<CR>")
  app:lua('assert(opened == pr,opened)')
  app:lua('naive.sessions.set_link(1,pr,"closed")')
  app:wait(200)
  shows("#9 closed")
  shows("2 PRs · 1 merged · 1 closed")
  app:feed("gg6j<CR>")
  shows("Review evidence")
  app:feed("<CR>")
  app:lua('assert(opened and opened:find("/work/corte/out/water.mp4",1,true),opened)')
  app:feed("gg6j<CR><Down><CR>")
  app:lua('assert(opened=="https://github.com/example/demo/pull/7")')
  app:feed("ggjr")
  shows("Reply to Water")
  shows("1 First pass")
  local function inline()
    local screen = app:screen()
    local question = assert(screen:find("Which pass?", 1, true), screen)
    local field = assert(screen:find("Reply to Water", 1, true), screen)
    local reviews = assert(screen:find("Reviews  1", 1, true), screen)
    assert(question < field and field < reviews, screen)
  end
  inline()
  app:resize(114, 22)
  inline()
  app:resize(187, 32)
  inline()
  app:feed("2")
  shows("Enter send · Second pass")
  app:feed("<Esc>")
  assert(not app:screen():find("Reply to Water",1,true))
  app:lua([[
    local sources = require("naive.defaults.completion").sources
    table.insert(sources,1,{name="test",trigger="@",complete=function()
      return {{label="Camera",insert="Camera.md "}}
    end})
    local system = naive.system
    naive.system = function(args,...)
      if args[1] ~= "/usr/bin/osascript" then return system(args,...) end
      pasted = args[4]
      assert(naive.fs.write(pasted,"simulated"))
      return {code=0}
    end
  ]])
  app:feed("r")
  app:type("@Cam")
  shows("Tab Camera")
  app:feed("<Tab>")
  shows("Camera.md")
  app:feed("<C-v>")
  app:wait(120)
  app:lua('assert(pasted and naive.fs.stat(pasted))')
  app:feed("<Esc>")
  app:lua('assert(not naive.fs.stat(pasted))')
  app:feed("r")
  app:type("Use the second pass")
  app:feed("<C-n>")
  app:type("Keep the highlights")
  shows("Keep the highlights")
  app:lua([[
    stop = naive.sessions.before_submit:add(function(event)
      attempts = (attempts or 0) + 1
      while not reject do naive.sleep(20) end
      event.cancelled = true
    end)
  ]])
  app:feed("<CR>")
  app:wait(50)
  shows("Sending…")
  app:feed("<CR>")
  app:lua("reject = true")
  for _ = 1, 40 do
    if app:screen():find("Reply unconfirmed",1,true) then break end
    app:wait(25)
  end
  app:lua([[
    local key = require("naive.epic").request_key("Open questions",question)
    local source = naive.sessions.list({id=1})[1].links[key]
    assert(attempts==1 and not naive.json.decode(source).answer,source)
    local turns = naive.sessions.turns(2)
    assert(#turns==3 and not turns[3].accepted and turns[3].status=="interrupted")
    stop()
  ]])
  shows("Keep the highlights")
  shows("Reply unconfirmed")
  assert(not app:screen():find("You  Use the second pass",1,true),app:screen())
  app:feed("<CR>")
  app:wait(180)
  app:lua([[
    local turns = naive.sessions.turns(2)
    assert(#turns==4 and turns[4].prompt:find(question,1,true) and turns[4].prompt:find("Use the second pass",1,true))
    assert(turns[4].prompt:find("pass\nKeep the highlights",1,true),turns[4].prompt)
    assert(turns[4].prompt_item.data.origin.kind=="epic.reply")
    assert(naive.sessions.draft(1)=="Keep this draft")
    assert(#naive.sessions.turns(1)==1)
  ]])
  app:notify("reply", { session = 2, text = "OK" })
  app:wait(150)
  shows("Which pass?")
  shows("You  Use the second pass")
  shows("Blocks  Final water render")
  shows("2 Second pass (recommended)")
  app:lua([[
    follow_up = naive.sessions.follow_up
    naive.sessions.follow_up = function() end
  ]])
  app:feed("ggjr2<CR>")
  app:wait(150)
  shows("Reply unconfirmed")
  app:lua([[
    naive.sessions.follow_up = follow_up
    local key = require("naive.epic").request_key("Open questions",question)
    local source = naive.sessions.list({id=1})[1].links[key]
    assert(naive.json.decode(source).answer=="Use the second pass\nKeep the highlights",source)
  ]])
  app:feed("<CR>")
  app:wait(200)
  app:lua('assert(naive.sessions.turns(2)[5].prompt:find("Second pass",1,true))')
  app:notify("reply", {session=2,text="OK"})
  shows("You  Second pass")
  app:feed("ggjr")
  app:type("Stale reply")
  app:lua('update(2,"Open questions",nil,question)')
  app:feed("<CR>")
  app:wait(220)
  app:lua("assert(#naive.sessions.turns(2)==5)")
  assert(not app:screen():find("Which pass?", 1, true), app:screen())
  assert(not app:screen():find("Needs your decision", 1, true), app:screen())
  app:lua("goal_window = naive.windows.current().id")
  app:feed("ggjgd")
  app:wait(120)
  assert(app:inspect().session == 2, app:screen())
  app:lua("assert(naive.windows.current().cursor == 1)")
  shows("1/4 deliverables")
  app:resize(72, 20)
  app:feed("<Esc>:epics<CR>")
  app:lua("assert(naive.windows.current().id == goal_window and naive.tabs.count() == 1)")
  shows("  Sessions ")
  shows("Reviews  1")
  app:feed("ggjza")
  shows("Check the video")
  app:feed("<C-w>z")
  app:resize(129, 20)
  app:lua('update(1,"Plan","[x] Water — compare the two renders","[~] Water — compare the two renders")')
  app:wait(200)
  shows("2/4 deliverables")
  shows("2 left")
end

do
  local client = naive.headless.new { width = 132, height = 23 }
  client:open("/work/api")
  client:submit("Plan the release")
  client:notify("reply", {session=1, text="Ready"})
  client:lua([[
    local lead = naive.sessions.list({id=1})[1]
    naive.tools.call(lead,nil,"start_epic",{title="Release",items={
      {section="Open questions",text="When should we ship?",blocks="Release schedule",recommendation="After the audit"},
    }})
  ]])
  client:lua([[
    local epic = require("naive.epic")
    local path = epic.path(naive.sessions.list({id=1})[1].links[epic.links.notes])
    assert(naive.fs.write(path,naive.fs.read(path) .. "\n- Keep the old endpoint?\n"))
  ]])
  client:feed("<Esc>:epics<CR>")
  local screen = client:screen()
  assert(screen:find("Needs your decision  2",1,true),screen)
  assert(screen:find("Recommended  After the audit",1,true),screen)
  assert(screen:find("Keep the old endpoint?",1,true),screen)
  client:feed("gg/recommended<CR>")
  assert(client:screen():find("Recommended", 1, true), client:screen())
  client:lua([[
    local row = naive.ui.cursor()
    assert(naive.ui.document_action(row.list,function(ctx)
      local a,z=ctx.document:item_bounds(ctx.cursor.item)
      local text=ctx.document:slice(a,z)
      assert(text:find("Recommended",1,true),text)
    end))
  ]])
  client:feed("Gr")
  client:type("Keep it")
  client:feed("<CR>")
  wait_turn(client,2)
  client:lua([[
    local reply = naive.sessions.turns(1)[2].prompt
    assert(reply:find("Keep the old endpoint?",1,true) and reply:find("Keep it",1,true),reply)
  ]])
end
do
  local client = naive.headless.new { width = 238, height = 30 }
  client:open("/work/atlas")
  client:submit("Compare changes")
  client:lua([[
    local session = naive.sessions.list({active=true})[1]
    naive.tools.call(session,nil,"start_epic",{title="Session switcher", items={{section="Plan",text="Compare changes"}}})
    W, T = naive.windows, naive.tabs
    local api = require("naive.review.api")
    api.read = function(pr, done)
      done({ title="Patch "..pr.number,headRefName="feature",baseRefName="main",headRefOid="abc",
        baseRefOid="b",state="OPEN",additions=2,deletions=0,changedFiles=2 })
    end
    api.stack = function(_, done) done({}) end
    api.files = function(_, done)
      done({ {filename="one.lua", additions=1, deletions=0, patch="@@ -0,0 +1 @@\n+first"},
        {filename="two.lua", additions=1, deletions=0, patch="@@ -0,0 +1 @@\n+second"} })
    end
    api.threads = function(_, done) done({}) end
    naive.sessions.set_draft(1,"Keep the draft")
  ]])
  client:notify("reply",{session=1,text="[PR #141](https://github.com/demo/atlas/pull/141)\n\n[PR #155](https://github.com/demo/atlas/pull/155)\n\n"..("More details\n"):rep(45)})
  client:feed("<Esc>gg")
  local function click(number)
    local y=0
    for row in client:screen():gmatch("([^\n]*)\n") do
      if row:find("PR #"..number.." (",1,true) then client:click(number==155 and 40 or 38,y) return end
      y=y+1
    end
    error(client:screen())
  end
  client:lua("left=W.current(); assert(not left.following)")
  click(141)
  client:wait(60)
  client:feed("gdz4gg]c")
  assert(client:screen():find("▎ first", 1, true))
  client:feed("za")
  assert(not client:screen():find("▎ first", 1, true))
  client:lua([[
    first=W.current()
    assert(first.state.tab=="Diff" and naive.ui.document_state(naive.ui.cursor().list).cursor.item:find("hunk"))
    hunk = naive.ui.document_state(naive.ui.cursor().list).cursor.item
  ]])
  client:drag(134,5,118,5)
  client:drag(30,5,34,5)
  client:lua("pair=T.tree().root.children[1]; ratio=W.split_size(pair.key); assert(ratio and W.split_size('workspace.sessions')==34)")
  client:resize(90,30)
  client:lua("assert(W.current().id==first.id and W.get(left.id).visible)")
  client:feed(":epic<CR>")
  client:lua('assert(W.current().uri:find("epic://") and T.count()==2)')
  client:lua("assert(W.get(left.id).visible and W.current().width>=32 and T.tree():minima({})==45)")
  client:resize(80,30)
  client:lua("assert(W.get(left.id).width==12 and W.current().width==32)")
  client:resize(79,30)
  client:lua("assert(not W.get(left.id).visible)")
  client:feed("<prefix>X")
  client:lua('assert(W.current().uri:find("epic://") and T.count()==2 and T.count({scope="root"})==1)')
  client:feed(":tabclose<CR>")
  client:lua("assert(W.current().id==first.id and W.get(left.id).visible, 'conversation still collapsed')")
  client:resize(59,30)
  client:lua("assert(not W.get(left.id).visible)")
  client:resize(60,30)
  client:lua("assert(W.get(left.id).visible)")
  client:resize(238,30)
  client:feed(":epic<CR>")
  client:lua('assert(W.current().uri:find("epic://") and T.count()==2 and W.get(left.id).visible)')
  client:feed("gT<prefix>c")
  client:lua([[
    shell=W.current().id
    root={scope="root"}
    assert(T.is_terminal() and T.current(root)==2)
  ]])
  local function review()
    client:lua([[
      assert(W.current().id==first.id and T.current(root)==1)
      assert(T.current()==1 and T.count()==2 and T.count(root)==2)
    ]])
  end
  client:feed("<prefix>1")
  review()
  client:feed(":clearjumps<CR>gt")
  client:lua('assert(W.current().uri:find("epic://") and T.current()==2 and T.current(root)==1)')
  client:feed("<C-o>")
  client:wait(60)
  review()
  client:feed("<C-i>")
  client:wait(60)
  client:lua('assert(W.current().uri:find("epic://") and T.current(root)==1)')
  client:feed("gT")
  review()
  for _, keys in ipairs({"<prefix>2", "<prefix>]", "<prefix>[", "<prefix>L"}) do
    client:feed(keys)
    client:lua("assert(W.current().id==shell and T.current(root)==2)")
    client:feed("<prefix>L")
    review()
  end
  client:feed("<prefix>B")
  client:lua('assert(not T.visible(root) and T.visible({scope="focused"}))')
  client:feed("<prefix>B<prefix>,")
  client:type("Workspace")
  client:feed("<CR>")
  client:lua('assert(T.list(root)[1].name=="Workspace" and T.list()[1].name=="")')
  client:feed("gt:tabclose<CR>")
  client:lua("assert(T.count()==1 and T.count(root)==2 and not T.visible() and T.visible(root))")
  for _, keys in ipairs({"gt", "gT", "H", "L"}) do
    client:feed(keys)
    client:lua("assert(W.current().id==shell and T.current(root)==2)")
    client:feed("<prefix>1")
    client:lua("assert(W.current().id==first.id and T.current(root)==1)")
  end
  client:feed("<prefix>2<prefix>X")
  client:lua("assert(T.count(root)==1 and T.count()==1 and W.current().id==first.id)")
  client:feed(":epic<CR>")
  click(155)
  client:wait(60)
  client:lua("last=W.current(); assert(last.uri:find('155') and T.count()==3)")
  assert(client:screen():find("  PR #141    Goal    PR #155", 1, true), client:screen())
  click(141)
  assert(not client:screen():find("▎ first", 1, true))
  client:lua([[
    assert(W.current().id==first.id and W.current().state==first.state and naive.ui.document_state(naive.ui.cursor().list).cursor.item==hunk)
    assert(W.split_size(pair.key)==ratio and W.get(left.id).visible and not W.get(left.id).following)
    assert(naive.sessions.draft(1)=="Keep the draft")
  ]])
  client:lua('naive.keymap.set("n", "H", function() custom_hit = true end)')
  client:feed("H")
  client:lua('assert(custom_hit and W.current().id==first.id); custom_hit = false; naive.keymap.del("n", "H")')
  client:feed("H")
  client:lua('assert(not custom_hit and W.current().id==first.id); naive.keymap.set("n", "H", naive.tabs.previous)')
  client:feed("H")
  client:lua("assert(W.current().id==last.id)")
  client:feed("g<Tab>")
  client:lua("assert(W.current().id==first.id)")
  client:feed("g<Tab>")
  client:lua("assert(W.current().id==last.id)")
  client:feed("L")
  client:lua("assert(W.current().id==first.id)")
  client:feed(":vsplit<CR>")
  client:lua([[
    local copy = W.current()
    assert(copy.id ~= first.id and copy.resource == first.resource)
    assert(W.get(left.id).visible and W.get(first.id).visible)
    assert(T.tree():parent(copy.group) == T.tree():parent(first.group))
    W.close()
  ]])
  client:feed("gt")
  client:lua('assert(W.current().uri:find("epic://"))')
  client:feed("gTgT:toright<CR>")
  client:lua([[
    assert(W.current().id==last.id and W.get(first.id).visible and W.get(left.id).visible)
    assert(T.count()==2 and T.tree():parent(last.group)==T.tree():parent(first.group))
  ]])
  client:feed(":tofloat<CR>")
  client:lua("assert(W.current().id==last.id and W.current().floating)")
  client:feed(":totab<CR>")
  client:lua("assert(W.current().state==last.state and not W.current().floating and T.count()==3)")
  client:lua("W.open(left.resource,{tab=true})")
  client:lua("extra=W.current(); T.select(1,{scope='root'})")
  client:feed("<C-o>")
  client:wait(60)
  client:lua("assert(W.current().id==extra.id, 'jump back from context must restore the root tab')")
  client:feed("<C-i>")
  client:wait(60)
  client:lua("assert(W.current().id==last.id, 'jump forward must restore the nested tab')")
  client:lua("assert(T.visible() and T.visible(1)); T.toggle_bar()")
  client:lua("assert(not T.visible() and T.visible(1)); T.toggle_bar()")
  client:lua("T.select(1)")
  client:feed(":tabclose<CR>")
  client:lua('assert(W.current().uri:find("epic://"))')
  client:feed(":tabclose<CR>:tabclose<CR>")
  client:lua("assert(W.current().id==left.id and T.count()==2); T.next()")
  client:feed("<prefix>X")
  client:lua("assert(W.current().id==left.id and T.count()==1 and #W.list()==1 and not T.tree():group('context'))")
end

do
  local client = naive.headless.new { width = 227, height = 24 }
  client:open("/work/api")
  client:submit("Plan the release")
  client:notify("reply", { session = 1, text = "Ready" })
  client:lua([[
    local session = naive.sessions.list({ active = true })[1]
    naive.tools.call(session, nil, "start_epic", { title = "Release", items = {
      { section = "Plan", text = "Publish the changelog" },
    } })
  ]])
  client:feed("<Esc>")
  for _, visible in ipairs({ true, false }) do
    local function check(open)
      local screen = client:screen()
      assert((screen:find("Publish the changelog", 1, true) ~= nil) == open, screen)
      assert((screen:find("  Sessions ", 1, true) ~= nil) == visible, screen)
      assert(screen:find("Ready", 1, true), screen)
    end
    check(false)
    client:feed(":epics<CR>")
    check(true)
    for _, width in ipairs({ 231, 230, 130, 227 }) do
      client:resize(width, 24)
      check(true)
    end
    client:feed("q")
    check(false)
    if visible then client:feed("<prefix>b") end
  end
end
