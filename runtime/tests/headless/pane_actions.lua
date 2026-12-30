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

assert(#failures == 0, table.concat(failures, "\n"))
