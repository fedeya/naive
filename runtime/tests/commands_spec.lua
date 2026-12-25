local t = require("test")
local map = naive.keymap.set
naive.g.mapleader = ","

local function greet() naive.notify("hello") end
naive.commands.add("hello", greet, "Say hello")
map("n", "<leader>h", greet)
naive.commands.add("s", function() end)
naive.keymap.del("n", "<leader>d")
naive.keymap.del("n", "<prefix>d")
naive.keymap.del("n", "<leader>ws")
map("n", "gs", require("naive.windows").split_down)

local function check() end
map("n", "gc", check)
naive.commands.add("check", check, { desc = "Check project" })
map("n", "gx", check, { desc = "My label" })

t.describe("Commands", function()
  t.it("runs actions without a session and shows remapped keys", function(app)
    app:feed(":")
    app:filter("hello")
    local row = app:dialog().rows[1]
    assert(row:find("Say hello") and row:find(",h"), row)
    app:feed("<Esc>")
    t.eq(nil, app:dialog())
    t.eq(nil, app:notice())
    app:feed(":")
    app:filter("hello")
    app:feed("<CR>")
    t.eq(nil, app:dialog())
    t.eq("hello", app:notice())
  end)

  t.it("stays compact on large terminals and fits small ones", function(app)
    app:feed(":")
    local large, small = app:dialog(200, 50), app:dialog(46, 14)
    t.eq(70, large.width)
    t.eq(12, large.height)
    assert(small.width <= 46 and small.height <= 14)
    -- Scrolling keeps the selection visible past the first page.
    for _ = 1, 10 do app:feed("<Down>") end
    local rows = table.concat(app:dialog(200, 50).rows, "\n")
    assert(rows:find("▌", 1, true), rows)
    app:feed("<Esc>")
  end)

  t.it("prefers exact names and quits through the workspace", function(app)
    app:feed(":")
    app:filter("s")
    assert(app:dialog().rows[1]:match("%s+s%s*$"))
    app:filter("set ")
    assert(app:dialog().rows[1]:find("verbosity"))
    app:filter("set model=")
    assert(app:dialog().rows[1]:find("Open a session"))
    app:filter("quit!")
    t.eq(nil, app:feed("<CR>"))
    app:filter("quit")
    t.eq("quit", app:feed("<CR>"))
    t.eq(nil, app:dialog())
  end)

  t.it("keeps default commands after deleting or replacing a shortcut", function(app)
    app:feed(":")
    app:filter("split")
    assert(app:dialog().rows[1]:match("Split down  gs$"))
    app:filter("settle")
    assert(app:dialog().rows[1]:match("Settle session$"))
    app:feed("<CR>")
    t.eq("Open a session first", app:notice())
  end)

  t.it("fills missing labels from commands and preserves explicit labels", function(app)
    assert(naive.commands == require("naive.commands"))
    local text = app:key_preview("g").text
    assert(text:find("c  Check project") and text:find("x  My label"), text)
  end)
end)

t.describe("Command arguments", function()
  t.it("completes agents without changing the session until Enter", function(app)
    app:open("/work")
    local original = app:current().provider
    app:feed(":")
    app:filter("agent cl")
    app:feed("<Tab>")
    t.eq("agent claude", app:dialog().text)
    t.eq(original, app:current().provider)
    app:feed("<CR>")
    t.eq("claude", app:current().provider)
  end)

  t.it("keeps invalid assignments editable", function(app)
    app:feed(":")
    for _, text in ipairs({ "new agent=missing", "new agent=claude agent=codex", "new bad=x project=/work" }) do
      app:filter(text)
      app:feed("<CR>")
      t.eq(text, app:dialog().text)
    end
    require("naive.projects").sources = {
      function(done) done({ "/one/naive", "/two/naive", "/work/my project" }) end,
    }
    app:filter("new agent=claude, pr")
    app:feed("<Tab>")
    t.eq("new agent=claude, project=", app:dialog().text)
    app:filter("new agent=claude, project=naive")
    app:feed("<Down>")
    app:feed("<CR>")
    t.eq("new agent=claude, project=/two/naive", app:dialog().text)
    app:filter("edit project=my")
    app:feed("<Tab>")
    t.eq('edit project="my project"', app:dialog().text)
    app:filter("projects my")
    app:feed("<Tab>")
    t.eq('projects "my project"', app:dialog().text)
  end)
end)
