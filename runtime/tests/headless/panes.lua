local app = naive.headless.new { width = 126, height = 22 }
app:open("/work/project")
app:submit("Read the changes")
app:notify("reply", { session = 1, text = ("Line of context.\n"):rep(80) })
app:feed("<Esc>iKeep this draft<Esc>")
app:lua([[
  local ui = naive.ui
  panes = require("naive.panes")
  local conversation = naive.sessions.list({active=true})[1].conversation
  function window(key,resource)
    return {kind="window",key=key,resource=resource,min_width=14,min_height=4}
  end
  function report(name)
    local buffer
    local r = naive.resources.get_or_create {uri="sample://"..name, title=name, render=function(win)
      return ui.document {key="body", buffer=buffer,start="top"}
    end}
    local rows = {}
    for i=1,100 do rows[i]={id="r"..i,lines={{id="line",text=name.." hunk "..i}}} end
    rows[1].folded,rows[2].parent=false,"r1"
    buffer=naive.buffers.get_or_create(r,"report")
    buffer:replace(rows)
    return r
  end
  a,b,goal = report("PR #141"),report("PR #155"),report("Goal")
  local function open(resource,split)
    return tree:open(resource,{split=split,source=naive.windows.find{group="chat"}})
  end
  local function ref(resource)
    local span = ui.span(naive.resources.title(resource),"accent")
    span.on_click=function() open(resource) end
    return span
  end
  local chat=window("chat",conversation)
  chat.render=function(win)
    return ui.column{ ui.text({{ref(a),ui.span("   "),ref(b)}},{height=1}),win:view(),
      require("naive.components.composer")(win.context) }
  end
  tree=panes.new("test",chat)
  calls={}
  tree:register(function(req)
    assert(req.session==1 and req.source.group=="chat" and req.kind=="sample")
    table.insert(calls,req.uri)
    return {group="context",size=45,min_width=24,collapse_below=24,min_height=4}
  end)
  naive.keymap.set("n","Q",function() open(goal) end)
  naive.keymap.set("n","W",function() open(b,"right") end)
  ui.root(function(ctx) return tree:render(ctx) end)
  tree:focus("chat")
  function active()
    return assert(naive.windows.current()).group
  end
  function snapshot(key)
    local win=assert(naive.windows.find{group=key})
    local name="@window:"..win.id..":body"
    local read=assert(ui.document_state(name),name)
    return {state=win.state,id=win.id,key=name,cursor=read.cursor.item,top=read.top.item}
  end
]])
local function check(code)
  local ok, err = pcall(app.lua, app, code)
  assert(ok, tostring(err) .. "\n" .. app:screen())
  assert(type(app:inspect().notice) ~= "string", tostring(app:inspect().notice))
end
local function width(group)
  assert(group)
  local id = tonumber(app:lua(("=naive.windows.find{group=%q}.id"):format(group)))
  for _, w in ipairs(app:inspect().windows) do
    if w.id == id or w.key == "@window:" .. id .. ":body" then
      return w.bounds[3]
    end
  end
  error(app:screen())
end
app:feed("gg25j")
check([[
  chat=naive.windows.current()
  assert(chat.group=="chat")
  function history() return naive.ui.document_state("@window:"..chat.id..":naive.history") end
  before=history()
  assert(before.cursor and not before.follow)
]])
app:click(2, 0)
check([[
  context=tree:group("context")
  first=active()
  assert(context.active==1 and #context.children==1 and first==context.children[1].key)
  assert(naive.ui.document_action(snapshot(first).key,function(ctx) ctx.reader:fold("r1",true) end))
]])
local first = app:lua("print(first)"):match("%S+")
app:drag(45, 8, 50, 8)
assert(width("chat") == 50, app:screen())
app:feed("40j10k")
check([[
  saved=snapshot(first)
  assert(saved.cursor~="r1" and saved.top~="r1")
  function preserved()
    local now=snapshot(first)
    assert(now.id==saved.id and now.state==saved.state)
    assert(now.cursor==saved.cursor and now.top==saved.top,now.cursor.."/"..now.top)
    assert(naive.ui.document_action(now.key,function(ctx) assert(ctx.reader:folded("r1")) end))
  end
]])
app:feed("Q")
check([[assert(context.active==2 and naive.windows.current().resource==goal)]])
app:click(12, 0)
check([[assert(context.active==3 and naive.windows.current().resource==b); third=active()]])
app:click(2, 0)
check([[
  assert(context.active==1 and #context.children==3 and active()==first)
  assert(table.concat(calls,",")=="sample://PR #141,sample://Goal,sample://PR #155,sample://PR #141")
  preserved()
]])
assert(width("chat") == 50)
app:feed("W")
check([[
  pair=context.children[1]
  assert(pair.kind=="split" and pair.children[1].key==first)
  assert(naive.windows.current().resource==b and active()~=third)
  assert(naive.windows.current().id~=naive.windows.find{group=third}.id)
  preserved()
]])
app:drag(50, 6, 116, 6)
assert(width("chat") == 76 and width(first) == 24, app:screen())
app:resize(40, 14)
check([[assert(active()==pair.children[2].key)]])
app:resize(126, 22)
assert(width("chat") == 76)
app:drag(76, 6, 50, 6)
assert(app:screen():find("│  PR #141    Goal    PR #155", 1, true), app:screen())
app:click(64, 0)
check([[
  assert(context.active==2 and naive.windows.current().resource==goal)
  assert(naive.windows.find{group="chat"}.id==chat.id and naive.sessions.draft(1)=="Keep this draft")
  assert(history().cursor.line==before.cursor.line and history().top.line==before.top.line)
  tree:last()
]])
check([[assert(context.active==1); tree:close(pair.children[2].key)]])
check([[preserved(); tree:move(first,{target=third,split="right"})]])
check([[preserved(); tree:move(first,{target=tree.root.key,overlay=true})]])
check([[preserved(); assert(naive.windows.current().floating);tree:move(first,{group="context"})]])
check([[preserved(); assert(not naive.windows.current().floating);tree:zoom()]])
assert(width(first) == 126)
check([[preserved();tree:zoom()]])
check([[preserved();tree:close()]])
check([[assert(not naive.windows.find{group=first} and active()==third);tree:close()]])
check([[assert(naive.windows.current().resource==goal);tree:close()]])
check([[assert(active()=="chat" and tree.root.key=="chat" and not tree:group("context"))]])

check([[
  a,b,goal=report("one"),report("two"),report("three")
  local function tabs(name, left, right)
    return {kind="tabs",name=name,children={window(name.."1",left),window(name.."2",right)}}
  end
  local split={kind="split",direction="right",key="pair",children={tabs("left",a,b),tabs("right",goal,b)}}
  tree=panes.new("nested",{kind="tabs",children={split,window("single",a)}})
  tree:focus("right1")
]])
app:drag(63, 7, 73, 7)
assert(width("left1") == 73, app:screen())
check([[tree:next()]])
check([[assert(active()=="right2");tree:focus("left1")]])
check([[tree:previous()]])
check([[
  assert(active()=="left2" and tree:group("right").active==2 and tree:group("right").history==1)
  tree:last()
]])
assert(width("left1") == 73)
check([[assert(active()=="left1" and tree:group("right").active==2); tree:swap("pair")]])
assert(width("right2") == 52 and width("left1") == 73)
check([[
  local json=naive.json
  local state=json.decode(json.encode(tree:save()))
  tree=panes.restore(state,function(leaf) return naive.resources.get_or_create{uri=leaf.resource} end)
  tree:focus("single")
]])
check([[tree:focus("left1")]])
check([[
  assert(tree:group("right").history==1 and tree:group("left").active==1)
  tree:close()
]])
check([[assert(active()=="left2" and tree:group("right").active==2);tree:close()]])
check([[assert(active()=="right2" and not tree:get("pair"));tree:focus("single")]])
check([[assert(active()=="single");tree:next()]])
check([[assert(active()=="right2");tree:last()]])
check([[assert(active()=="right1");tree:close(tree:group("right").key)]])
check([[assert(active()=="single" and tree.root.active==1 and #tree.root.children==1)]])

check([[
  function comparison()
    local doc=tree:get("single").resource
    return {kind="split",key="pair",size=32,children={window("base",doc),window("copy",doc)}}
  end
  tree:split("single",comparison(),{split="down"})
]])
assert(width("base") == 32, app:screen())
app:drag(32, 18, 48, 18)
assert(width("base") == 48, app:screen())
check([[tree:close("pair")]])
check([[
  assert(active()=="single" and not naive.windows.find{group="base"} and not naive.windows.find{group="copy"})
  tree:overlay("single",comparison())
]])
assert(width("base") == 32, app:screen())
check([[tree:close("pair")]])
check([[assert(active()=="single")]])

local terminal = naive.headless.new()
terminal:open("/work/project")
terminal:feed("<Esc>:shell<CR>")
terminal:lua([[term=naive.terminals.list()[1]; naive.tabs.agent()]])
terminal:lua([[
  local conversation=naive.sessions.list({active=true})[1].conversation
  tree=require("naive.panes").new("shell",{kind="tabs",children={
    {kind="window",key="agent",resource=conversation},{kind="window",key="pty",resource=term.resource}
  }})
  naive.ui.root(function(ctx) return tree:render(ctx) end)
  tree:focus("pty")
]])
assert(terminal:inspect().mode == "Terminal")
terminal:lua([[id=naive.windows.current().id;tree:previous()]])
terminal:lua(
  [[assert(not naive.windows.get(id).visible and naive.terminals.list()[1].resource==term.resource);tree:next()]]
)
assert(terminal:inspect().mode == "Terminal")
terminal:lua([[assert(naive.windows.current().id==id);tree:close()]])
terminal:lua([[assert(not naive.windows.get(id) and naive.terminals.list()[1].id==term.id)]])
