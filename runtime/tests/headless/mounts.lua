for _, failure in ipairs({ "duplicate item ID", "row failed" }) do
  local app = naive.headless.new({ width = 110, height = 24 })
  app:open("/work/project")
  app:feed("<Esc>")
  app:lua([[
    local ui = naive.ui
    calls, weak = 0, setmetatable({}, { __mode = "v" })
    local resource=naive.resources.create {render=function(win)
      local b=naive.buffers.get_or_create(win.resource,"results")
      local function action() calls=calls+1 end
      local function copy() action(); return "result" end
      weak.action, weak.copy=action,copy
      return ui.document{key="results",buffer=b,activate_on_click=true,export_lines=copy,
        prepare=function()
          if b.revision==0 then
            naive.keymap.set("n","X",function() calls=calls+1 end,{buffer=b})
            naive.keymap.set("n","<CR>",function() calls=calls+1 end,{buffer=b,target="item"})
          end
          if failure=="duplicate item ID" then
            local row={id="test",lines={{id="test",text="Test result"}}}
            b:replace{row,row}
          elseif b.revision==0 then b:replace{{id="test",lines={{id="test",text="Test result"}}}} end
        end,
        decorate=function() if failure=="row failed" then error(failure) end end}
    end}
    naive.windows.open(resource,{split="right"})
  ]])
  local x, y
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    y = (y or -1) + 1
    local at = line:find("Test result")
    if at then x = utf8.len(line:sub(1, at - 1)); break end
  end
  app:click(assert(x), y)
  app:feed("XV")
  local function broken(code)
    local ok, err = pcall(app.lua, app, code)
    assert(not ok and tostring(err):find(failure, 1, true), tostring(err))
  end
  broken(([[
    assert(calls == 2, calls)
    key=naive.ui.cursor().list
    assert(naive.ui.document_action(key,function(ctx) saved=ctx.reader; assert(ctx.reader:copy()=="result") end))
    old = setmetatable({ weak.action, weak.copy }, { __mode = "v" })
    calls, failure = 0, %q
  ]]):format(failure))
  pcall(app.feed, app, "X")
  pcall(app.click, app, x, y)
  broken([[
    assert(not naive.ui.document_state(key), "published failed list")
    assert(not saved:copy() and calls == 0, "stale action")
    saved=nil
    collectgarbage("collect")
    collectgarbage("collect")
    assert(not next(old) and not next(weak), "held callbacks")
  ]])
  app:lua("failure = nil")
  app:lua([[
    assert(calls == 0)
    assert(naive.ui.document_action(key,function(ctx) assert(ctx.reader:copy()=="result") end))
  ]])
end

local root = naive.headless.new()
root:lua([[
  local ui = naive.ui
  local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"same")
  b:replace{{id="a",lines={{id="row",text="First"}}}}
  ui.root(function() return ui.document{key="same",buffer=b} end)
]])
root:feed("V")
root:lua([[
  assert(naive.ui.document_action("same",function(c) reader=c.reader; assert(reader:copy()=="First") end))
]])
root:lua([[
  assert(reader:copy()==nil)
  assert(naive.ui.document_action("same",function(c) assert(c.reader:copy()=="First") end))
]])

local app = naive.headless.new({ width = 120, height = 28 })
app:open("/work/project")
app:feed("<Esc>")
app:wait(50)
local ok, err = pcall(app.lua, app, [[
  closed, disposed, shown, hidden = 0, 0, 0, 0
  broken = true
  owners = setmetatable({}, { __mode = "v" })
  local session = naive.sessions.list()[1]
  for _, retained in ipairs({session.conversation, session.draft_resource}) do
    retained:on("dispose", function() lost_session = true end)
  end
  resource = naive.resources.get_or_create {
    uri = "test:shared",
    render = function(win)
      win.state.action = win.state.action or function() return win.id end
      owners[win.id] = win.state.action
      local b=naive.buffers.get_or_create(win.resource,"shared")
      return naive.ui.document{key="shared",buffer=b,
        prepare=function() if b.revision==0 then b:replace{{id="a",lines={{id="row",text="Shared"}}}} end end,
        decorate=function() assert(not broken,"first draw") end}
    end,
    on_close = function() closed = closed + 1 end,
  }
  resource:on("visible", function() shown = shown + 1 end)
  resource:on("hidden", function() hidden = hidden + 1 end)
  resource:on("dispose", function() disposed = disposed + 1 end)
  naive.windows.open(resource, { split = "right" })
]])
assert(not ok and tostring(err):find("first draw"), tostring(err))
pcall(app.wait, app, 25)
app:lua([[
  assert(shown == 0 and hidden == 0 and not naive.resources.visible(resource))
  broken = false
]])
app:lua([[
  first = naive.windows.find { resource = resource }.id
  naive.windows.open(resource, { tab = true })
]])
app:wait(100)
app:lua([[
  second = naive.windows.find { resource = resource, visible = true }.id
  assert(first ~= second and not naive.windows.visible(first))
  assert(shown == 1 and hidden == 0, ("visible %d, hidden %d"):format(shown, hidden))
]])
local function failing(code)
  local success, message = pcall(app.lua, app, code)
  assert(not success and tostring(message):find("bad layout", 1, true), tostring(message))
  for _ = 1, 5 do pcall(app.wait, app, 5) end
end
failing('restore = naive.ui.compose; naive.ui.compose = function() error("bad layout") end')
failing("naive.windows.close(second)")
failing([[
  assert(closed == 1 and disposed == 0 and hidden == 1)
  collectgarbage("collect")
  assert(naive.resources.states(resource)[first] and owners[first] and not owners[second])
  naive.windows.close(first)
]])
failing([[
  collectgarbage("collect")
  assert(closed == 2 and disposed == 1 and shown == 1 and hidden == 1)
  assert(not next(owners) and not lost_session)
]])
app:lua("naive.ui.compose = restore")
app:wait(25)
app:lua("assert(closed == 2 and disposed == 1 and not pcall(naive.windows.open, resource))")

local motion = naive.headless.new()
motion:open("/work/project")
motion:feed("<Esc>")
motion:lua([[
  local ui = naive.ui
  local items={}
  for i=1,10000 do items[i]={id=tostring(i),lines={{id="row",text="Item "..i}}} end
  local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"report")
  b:replace(items)
  naive.keymap.set("n","X",function()end,{buffer=b})
  local view=ui.document{key="report",buffer=b}
  ui.root(function() return view end)
  local move = table.move
  copies = 0
  table.move = function(source, first, last, ...)
    if source == items then copies = copies + last - first + 1 end
    return move(source, first, last, ...)
  end
]])
motion:feed("ggvjj")
motion:lua([[
  assert(copies == 0, copies)
  local rows = naive.ui.document_state("report")
  assert(rows.cursor.item=="3" and rows.anchor.item=="1" and rows.rows==10000)
  assert(naive.ui.document_action("report",function(c) assert(c.reader:copy()=="Item 1\nItem 2\nI") end))
]])

local fallback = naive.headless.new({ width = 110, height = 24 })
fallback:open("/work/project")
fallback:submit("hello")
fallback:notify("reply", { session = 1, text = "Still on screen" })
fallback:lua([[
  local s = naive.sessions.list()[1]
  chat, draft = s.conversation, s.draft_resource
  plugin = naive.resources.create { render = function() return naive.ui.text("Plugin") end }
  naive.windows.open(plugin, { split = "right" })
]])
fallback:wait(50)
fallback:lua([[
  events = {}
  for name, r in pairs({ chat = chat, draft = draft, plugin = plugin }) do
    assert(naive.resources.visible(r), name)
    for _, event in ipairs({ "visible", "hidden", "dispose" }) do
      r:on(event, function() events[#events + 1] = name .. ":" .. event end)
    end
  end
  function check(shown)
    assert(naive.resources.visible(chat) == shown and naive.resources.visible(draft) == shown)
    assert(naive.resources.visible(plugin) == shown)
    assert(naive.windows.visible(naive.windows.find { resource = plugin }.id) == shown)
  end
]])
local function fail(code)
  local ok, err = pcall(fallback.lua, fallback, code)
  assert(not ok and tostring(err):find("bad layout", 1, true), tostring(err))
end
fail('restore = naive.ui.compose; naive.ui.compose = function() error("bad layout") end')
fail("check(false)")
fallback:lua("check(false); naive.ui.compose = restore")
fallback:wait(100)
fallback:lua([[
  check(true)
  assert(#events == 6, table.concat(events, ","))
  for _, name in ipairs({ "chat", "draft", "plugin" }) do
    local log = {}
    for _, event in ipairs(events) do
      if event:find(name .. ":", 1, true) then log[#log + 1] = event end
    end
    assert(table.concat(log, ",") == name .. ":hidden," .. name .. ":visible", table.concat(events, ","))
  end
]])

do
  local app = naive.headless.new { width = 100, height = 24 }
  app:open("/work/plugin")
  app:feed("<Esc>")
  app:lua([[
    local ui = naive.ui
    local resource = naive.resources.create {
      render = function(win)
        local doc = ui.document { key = "results", buffer = win.primary }
        local view = win.view
        assert(not pcall(view, win))
        local body = win:view(doc)
        assert(not pcall(view, win, doc))
        assert(not pcall(view, win))
        return ui.column { ui.text("Plugin heading", { height = 1 }), body }
      end,
    }
    local buffer = naive.buffers.get_or_create(resource, "results")
    buffer:replace { { id = "one", lines = { { id = "row", text = "Plugin result" } } } }
    naive.windows.open(buffer, { split = "right" })
  ]])
  local screen = app:screen()
  assert(screen:find("Plugin heading", 1, true) and screen:find("Plugin result", 1, true), screen)
end
