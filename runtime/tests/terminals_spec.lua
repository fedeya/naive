local t = require("test")
local terminals = require("naive.terminals")
local pickers = require("naive.pickers")

local function term(id, process, host)
  return { id = id, process = process, resource = {}, command = { process }, cwd = "/work/app", host = host }
end

local function leaf(t, label)
  return { kind = "window", resource = t.resource, label = label }
end

local function tree(...)
  return { root = { kind = "tabs", children = { ... } } }
end

t.it("resolves tabs, splits, overlays, Home and detached processes by resource", function()
  local a, b, c, d, e, f = term(1), term(2), term(3), term(4), term(5), term(6)
  local sessions = { { id = 1, title = "fix-auth" }, { id = 2, title = "docs" } }
  local trees = {
    [0] = tree(leaf(d)),
    tree({ kind = "split", children = { leaf {}, leaf(a) } }, leaf(b, "server")),
    tree(leaf(c), { kind = "overlay", children = { leaf {}, leaf(e) } }),
  }
  naive.tabs.tree = function(id)
    return trees[id]
  end
  naive.sessions.list = function()
    return sessions
  end
  local ctx = { terminals = { a, b, c, d, e, f }, sessions = sessions }
  local locations = terminals.locations(ctx.terminals)
  t.eq("fix-auth · split", locations[a.resource])
  t.eq("fix-auth · tab 2 (server)", locations[b.resource])
  t.eq("docs · tab 1", locations[c.resource])
  t.eq("Home · tab 1", locations[d.resource])
  t.eq("docs · tab 2 · overlay", locations[e.resource])
  t.eq(nil, locations[f.resource])
  trees[1].root.children[3] = leaf(b)
  t.eq({ 2, 2 }, terminals.counts(ctx))
  ctx.terminals = { a, d, f }
  t.eq({ 1, 0 }, terminals.counts(ctx))
end)

t.it("searches muted locations, marks focus and rereads the screen on each preview", function(app)
  local a, b, c = term(1, "node", "lab"), term(2, "sh"), term(3, "sh")
  local output = "first\nlast"
  naive.terminals.list = function()
    return { a, b, c }
  end
  naive.terminals.current = function()
    return a
  end
  naive.terminals.text = function(resource, opts)
    assert(opts.lines > 0)
    if resource == a.resource then
      return output
    end
    return ""
  end
  naive.tabs.tree = function(id)
    if id == 0 then
      return tree(leaf(a, "server"))
    end
  end
  t.eq(pickers.open, pickers.terminals)
  app:feed("<prefix>o")
  local dialog = app:dialog(150, 28)
  assert(dialog.rows[1]:find("● node · @lab") and dialog.rows[1]:find("Home · tab 1"))
  assert(dialog.rows[2]:find("sh #2") and dialog.rows[3]:find("sh #3"))
  t.eq("last", dialog.preview[#dialog.preview])
  output = "changed"
  t.eq("changed", app:dialog(40, 14).preview[1])
  app:filter("detached")
  dialog = app:dialog(60, 18)
  t.eq(2, #dialog.rows)
  t.eq("No output yet.", dialog.preview[#dialog.preview])
  app:filter("server")
  t.eq(1, #app:dialog().rows)
end)

t.it("kills the selected terminal, updates badges and closes after the last one", function(app)
  local rows = require("naive.session_rows")
  local original, badges = rows.session, {}
  rows.session = function(session, opts)
    badges[session.id] = opts.right[1] and opts.right[1].text
    return original(session, opts)
  end
  app:open("/work/api")
  app:panes(120, 24)
  app:terminal_tab()
  app:panes(120, 24)
  app:terminal_tab()
  app:panes(120, 24)
  t.eq(">_ 2", badges[1])
  app:feed("<prefix>o")
  app:filter("tab 2")
  t.eq(1, #app:dialog(120, 24).rows)
  app:feed("<C-x>")
  app:panes(120, 24)
  t.eq(">_ 1", badges[1])
  t.eq("tab 2", app:dialog().text)
  app:filter("")
  t.eq(1, #app:dialog().rows)
  app:feed("<C-x>")
  t.eq(nil, app:dialog())
  app:panes(120, 24)
  t.eq(nil, badges[1])
end)
