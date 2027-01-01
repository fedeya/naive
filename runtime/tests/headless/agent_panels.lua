local function wait_until(client, check, label)
  for _ = 1, 40 do
    if check() then
      return
    end
    client:wait(25)
  end
  error("Timed out waiting for " .. label .. "\n" .. client:screen())
end

local function has_uri(client, pattern)
  return client:lua(([[
    for _, win in ipairs(naive.windows.list()) do
      if win.uri:find(%q) then return true end
    end
    return false
  ]]):format(pattern)) == "true"
end

do
  local app = naive.headless.new { width = 180, height = 28 }
  app:open("/work/api")
  app:submit("Plan authentication")
  app:notify("reply", { session = 1, text = "Let's plan it." })
  app:feed("iKeep typing ")
  app:lua([[
    local session = naive.sessions.list({ active = true })[1]
    left_id = naive.windows.current().id
    naive.tools.call(session, nil, "start_epic", {
      title = "Auth overhaul",
      items = {
        { section = "Plan", text = "[ ] Replace session cookies with tokens" },
        { section = "Decisions", text = "Keep /v1 active" },
      },
    })
  ]])
  wait_until(app, function()
    return has_uri(app, "^epic://")
  end, "epic panel to auto-open")
  assert(app:screen():find("Auth overhaul", 1, true), app:screen())
  app:feed("draft")
  app:lua([[
    assert(naive.windows.current().id == left_id, "start_epic stole window focus")
    assert(naive.sessions.draft(1) == "Keep typing draft", "draft was interrupted: " .. naive.sessions.draft(1))
    local epic_win = naive.windows.find { uri = "epic://" .. naive.sessions.list({ id = 1 })[1].links["epic:notes"] }
    assert(epic_win and epic_win.visible and epic_win.tab_group == "context")
    naive.windows.close(epic_win.id)
  ]])
  assert(not has_uri(app, "^epic://"), "epic window did not close")

  app:lua([[
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "update_epic", { section = "Decisions", add = "Rotate signing keys" })
  ]])
  app:wait(80)
  assert(not has_uri(app, "^epic://"), "update_epic reopened a closed epic panel")

  app:lua([[
    local session = naive.sessions.list({ id = 1 })[1]
    local res = naive.tools.call(session, nil, "open_panel", { panel = "epic" })
    assert(res.opened and res.uri:find("^epic://"))
  ]])
  wait_until(app, function()
    return has_uri(app, "^epic://")
  end, "open_panel to reopen epic")
  app:lua([[
    assert(naive.windows.current().id == left_id, "open_panel stole focus")
    assert(naive.sessions.draft(1) == "Keep typing draft")
  ]])
end

do
  local app = naive.headless.new { width = 180, height = 28 }
  app:open("/work/one")
  app:submit("Start one")
  app:notify("reply", { session = 1, text = "Ready" })
  app:open("/work/two")
  app:submit("Start two")
  app:notify("reply", { session = 2, text = "Working" })
  app:lua([[
    assert(naive.windows.session() == 2)
    two_win = naive.windows.current().id
    local first = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(first, nil, "start_epic", {
      title = "Background epic",
      items = { { section = "Plan", text = "[ ] Ship quietly" } },
    })
  ]])
  app:wait(80)
  app:lua([[
    assert(naive.windows.session() == 2, "switched away from session 2")
    assert(naive.windows.current().id == two_win, "stole focus in session 2")
    local tree2 = naive.tabs.tree(2)
    assert(not tree2:group("context"), "opened session 1 epic inside session 2")
    local tree1 = naive.tabs.tree(1)
    assert(tree1 and tree1:group("context"), "did not prepare session 1 context group")
  ]])
  assert(not app:screen():find("Background epic", 1, true), app:screen())

  app:lua("naive.sessions.focus(1)")
  wait_until(app, function()
    return app:screen():find("Background epic", 1, true) ~= nil
  end, "background epic to show when switching to session 1")
  app:lua([[
    assert(naive.windows.session() == 1)
    assert(naive.windows.current().resource == naive.sessions.list({ id = 1 })[1].conversation)
  ]])
end

do
  local app = naive.headless.new { width = 180, height = 28 }
  app:open("/work/zoom")
  app:submit("Check zoom")
  app:notify("reply", { session = 1, text = "OK" })
  app:lua([[
    local agent_panels = require("naive.agent_panels")
    naive.resources.register("board", {
      open = function(uri)
        return {
          title = "Board",
          render = function()
            return naive.ui.text("Board view · " .. uri)
          end,
        }
      end,
    })
    naive.display.register(function(req)
      if not req.split and not req.overlay and req.uri:match("^board://") then
        return { group = "context", direction = "right" }
      end
    end, { context = true })
    agent_panels.register("board", {
      scheme = "board",
      description = "Open the Kanban board.",
      resolve = function(_, target)
        return "board://" .. (target or "main")
      end,
    })
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "open_panel", { panel = "board", target = "alpha" })
  ]])
  wait_until(app, function()
    return app:screen():find("Board view · board://alpha", 1, true) ~= nil
  end, "custom board panel to open")
  app:lua([[
    local chat = naive.windows.current()
    assert(chat.resource.kind == "conversation")
    naive.tabs.tree(1):zoom(chat.group)
    assert(naive.tabs.tree(1).zoomed == chat.group)
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "start_epic", { title = "Zoomed epic" })
  ]])
  app:wait(80)
  app:lua([[
    local tree = naive.tabs.tree(1)
    assert(tree.zoomed == naive.windows.current().group, "start_epic cleared zoom")
    assert(#tree:group("context").children == 2, "epic was not added to context group")
  ]])
  assert(not app:screen():find("Zoomed epic", 1, true), app:screen())

  app:lua("naive.tabs.tree(1):zoom()")
  wait_until(app, function()
    return app:screen():find("Zoomed epic", 1, true) ~= nil
  end, "zoomed epic to appear after unzoom")

  app:lua([[
    local epic_win = assert(naive.windows.find { uri = "epic://" .. naive.sessions.list({ id = 1 })[1].links["epic:notes"] })
    naive.windows.focus(epic_win.id)
  ]])
  app:wait(40)
  app:lua([[
    assert(naive.windows.current().uri:find("^epic://"))
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "open_panel", { panel = "board", target = "beta" })
  ]])
  app:wait(80)
  app:lua([[
    assert(naive.windows.current().uri:find("^epic://"), "background open hid the focused context tab")
    assert(#naive.tabs.tree(1):group("context").children == 3)
  ]])
end

do
  local app = naive.headless.new { width = 180, height = 28 }
  app:open("/work/quiet")
  app:submit("Quiet mode")
  app:notify("reply", { session = 1, text = "OK" })
  app:lua([[
    blocked = {}
    unblock = naive.display.register(function(req)
      if req.origin == "agent" then
        blocked[#blocked + 1] = req.uri
        return false
      end
    end)
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "start_epic", { title = "Blocked epic" })
    naive.tools.call(session, nil, "open_panel", { panel = "diff" })
  ]])
  app:wait(80)
  app:lua([[
    assert(#blocked == 2, "expected both agent opens to hit display rule, got " .. #blocked)
    assert(blocked[1]:find("^epic://") and blocked[2] == "diff://unstaged")
    assert(not naive.tabs.tree(1):group("context"), "display rule return false did not cancel open")
    unblock()
    local session = naive.sessions.list({ id = 1 })[1]
    naive.tools.call(session, nil, "open_panel", { panel = "epic" })
  ]])
  wait_until(app, function()
    return has_uri(app, "^epic://")
  end, "epic to open once display veto is removed")
end
