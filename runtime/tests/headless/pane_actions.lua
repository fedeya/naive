local failures = {}
local function case(name, run)
  local client = naive.headless.new { width = 100, height = 24 }
  client:open("/work/project")
  client:feed("<Esc>")
  client:lua([[
    ui=naive.ui
    panes=require("naive.panes")
    wins=naive.windows
    chat=naive.sessions.list({active=true})[1].conversation
    function leaf(key,resource)
      return {kind="window",key=key,resource=resource or chat,min_width=30}
    end
    function tabs(key,...)
      return {kind="tabs",key=key,name=key,children={...}}
    end
    function pair(a,b)
      return {kind="split",key="pair",children={a,b}}
    end
    function install(root)
      tree=panes.new("demo",root)
      ui.root(function(ctx) return tree:render(ctx) end)
    end
    function named(name)
      return naive.resources.get_or_create{uri="view://"..name,render=function(win)
        return ui.scroll{key="body",text=name}
      end}
    end
  ]])
  local ok, err = pcall(run, client)
  if not ok then
    failures[#failures + 1] = name .. " - " .. tostring(err)
  end
end

case("closing a pane clears its window and tab bar demands", function(app)
  app:lua([[
    scope=naive.scope()
    opened,closed=0,0
    scope:on(wins.opened,function() opened=opened+1 end)
    scope:on(wins.closed,function(event) if event.key=="report" then closed=closed+1 end end)
    local requestBar,requestWindow
    barTarget,requestBar=ui.demand()
    windowTarget,requestWindow=ui.demand()
    local report=leaf("report",named("changes"))
    report.render=function(win,visible)
      requestWindow(#visible)
      return win:view()
    end
    local group=tabs("context",report)
    group.bar=function()
      requestBar("context")
      return ui.text("Changes")
    end
    install(pair(leaf("chat"),group))
    tree:focus("report")
  ]])
  app:wait(20)
  app:lua([[
    assert(barTarget:get()=="context" and windowTarget:get()==2)
    tree:close("report")
  ]])
  app:wait(20)
  app:lua([[
    assert(windowTarget:get()==nil,"window demand survived close")
    assert(barTarget:get()==nil,"bar demand survived close")
    assert(opened==0 and closed==1)
    scope:close()
  ]])
end)

case("unconfigured panes include the divider in their minimum size", function(app)
  app:lua([[
    local function view(key)
      return {kind="window",key=key,resource=named(key)}
    end
    install(pair(view("left"),{kind="split",direction="down",children={view("top"),view("bottom")}}))
    tree:focus("bottom")
  ]])
  local function check(width, height, count)
    app:resize(width, height)
    assert(#app:inspect().windows == count, app:screen())
    app:lua([[assert(wins.current().group=="bottom")]])
  end
  check(25, 9, 3)
  check(24, 9, 2)
  check(25, 8, 1)
  check(25, 9, 3)
end)

case("reject a move before detaching", function(app)
  app:lua([[install(tabs("only",leaf("a")));tree:focus("a")]])
  app:lua([[
    local root=tree.root
    local id=wins.current().id
    assert(not pcall(tree.move,tree,"a",{target="only",split="right"}))
    assert(tree.root==root and root.children[1].key=="a" and wins.current().id==id)
  ]])
end)

case("one terminal view", function(app)
  app:feed(":shell<CR>")
  app:lua([[term=naive.terminals.list()[1].resource; naive.tabs.agent()]])
  app:lua([[install(tabs("tools",leaf("chat"),leaf("shell",term))); tree:focus("shell")]])
  app:lua([[id=wins.current().id; tree:open(term,{split="right"})]])
  app:lua([[
    assert(wins.current().id==id and #tree.root.children==2)
    local state=tree:save()
    state.root.kind="split"
    assert(not pcall(panes.restore,state,function() return term end))
    assert(not pcall(tree.split,tree,"shell",leaf("dup",term)))
    tree:move("shell",{target="chat",split="right"})
  ]])
  assert(app:inspect().mode == "Terminal")
  app:lua(
    [[assert(wins.current().id==id and #tree.root.children==1);assert(not pcall(tree.set_resource,tree,"chat",term))]]
  )
end)

case("a rejected terminal move preserves focus and dragged geometry", function(app)
  app:feed(":shell<CR>")
  app:lua([[term=naive.terminals.list()[1].resource; naive.tabs.agent()]])
  app:lua([[
    install(pair(leaf("left"),tabs("tools",leaf("shell",term),leaf("other",term))))
    tree:focus("shell")
  ]])
  app:drag(50, 6, 60, 6)
  local function check()
    app:lua([[assert(wins.current().group=="shell" and tree:group("tools").active==1)]])
    for _, win in ipairs(app:inspect().windows) do
      if win.bounds[1] == 0 then
        assert(win.bounds[3] == 60)
        return
      end
    end
    error(app:screen())
  end
  check()
  app:lua([[
    local serial=tree.serial
    assert(not pcall(tree.move,tree,"other",{target="shell",split="right"}))
    assert(tree.serial==serial and tree:get("other"))
    ui.redraw()
  ]])
  check()
end)

case("place keeps the dragged share and the live window", function(app)
  app:lua([[install(pair(leaf("a"),leaf("b"))); tree:focus("a")]])
  app:drag(50, 6, 60, 6)
  app:lua([[id=wins.current().id; assert(tree:place("a","right"))]])
  app:lua([[assert(wins.current().id==id and tree.root.children[2].key=="a")]])
  local frame, bounds = app:inspect(), nil
  for _, win in ipairs(frame.windows) do
    if win.id == frame.focused then bounds = win.bounds end
  end
  assert(bounds and bounds[1] == 40 and bounds[3] == 60, app:screen())
  app:lua([[assert(tree:place("a","tab"))]])
  app:lua([[assert(tree.root.kind=="tabs" and tree.root.active==2 and wins.current().id==id)]])
  app:lua([[assert(tree:place("a","down"))]])
  app:lua([[assert(tree:parent("a").direction=="down" and wins.current().id==id)]])
end)

case("background tabs preserve zoom on an overlay base without a split", function(app)
  app:lua([[
    local overlay={kind="overlay",children={leaf("base"),leaf("front")}}
    install(tabs("root",overlay,leaf("other"),leaf("unmounted")))
    tree:focus("front")
  ]])
  app:lua([[assert(wins.find{group="front"}.visible); tree:zoom("base")]])
  local function zoomed()
    app:lua([[
      assert(tree.zoomed=="base" and wins.current().group=="base", "lost overlay zoom")
      assert(not wins.find{group="front"}.visible, "overlay returned while zoomed")
    ]])
  end
  zoomed()
  app:lua([[tree:close("other")]])
  zoomed()
  app:lua([[tree:forget("unmounted"); ui.redraw()]])
  zoomed()
  app:lua([[tree:zoom()]])
  app:lua([[assert(wins.find{group="front"}.visible); tree:zoom("base")]])
  zoomed()
  app:lua([[tree:close("front")]])
  app:lua([[assert(not tree.zoomed and wins.current().group=="base", "stale zoom after closing overlay")]])
end)

case("overlay returns to the zoomed pane until the split collapses", function(app)
  app:lua([[install(pair(leaf("a"),leaf("b"))); tree:focus("a")]])
  app:lua([[assert(tree:place("a","maximized"))]])
  app:lua([[assert(tree.zoomed=="a"); tree:overlay("a",leaf("front"))]])
  app:lua([[assert(tree.zoomed==tree:parent("front").key and not wins.find{group="b"}.visible);tree:close("front")]])
  app:lua([[assert(tree.zoomed=="a" and wins.current().group=="a");tree:close("b")]])
  app:lua([[assert(tree.zoomed==nil and tree.root.key=="a")]])
end)

case("resource splits show both windows as soon as they fit", function(app)
  app:lua([[naive.g.hide_sidebar=true; ui.redraw()]])
  app:resize(24, 20)
  app:lua([[base=wins.current().id; wins.open(named("report"),{split="right"})]])
  app:lua([[report=wins.current().id; assert(report~=base and not wins.get(base).visible)]])
  app:resize(25, 20)
  app:lua([[assert(wins.current().id==report and wins.get(base).visible and wins.get(base).width==12 and wins.current().width==12)]])
end)

case("only the active tab sets the pane minimum", function(app)
  app:resize(62, 24)
  app:lua([[
    install(tabs("root",pair(leaf("chat"),tabs("context",leaf("pr")))))
    tree:focus("pr")
  ]])
  app:lua([[
    assert(wins.find{group="chat"}.visible and tree:minima({})==61)
    goal=tree:open(named("goal"),{group="context",min_width=32}).key
  ]])
  app:lua([[assert(tree:minima({})==63 and not wins.find{group="chat"}.visible); tree:focus("pr")]])
  app:lua([[assert(tree:minima({})==61 and wins.find{group="chat"}.visible); tree:move(goal,{group="root"})]])
  app:lua([[assert(tree:minima({})==32); tree:focus("pr")]])
  app:lua([[assert(tree:minima({})==61 and wins.find{group="chat"}.visible)]])
end)

case("shared conversation draft", function(app)
  app:lua([[
    local draw=require("naive.defaults.conversation")
    local components={composer=require("naive.components.composer")}
    local function render(win,visible)
      count=#visible
      return draw(win.context,components,win,visible,nil,true)
    end
    local a,b=leaf("a"),leaf("b")
    a.render,b.render=render,render
    install(pair(a,b))
    tree:focus("b")
  ]])
  app:feed("iShared draft<Esc>")
  app:lua([[assert(count==2 and naive.sessions.draft(1)=="Shared draft")]])
  local _, count = app:screen():gsub("Shared draft", "")
  assert(count == 1, app:screen())
end)

case("reveal a changed handle", function(app)
  app:lua([[install(leaf("a",named("old")))]])
  app:lua([[tree.root.resource=named("fresh");tree.root.reveal=true;ui.redraw()]])
  assert(app:screen():find("fresh"), app:screen())
end)

case("host and tree replacement stay in sync", function(app)
  app:lua([[install(leaf("a",named("old")));tree:focus("a")]])
  app:lua([[id=wins.find{group="a"}.id; other=named("second");wins.set_resource(id,other)]])
  app:lua([[assert(tree.root.resource==other); tree:set_resource("a",named("third"),{title="Three"})]])
  app:lua([[assert(wins.get(id).resource==tree.root.resource and tree.root.title=="Three")]])
  assert(app:screen():find("third"), app:screen())
end)

case("replace a never mounted tab", function(app)
  app:lua([[install(tabs("root",leaf("a"),leaf("b",named("initial"))))]])
  app:lua([[tree:set_resource("b",named("replacement"),{reveal=true})]])
  app:lua([[assert(not wins.find{group="b"} and tree:get("b").reveal); tree:focus("b")]])
  assert(app:screen():find("replacement"), app:screen())
end)

case("unmounted tabs keep their resource until closed", function(app)
  app:lua([[
    r=named("shared")
    disposed=0
    r:on("dispose",function() disposed=disposed+1 end)
    install(tabs("root",leaf("a",r),leaf("other"),leaf("b",r)))
    tree:focus("a")
  ]])
  app:lua([[tree:close("a")]])
  app:lua([[assert(disposed==0 and named("shared")==r);tree:focus("b")]])
  assert(app:screen():find("shared"), app:screen())
  app:lua([[tree:close("b")]])
  app:wait(20)
  app:lua([[assert(disposed==1,tostring(disposed))]])
end)

case("actual sidebar allocation", function(app)
  app:lua([[
    install(pair(leaf("a"),leaf("b")))
    ui.root(function(ctx)
      return ui.split{key="sidebar",size=30,ui.text("Files"),tree:render(ctx)}
    end)
    tree:focus("b")
  ]])
  local function check(count)
    app:lua(("assert(wins.find{group='b'}.focused and wins.find{group='a'}.visible==%s)"):format(tostring(count == 2)))
    assert(app:screen():find("Files"), app:screen())
  end
  check(2)
  app:drag(30, 6, 60, 6)
  check(1)
  app:drag(60, 6, 30, 6)
  check(2)
  app:lua([[local w,h=tree:minima({width=100,height=24});assert(w==61 and h==4)]])
end)

case("remember native focus and close in background", function(app)
  app:lua([[install(tabs("root",pair(leaf("a"),leaf("b")),leaf("c")));tree:focus("a")]])
  app:lua([[wins.focus_group("b")]])
  app:lua([[assert(wins.current().group=="b");tree:next()]])
  app:lua([[tree:last()]])
  app:lua([[assert(wins.current().group=="b");tree:next()]])
  app:lua([[tree:close("a")]])
  app:lua([[assert(wins.current().group=="c" and tree.root.active==2)]])
end)

case("display rules route workspace resources and unregister", function(app)
  app:lua([[
    local display=naive.display
    assert(not naive.tabs.register and not naive.tabs.move and not naive.tabs.remove_context)
    assert(type(display.remove_context)=="function")
    remove=display.register(function(request)
      if request.uri:match("^view://") then return {group="context",direction="right"} end
    end)
    wins.open(named("one"))
  ]])
  app:lua([[
    tree=naive.tabs.tree()
    assert(tree:parent(wins.current().group)==tree:group("context"))
    remove()
    wins.open(named("two"))
  ]])
  app:lua([[assert(tree:parent(wins.current().group).kind=="split"); wins.move("tab")]])
  app:lua([[assert(tree:parent(wins.current().group)==tree:group("context") and naive.tabs.count()==2)]])
end)

case("display rules expire on scope close, clear and named reload", function(app)
  app:lua([[
    tree=naive.tabs.tree()
    function route_reports(name)
      scope=naive.scope("reports",{clear=true,role="client"})
      naive.display.register(function(req)
        if req.uri:match("^view://") then return {group="reports"} end
      end,{scope=scope,desc="Group reports"})
      wins.open(named(name))
    end
    function check_route()
      assert(tree:parent(wins.current().group)==tree:group("reports"))
    end
    function check_split()
      assert(tree:parent(wins.current().group).kind=="split","disposed display rule still routed the view")
    end
    route_reports("one")
  ]])
  app:lua([[check_route(); scope:close(); wins.open(named("after-close"))]])
  app:lua([[check_split(); route_reports("two")]])
  app:lua([[check_route(); scope:clear(); wins.open(named("after-clear"))]])
  app:lua([[check_split(); route_reports("three")]])
  app:lua([[
    check_route()
    naive.scope("reports",{clear=true,role="client"})
    wins.open(named("after-reload"))
  ]])
  app:lua([[check_split()]])
end)

case("user display rules precede context and delegate unmatched requests", function(app)
  app:lua([[
    tree=naive.tabs.tree()
    local goals = {}
    for _, id in ipairs { "custom", "default", "plain" } do
      goals[id] = naive.resources.get_or_create{uri="epic://"..id,render=function()
        return ui.scroll{key="goal",text=id}
      end}
    end
    function open_goal(id) wins.open(goals[id]) end
    function parent() return tree:parent(wins.current().group) end
    naive.display.register(function(req)
      assert(req.uri~="epic://custom","older rule ran after a match")
    end)
    naive.display.register(function(req)
      if req.uri=="epic://custom" then return {group="custom"} end
    end,{scope=naive.scope()})
    naive.pack.add("naive.epic")
    open_goal("custom")
  ]])
  app:lua([[assert(parent()==tree:group("custom") and not tree:group("context")); open_goal("default")]])
  app:lua([[
    assert(parent()==tree:group("context"))
    naive.display.remove_context()
    open_goal("plain")
  ]])
  app:lua([[assert(parent().kind=="split")]])
end)

case("explicit target overrides a named route", function(app)
  app:lua([[
    install(pair(leaf("chat"),tabs("context",leaf("pr"))))
    tree:register(function() return {group="context",target="pr",overlay=true} end)
    tree:open(chat,{target="chat"})
  ]])
  app:lua([[assert(tree.root.children[1].kind=="split" and tree.root.children[2].kind=="tabs")]])
end)

case("custom and hidden bars", function(app)
  app:lua([[
    local inner=tabs("inner",leaf("a"),leaf("b"))
    inner.bar=false
    local root=tabs("root",inner,leaf("other"))
    root.bar=function(group,select)
      local link=ui.span("Choose other","accent")
      link.on_click=function() select(2) end
      return ui.text({{link}},{height=1})
    end
    install(root)
  ]])
  assert(app:screen():find("Choose other") and not app:screen():find("Agent"), app:screen())
  app:click(2, 0)
  app:lua([[assert(wins.current().group=="other")]])
end)

case("overlay docks when space returns and closes after zoom", function(app)
  app:resize(24, 20)
  app:lua([[
    base=wins.current().id
    doc=naive.buffers.get_or_create(naive.resources.create{render=function(win) return ui.document{key="body",buffer=win.primary} end},"view")
    doc:replace{{id="a",lines={{id="x",text="preview"}}}}
    wins.open(doc,{float=true})
  ]])
  app:lua([[front=wins.current().id; assert(front~=base and wins.get(base).visible and wins.current().floating)]])
  local overlay = app:inspect()
  local inset = false
  for _, win in ipairs(overlay.windows) do
    if win.id == overlay.focused then inset = win.bounds[1] > 0 and win.bounds[3] < 24 end
  end
  assert(inset, app:screen())
  app:lua([[wins.place(front,{split="right"})]])
  app:lua([[assert(wins.current().id==front and not wins.get(base).visible)]])
  app:resize(90, 20)
  app:lua([[assert(wins.current().id==front and wins.get(base).visible); wins.place(front,{maximized=true})]])
  app:lua([[assert(wins.current().zoomed and not wins.get(base).visible); wins.close(front)]])
  app:lua([[assert(wins.current().id==base and not wins.get(front))]])
  assert(not pcall(app.lua,app,[[wins.place(front,{float=true})]]))
end)

case("swap resize and dock retain share until last sibling closes", function(app)
  app:lua([[
    naive.g.hide_sidebar=true
    base=wins.current().id
    doc=naive.buffers.get_or_create(naive.resources.create{render=function(win) return ui.document{key="body",buffer=win.primary} end},"view")
    assert(not pcall(wins.open,doc,{tab=true,float=true}))
    wins.open(doc,{split="right"})
  ]])
  app:resize(101, 24)
  app:lua([[moved=wins.current().id; wins.swap()]])
  app:lua([[wins.resize(20)]])
  local function check(x,width)
    local frame = app:inspect()
    for _, win in ipairs(frame.windows) do
      if win.id == frame.focused then
        assert(win.bounds[1] == x and win.bounds[3] == width, table.concat(win.bounds,","))
        return
      end
    end
    error(app:screen())
  end
  check(0,70)
  app:lua([[wins.place(moved,{split="right"})]])
  check(31,70)
  app:lua([[assert(wins.current().id==moved);wins.place(moved,{float=true})]])
  app:lua([[assert(wins.current().floating and wins.get(base).visible);wins.close(base)]])
  check(0,101)
  app:lua([[assert(wins.current().id==moved and not wins.current().floating)]])
  assert(not pcall(app.lua,app,[[wins.place(moved,{float=true})]]))
end)

assert(#failures == 0, table.concat(failures, "\n"))
