local failures = {}
local function check(name, test)
  local ok, why = pcall(test)
  if not ok then
    failures[#failures + 1] = name .. " " .. tostring(why):sub(1, 240)
  end
end
for _, gesture in ipairs { "<CR>", "i", "click" } do
  check("welcome opens the project picker with " .. gesture, function()
    local app = naive.headless.new { width = 90, height = 22 }
    app:feed("<Esc>")
    assert(app:screen():find("yet here you are.", 1, true))
    if gesture == "click" then
      app:click(72, 18)
    else
      app:feed(gesture)
    end
    assert(app:screen():find("New session · Choose project", 1, true))
  end)
end

local function start(setup)
  local app = naive.headless.new { width = 90, height = 30, backend = "history" }
  app:open("/work/review")
  app:lua([[
    naive.g.hide_sidebar=true
    T=naive.transcript
    ui=naive.ui
    function state() return ui.document_state("@window:"..naive.windows.current().id..":naive.history") end
  ]] .. (setup or ""))
  app:submit("Review")
  return app
end

check("native subagents refresh while the parent is running", function()
  local app = start()
  local function agent(id, status)
    app:notify("tool", {
      id = id, kind = "agent", title = "Delegate", status = status,
      data = { agent = { id = id, provider = "codex", title = id, spawn = true } },
    })
  end
  local function expect_row(title, status)
    for _ = 1, 20 do
      if app:screen():match(title .. "%s+" .. status) then return end
      app:wait(10)
    end
    error("Missing picker row " .. title .. " " .. status .. "\n" .. app:screen())
  end
  agent("Read", "running")
  app:feed("<Esc>gas")
  expect_row("Read", "Running")
  agent("Audit", "running")
  expect_row("Audit", "Running")
  agent("Read", "completed")
  expect_row("Read", "Completed")
  assert(app:inspect().sessions == 1 and app:lua("=naive.sessions.list({ id = 1 })[1].busy") == "true")
end)

check("duplicate", function()
  local app = start([[
 T.render=function(turn)
   local r={ui.item(turn.prompt)}
   if turn.index==2 then return {ui.text("x",{key="n"}),ui.text("y",{key="n"})} end
   for _,item in ipairs(turn.items) do r[#r+1]=ui.item(item) end
   return r
 end
 ]])
  app:notify("finish", {})
  app:submit("Bad projection")
  app:notify("append", { text = "hello" })
  app:notify("append", { text = " world" })
  app:notify("finish", {})
  app:submit("Next")
  local s = app:screen()
  for _, label in ipairs { "Review", "Bad projection", "hello world", "Next", "Lua ·" } do
    assert(s:find(label, 1, true), label)
  end
  assert(not s:find("hellohello", 1, true))
end)
local function check_history(app, labels, warning)
  local screen = app:screen()
  for _, label in ipairs(labels) do
    assert(screen:find(label, 1, true), label .. "\n" .. screen)
  end
  local _, count = screen:gsub("Lua ·", "")
  assert(count == (warning and 1 or 0), screen)
end
for _, kind in ipairs { "deploy", "thinking", "compaction" } do
  check(kind .. " title", function()
    local app = start([[T.register("deploy",function(item) return {summary=item.title} end)]])
    app:notify("tool", { kind = kind, id = "one", title = "Deploy\nweb", text = "details" })
    app:notify("append", { text = "response" })
    check_history(app, { "Review", "Deploy web", "response" })
    if kind ~= "compaction" then
      app:feed("<Esc><C-k>gg]iza")
      check_history(app, { "Deploy web", "details", "response" })
    end
  end)
end
check("single line spans", function()
  local app = start([[
    T.render=function(turn) return {ui.item(turn.prompt),
      ui.text({{ui.span("one\ntwo")}, "three\rfour"}, {key="text"}),
      ui.fold{key="tasks",summary={ui.span("Build\nresults")},children={ui.text("ok",{key="result"})}}
    } end
  ]])
  check_history(app, { "Review", "one two", "three four", "Build results" })
end)
check("summary action", function()
  local app = start([[
    T.register("deploy",function() return {summary={{text="Run",action="link"}}} end)
  ]])
  app:notify("tool", { kind = "deploy", id = "one", title = "Deploy", text = "output" })
  app:feed("<Esc><C-k>gg]iza")
  check_history(app, { "Review", "Run", "output" })
end)
for name, block in pairs {
  ["empty key"] = [[ui.text("extra",{key=""})]],
  ["empty fold key"] = [[ui.fold{key="",summary="extra",children={}}]],
  ["empty lines"] = [[ui.text({},{key="empty"})]],
  ["invalid bytes"] = [[ui.fold{key="tasks",summary={ui.span("\255")},children={}}]],
  ["invalid style"] = [[ui.fold{key="tasks",summary={ui.span("Build",{})},children={}}]],
} do
  check(name, function()
    local app = start(([[
      T.render=function(turn)
        if turn.index~=2 then return T.views.full(turn) end
        local nodes=T.views.full(turn)
        nodes[#nodes+1]=%s
        return nodes
      end
    ]]):format(block))
    app:notify("finish", {})
    app:submit("Second")
    app:notify("append", { text = "middle" })
    app:notify("append", { text = " reply" })
    app:notify("finish", {})
    app:submit("Third")
    app:notify("append", { text = "afterwards" })
    check_history(app, { "Review", "Second", "middle reply", "Third", "afterwards" }, true)
    assert(not app:screen():find("middlemiddle"))
  end)
end
check("invalid renderer update", function()
  local app = start([[
    T.register("deploy",function(item)
      return {summary={ui.span(item.title, item.status=="completed" and {} or "info")}}
    end)
  ]])
  app:notify("tool", { kind = "deploy", id = "one", title = "Started", status = "running", text = "log" })
  check_history(app, { "Started" })
  app:notify("tool", { kind = "deploy", id = "one", title = "Finished", text = "log" })
  app:notify("append", { text = "later" })
  check_history(app, { "Review", "Finished", "later" }, true)
end)
check("invalid folded body", function()
  local app = start([[
    T.register("deploy", function(item)
      return {summary=item.title,body={format="code",language={}}}
    end)
  ]])
  app:notify("tool", { kind = "deploy", id = "one", title = "Deploy", text = "tool output" })
  app:notify("tool", { id = "two", title = "Other", text = "sibling output" })
  check_history(app, { "Review", "Deploy", "Other" })
  app:feed("<Esc><C-k>gg]iza]iza")
  app:notify("append", { text = "later" })
  check_history(app, { "Review", "Deploy", "Other", "sibling output", "later" }, true)
end)
local patch = "@@ -10,2 +10,2 @@\n ctx\n-old line\n+new line"
for _, status in ipairs { "failed", "running", "interrupted" } do
  check(status .. " preview", function()
    local app = start()
    app:notify(
      "tool",
      { id = "log", title = "Build", status = status, text = "hidden\nerror[E0308]: mismatched types\nend of log\n" }
    )
    local s = app:screen()
    assert(not s:find("hidden") and s:find("error[E0308]", 1, true) and s:find("end of log"))
    app:feed("<Esc><C-k>gg]iza")
    s = app:screen()
    assert(s:find("hidden") and not s:match("end of log.*end of log"))
  end)
end
check("edit", function()
  local app = start()
  app:notify("tool", { kind = "edit", id = "changes", title = "Edit", text = patch })
  app:feed("<Esc><C-k>gg]iza")
  assert(app:screen():find("11 -old line", 1, true) and app:screen():find("11 +new line", 1, true))
  app:feed("jV3jy")
  app:lua(("assert(naive.registers.get().text==%q,naive.registers.get().text)"):format(patch))
end)
check("header width", function()
  local app = start()
  app:notify(
    "tool",
    { id = "build", title = "Run  cargo build", status = "failed", data = { exit_code = 101 }, text = "line 1\nline 2" }
  )
  assert(app:screen():find("exit 101", 1, true))
  app:feed("<Esc><C-k><C-w>v")
  local _, count = app:screen():gsub("exit 101", "")
  assert(count == 2, app:screen())
end)
check("fold command", function()
  local app = start([[naive.keymap.set("n","Q","<Cmd>transcript.toggle_fold<CR>")]])
  app:notify("tool", { id = "run", title = "Build", text = "command output" })
  app:feed("<Esc><C-k>gg]iQ")
  assert(app:screen():find("command output"))
  app:feed("Q")
  assert(not app:screen():find("command output"))
end)
for _, pair in ipairs {
  { "ia", "Hello" },
  { "aa", "Hello" },
  { "ip", "Review" },
  { "ap", "Review" },
  { "is", "User: Review\n\nAssistant: Hello\n\nUser: Next" },
  { "id", patch },
  { "iz", "custom Review" },
  { "y", "Review" },
} do
  check("y" .. pair[1], function()
    local app = start()
    app:notify("tool", { kind = "edit", id = "changes", title = "Edit", text = patch })
    app:notify("append", { text = "Hello" })
    app:notify("finish", {})
    app:submit("Next")
    app:lua([[require("naive.objects").object("iz",function(turns) return "custom "..turns[1].prompt end)]])
    app:feed("<Esc><C-k>ggy" .. pair[1])
    app:lua(("assert(naive.registers.get().text==%q,naive.registers.get().text)"):format(pair[2]))
  end)
end
check("projection", function()
  local app = start([[
 T.render=function(turn,v)
   return {ui.text("view "..v.window.." width "..v.width,{key="window"})}
 end
 ]])
  assert(app:screen():find("width 90"))
  app:resize(50, 22)
  assert(app:screen():find("width 50"))
end)
check("formats", function()
  local app = start([[
 T.render=function()
   return {ui.text("src/lib.rs:17:needle",{key="s",format="search"}),
    ui.text("@@ -7 +7 @@\n-old\n+new",{key="d",format="diff"}),
    ui.text("\27[31mfailure\27[0m",{key="shell",format="shell"}),
    ui.text("let i = 1;",{key="code",format="code",language="rs"}),
    ui.text("**bold**",{key="md",format="markdown"}),
    ui.text("**plain**",{key="p",format="plain"}),
    ui.text({{ui.span("start"),ui.span(("x"):rep(90).."clipped")}}, {key="clip"})}
 end
 ]])
  local s = app:screen()
  for _, label in ipairs { "src/lib.rs", "17  needle", "7 +new", "failure", "let i = 1;", "bold", "**plain**", "start" } do
    assert(s:find(label, 1, true), label)
  end
  for _, label in ipairs { "[31m", "**bold**", "clipped" } do
    assert(not s:find(label, 1, true), label)
  end
end)
check("window identity", function()
  local app = start([[
 T.render=function(turn,v)
   return {ui.text("view "..v.window,{key="window"})}
 end
 ]])
  app:feed("<Esc><C-k><C-w>v")
  local a, b = app:screen():match("view (%d+).*view (%d+)")
  assert(a and b and a ~= b)
end)
check("links disabled", function()
  local app = start([[T.actions=nil T.on_click=function() clicked=true end]])
  app:notify("append", { text = "[target](https://example.org)" })
  for x, y, c in app:cells() do
    if c == "t" then
      app:click(x, y)
    end
  end
  app:lua("assert(not clicked)")
end)
check("compact gap", function()
  local app = start("T.render=T.views.compact")
  app:notify("tool", { id = "1", title = "Build", text = "contents" })
  assert(app:screen():match("Review[^\n]*\n *\n"))
end)
check("footer", function()
  local app = start([[T.footer=function() return rows end]])
  app:lua("empty=state().height rows={'one','two','three','four'}")
  assert(app:screen():find("four"))
  app:lua("assert(state().height==empty-4) rows={}")
  app:lua("assert(state().height==empty)")
  app:lua("rows={'1','2','↓ New messages'}")
  assert(app:screen():find("↓ New messages"))
end)
local counted = [[
 local start=naive.buffers.markdown
 active,peak,total=0,0,0
 naive.buffers.markdown=function(opts)
   local job=start(opts)
   active,total=active+1,total+1
   peak=math.max(peak,active)
   return {append=function(_,...) return job:append(...) end,resize=function(_,...) return job:resize(...) end,
     close=function() active=active-1 job:close() end,poll=function() return job:poll() end}
 end
]]
local large = ("a paragraph\n\n"):rep(750) .. "done"
local function wait_for_workers(app)
  for _ = 1, 200 do
    if app:lua("=active") == "0" then
      return
    end
    app:wait(25)
  end
  app:lua([[assert(active==0, ("workers still active %d, peak %d, started %d"):format(active,peak,total))]])
end
check("finished answer", function()
  local app = start(counted)
  app:notify("tool", { kind = "message", title = "", id = "answer", text = large })
  wait_for_workers(app)
  app:lua("assert(total==1 and active==0)")
  app:notify("tool", { id = "log", title = "Build", text = "later" })
  app:lua("assert(total==1 and active==0,total)")
end)
check("running footer", function()
  local app = start()
  app:notify("append", { text = ("earlier\n"):rep(60) })
  app:feed("<Esc><C-k>gg")
  app:wait(30)
  app:notify("append", { text = "new text" })
  assert(app:screen():find("↓ New messages", 1, true), app:screen())
end)
check("inactive projection", function()
  local app = start(counted)
  app:notify("append", { text = large })
  for _, name in ipairs { "compact", "summary", "minimal", "full" } do
    app:lua("T.render=T.views." .. name)
    app:lua("assert(active<=1,active)")
  end
  app:lua("T.invalidate() assert(active==0)")
end)
check("workers", function()
  local app = start(counted)
  app:notify("append", { text = large })
  for _, name in ipairs { "compact", "summary", "minimal", "full" } do
    app:lua("T.render=T.views." .. name)
  end
  for _ = 1, 10 do
    app:lua("T.invalidate()")
  end
  app:notify("finish", {})
  wait_for_workers(app)
  app:lua("assert(total>0 and active==0,active)")
end)
check("resize pool", function()
  local app = start(counted)
  for i = 1, 60 do
    app:notify("append", { text = large .. large })
    app:notify("finish", {})
    if i < 60 then
      app:submit("Read " .. i)
    end
  end
  wait_for_workers(app)
  app:lua("peak,total=0,0")
  app:resize(60, 25)
  wait_for_workers(app)
  app:lua("assert(peak<=4,peak) assert(total==1,total) assert(active==0,active)")
end)
check("summary reveals failed attempts with za", function()
  local app = start("T.render=T.views.summary")
  app:notify("tool", { id = "one", title = "First attempt", status = "failed", text = "Missing package" })
  app:notify("tool", { id = "two", title = "Retry", status = "failed", text = "Unknown test target" })
  app:notify("tool", { id = "three", title = "Run tests", text = "8 passed" })
  app:notify("append", { text = "All tests passed." })
  app:notify("finish", {})
  check_history(app, { "3 tool calls · 2 errors", "All tests passed." })
  assert(not app:screen():find("Missing package"), app:screen())
  app:feed("<Esc><C-k>gg]iza")
  check_history(app, { "Missing package", "Unknown test target", "Run tests", "All tests passed." })
  app:feed("za")
  assert(not app:screen():find("Unknown test target"), app:screen())
end)
check("group projection in a plugin", function()
  local app = start([[
    local function done(turn) return turn.status == "done" end
    T.render = {
      join = function(prev, next) return done(prev) and done(next) end,
      render = function(turns, view)
        if not done(turns[1]) then return T.views.full(turns[1], view) end
        if #turns == 3 then error("invalid group") end
        local children = {}
        for i, turn in ipairs(turns) do
          children[#children + 1] = ui.item(turn.prompt)
          if i < #turns then children[#children + 1] = ui.item(turn.items[1]) end
        end
        return {
          ui.fold { key = "checks", summary = { ui.span("Checks " .. #turns) }, children = children },
          ui.item(turns[#turns].items[1]),
        }
      end,
    }
  ]])
  app:notify("append", { text = "First answer" })
  app:notify("finish", {})
  app:submit("Second question")
  app:notify("append", { text = "Second answer" })
  app:notify("finish", {})
  check_history(app, { "Checks 2", "Second answer" })
  assert(not app:screen():find("First answer"), app:screen())
  app:submit("Third question")
  app:notify("append", { text = "Third answer" })
  app:notify("finish", {})
  check_history(app, { "invalid group", "Review", "First answer", "Second answer", "Third answer" }, true)
end)
check("a plugin can split groups with join", function()
  local app = start([[
    local function done(turn) return turn.status == "done" end
    T.render = {
      join = function(prev, next) return done(prev) and done(next) and prev.index ~= 2 end,
      render = function(turns, view)
        if not done(turns[1]) then return T.views.full(turns[1], view) end
        local children = {}
        for i, turn in ipairs(turns) do
          children[#children + 1] = ui.item(turn.prompt)
          if i < #turns then children[#children + 1] = ui.item(turn.items[1]) end
        end
        return {
          ui.fold {
            key = "checks",
            summary = #turns == 1 and "Single" or ("Batch of " .. #turns),
            children = children,
          },
          ui.item(turns[#turns].items[1]),
        }
      end,
    }
  ]])
  for i = 1, 3 do
    if i > 1 then app:submit("Check " .. i) end
    app:notify("append", { text = "Answer " .. i })
    app:notify("finish", {})
  end
  check_history(app, { "Batch of 2", "Answer 2", "Single", "Answer 3" })
  assert(not app:screen():find("Answer 1"), app:screen())
end)
check("splitting a group on invalidate assigns distinct prefixes to each resulting group", function()
  local app = start([[
    grouped = true
    T.render = {
      join = function(prev, next) return grouped and prev.status == "done" and next.status == "done" end,
      render = function(turns, view)
        if turns[1].status ~= "done" then return T.views.full(turns[1], view) end
        local children = {}
        for i, turn in ipairs(turns) do
          children[#children + 1] = ui.item(turn.prompt)
          if i < #turns then children[#children + 1] = ui.item(turn.items[1]) end
        end
        return {
          ui.fold { key = "checks", summary = "Group " .. #turns, children = children },
          ui.item(turns[#turns].items[1]),
        }
      end,
    }
  ]])
  for i = 1, 3 do
    if i > 1 then app:submit("Check " .. i) end
    app:notify("append", { text = "Answer " .. i })
    app:notify("finish", {})
  end
  check_history(app, { "Group 3", "Answer 3" })
  app:lua("grouped = false; naive.transcript.invalidate()")
  check_history(app, { "Group 1", "Answer 1", "Answer 2", "Answer 3" })
  assert(select(2, app:screen():gsub("Group 1", "")) == 3, app:screen())
end)
check("summary folds initial delegation acknowledgement and preserves late replies after another prompt", function()
  local app = start([[
    T.render = T.views.summary
    function report_from(source_idx, session_uuid, text)
      local source = naive.sessions.turns(1, { last = 1, through = source_idx, items = 0 })[1]
      local p = require("naive.reports").results {
        {
          title = "Sync audit",
          agent = "codex",
          session = session_uuid,
          source_turn = source and source.uuid,
          status = "completed",
          text = text,
        },
      }
      naive.sessions.follow_up(1, p.text, { origin = p.origin })
    end
  ]])
  app:notify("tool", { id = "d1", kind = "agent", title = "Delegate Sync audit", data = { agent = { session = "child-1" } } })
  app:notify("append", { text = "I'll check session sync." })
  app:notify("finish", {})
  app:lua([[report_from(1, "child-1", "Sync verified")]])
  app:notify("tool", { id = "epic", kind = "tool", title = "Update epic", text = "Updated" })
  app:notify("finish", {})
  app:lua([[report_from(1, "child-1", "Final check")]])
  app:notify("append", { text = "Yes, pair the laptop." })
  app:notify("finish", {})
  check_history(app, { "Review", "2 agent updates · 1 tool call · 1 delegation", "Yes, pair the laptop." })
  assert(not app:screen():find("I'll check session sync.", 1, true), app:screen())
  assert(not app:screen():find("Update epic", 1, true), app:screen())
  app:feed("<Esc><C-k>Gyia")
  app:lua([[assert(naive.registers.get().text == "Yes, pair the laptop.", naive.registers.get().text)]])
  app:feed("gg]iza")
  check_history(app, { "I'll check session sync.", "Update epic", "Yes, pair the laptop." })
  local screen = app:screen()
  assert(screen:find("Delegate Sync audit[^\n]*\n%s*\n%s*I'll check session sync%.\n%s*\n[^\n]*Sync audit"), screen)
  app:feed("za")
  app:submit("What port?")
  app:notify("append", { text = "Use 8080." })
  app:notify("finish", {})
  app:lua([[report_from(1, "child-1", "Late detail")]])
  app:notify("append", { text = "Late sync note." })
  app:notify("finish", {})
  check_history(app, { "What port?", "Use 8080.", "1 agent update", "Late sync note." })
end)
check("a completed review and subsequent calls stay inside the agent series", function()
  local app = start([[
    T.render=T.views.summary
    function update()
      local report = require("naive.reports").message(naive.sessions.list()[1], "Progress", false)
      naive.sessions.follow_up(1, report.text, { origin = report.origin })
    end
  ]])
  local function answer(text)
    app:notify("append", { text = text })
    app:notify("finish", {})
  end
  answer("Checking both clients.")
  app:lua("update()")
  answer("Still checking.")
  app:lua("update()")
  app:notify("tool", { id = "test", title = "Test", text = "Passed" })
  app:notify(
    "tool",
    { id = "review", kind = "tool", title = "Request review", data = { tool = "naive_request_review" } }
  )
  app:notify("tool", { id = "sync", kind = "tool", title = "Update epic", data = { tool = "naive_update_epic" } })
  answer("Ready to review.")
  app:lua("update()")
  answer("Documentation ready.")
  check_history(app, { "3 agent updates · 3 tool calls", "Documentation ready." })
  for _, label in ipairs { "Still checking.", "Request review", "Update epic", "Ready to review." } do
    assert(not app:screen():find(label, 1, true), app:screen())
  end
  assert(select(2, app:screen():gsub("Worked", "")) == 1, app:screen())
  app:feed("<Esc><C-k>gg]iza")
  check_history(app, { "Still checking.", "Request review", "Update epic", "Ready to review.", "Documentation ready." })
end)
check("custom summary follows the live tool", function()
  local app = start([[
    T.register("build", function(item, view)
      assert(not view.expanded or not view.live_preview)
      return {summary = (view.live_preview and "Live " or "Past ") .. item.title}
    end)
  ]])
  app:notify("tool", {kind="build", id="a", title="one", text="log"})
  check_history(app, {"Live one"})
  app:notify("tool", {kind="build", id="b", title="two", text="log"})
  check_history(app, {"Past one", "Live two"})
  app:notify("finish", {})
  check_history(app, {"Past one", "Past two"})
end)
check("thinking previews the latest rows and expands as Markdown", function()
  local app = start()
  local function thought(status, title, text)
    app:notify("tool", { kind = "thinking", id = "reason", title = title, status = status, text = text })
  end
  thought("running", "Thinking…", "")
  check_history(app, { "Thinking…" })
  thought("running", "Thinking…", "first\nsecond\nlast")
  check_history(app, { "Thinking…", "second", "last" })
  assert(not app:screen():find("first"))
  thought("completed", "Thought for 12s", "**Done**")
  check_history(app, { "Thought for 12s" })
  assert(not app:screen():find("Done") and not app:screen():find("second"))
  app:feed("<Esc><C-k>gg]iza")
  check_history(app, { "Done" })
  assert(not app:screen():find("**Done**", 1, true))
end)
check("projected bodies use the selected formatter", function()
  local app = start([[
    local highlight=naive.syntax.highlight
    naive.syntax.highlight=function(text, language)
      highlighted=language
      return highlight(text, language)
    end
    T.bodies.build=function(item, view)
      assert(item.text==nil and view.expanded)
      return {format="code",language="json"}
    end
  ]])
  app:notify("tool",{kind="build",id="build",title="Read manifest",text='{"ok":true}'})
  app:feed("<Esc><C-k>gg]iza")
  check_history(app,{'{"ok":true}'})
  app:lua([[assert(highlighted=="json")]])
  for _,case in ipairs({
    {text="\27[31mfailed\27[0m",data={command="build"},expected="failed"},
    {text="src/main.rs:42:needle",data={actions={{type="search"}}},expected="42  needle"},
  }) do
    app:notify("tool",{kind="command",id=case.expected,title="Run",text=case.text,data=case.data})
    app:feed("Gza")
    check_history(app,{case.expected})
    assert(not app:screen():find("[31m",1,true))
  end
end)
assert(#failures == 0, table.concat(failures, "\n"))
