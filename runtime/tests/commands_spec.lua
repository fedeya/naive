local t = require("test")
local map = naive.keymap.set
naive.g.mapleader = ","

local function greet() naive.notify("hello") end
naive.commands.add("hello", greet, "Say hello")
map("n", "<leader>h", greet)
naive.commands.add("s", function() end)
naive.keymap.del("n", "gs")
naive.keymap.del("n", "<prefix>d")
naive.keymap.del("n", "<C-w>s")
naive.keymap.del("n", "<prefix>ws")
map("n", "gs", require("naive.defaults.window_actions").split_down)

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
    local large, small = assert(app:dialog(200, 50)), assert(app:dialog(46, 14))
    t.eq(70, large.width)
    t.eq(15, large.height)
    assert(small.width <= 46 and small.height <= 14)
    for _ = 1, 10 do app:feed("<Down>") end
    local scrolled = assert(app:dialog(200, 50))
    t.eq({ 8, 8 }, { #scrolled.rows, scrolled.selected })
    assert(not table.concat(scrolled.rows, "\n"):find("▌", 1, true))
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
    assert(app:dialog().rows[1]:match("Split down%s%s+gs$"))
    app:filter("settle")
    assert(app:dialog().rows[1]:match("Settle session$"))
    app:feed("<CR>")
    t.eq("Open a session first", app:notice())
  end)

  t.it("fills missing labels from commands and preserves explicit labels", function(app)
    assert(naive.commands == require("naive.commands"))
    local text = app:key_preview("g").text
    assert(text:find("c    Check project") and text:find("x    My label"), text)
    assert(text:find("Tab  Last tab"), text)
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

  t.it("switches the active session to Antigravity", function(app)
    app:open("/work")
    app:feed(":")
    app:filter("agent antigravity")
    app:feed("<CR>")
    t.eq("antigravity", app:current().provider)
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
    t.eq("projects my", app:dialog().text)
  end)
end)

t.it("refreshes the open model picker on every catalog publication", function(app)
  local model = "initial"
  local catalog <close> = t.stub(naive.sessions, {
    options = function()
      local choices = { { id = model, label = model } }
      return { { id = "model", name = "Model", value = model, choices = choices } }
    end,
  })
  app:feed(":")
  app:filter("new agent=codex model=")
  local function check_model()
    local rows = table.concat(assert(app:dialog()).rows, " ")
    assert(rows:find(model, 1, true), rows)
  end
  check_model()
  for _, next_model in ipairs({ "first", "second" }) do
    model = next_model
    t.host.route("backend.options", { backend = "codex" })
    app:timers()
    t.eq(true, naive.backends.options_ready:get().codex)
    check_model()
  end
end)

t.it("keeps default actions out of the public window and tab APIs", function()
  assert(not naive.windows.position and not naive.windows.diff_right and not naive.windows.split_down)
  assert(not naive.windows.diff_pager and not naive.tabs.bundled)
end)

t.describe("naive.commands.exec and <Cmd>", function()
  local ran = {}
  naive.commands.add("cmd_with_complete", function(arg)
    ran[#ran + 1] = arg or "bare"
  end, {
    desc = "Command with completer",
    complete = function(tail)
      local items = {
        { label = "alpha", text = "cmd_with_complete alpha", detail = "A", run = function() ran[#ran + 1] = "alpha" end },
        { label = "beta", text = "cmd_with_complete beta", detail = "B", run = function() ran[#ran + 1] = "beta" end },
      }
      return naive.commands.filter(items, tail), "Unknown choice"
    end,
  })
  naive.commands.add("cmd_req_arg", function(arg)
    ran[#ran + 1] = "req:" .. arg
  end, { desc = "Needs arg", args = true })
  naive.commands.add("cmd_opt_arg", function(arg)
    ran[#ran + 1] = "opt:" .. (arg or "none")
  end, { desc = "Optional arg", args = "optional" })
  naive.commands.add("cmd_no_arg", function()
    ran[#ran + 1] = "noarg"
  end, { desc = "No arg" })
  map("n", "<leader>cb", "<Cmd>cmd_with_complete<CR>")
  map("n", "<leader>ca", "<Cmd>cmd_with_complete alpha<CR>")
  map("n", "<leader>co", "<Cmd>cmd_opt_arg hello world<CR>")
  map("n", "<leader>cv", "<Cmd>set verbosity=compact<CR>")
  map("n", "<leader>cf", "<Cmd>set verbosity full<CR>")
  local setting_err
  map("n", "<leader>ce", function()
    local ok, err = pcall(naive.commands.exec, "set verbosity=bogus")
    setting_err = not ok and tostring(err) or nil
  end)

  t.it("executes bare, completed, argument and setting commands directly", function(app)
    ran = {}
    app:feed(",cb")
    app:feed(",ca")
    app:feed(",co")
    t.eq({ "bare", "alpha", "opt:hello world" }, ran)
    t.eq(",cb", naive.keymap.hint("cmd_with_complete"))
    t.eq(",cb", naive.keymap.hint("<Cmd>cmd_with_complete<CR>"))
    assert(app:key_preview(",c").text:find("Command with completer"))

    app:feed(":")
    app:filter("cmd_with_complete")
    assert(app:dialog().rows[1]:find(",cb", 1, true), app:dialog().rows[1])
    app:feed("<Esc>")

    naive.commands.exec("cmd_req_arg some text")
    naive.commands.exec("cmd_opt_arg")
    naive.commands.exec("cmd_no_arg")
    t.eq({ "bare", "alpha", "opt:hello world", "req:some text", "opt:none", "noarg" }, ran)

    local original_render = naive.transcript.render
    app:feed(",cv")
    t.eq(naive.transcript.views.compact, naive.transcript.render)
    app:feed(",cf")
    t.eq(naive.transcript.views.full, naive.transcript.render)
    app:feed(",ce")
    assert(setting_err and setting_err:find("No matching value", 1, true), tostring(setting_err))
    naive.transcript.render = original_render

    for _, bad in ipairs {
      "",
      "   ",
      "no_such_command",
      "cmd_req_arg",
      "cmd_no_arg extra",
      "cmd_with_complete bogus",
      "set",
    } do
      local ok = pcall(naive.commands.exec, bad)
      assert(not ok, "expected error for: " .. bad)
    end
  end)
end)
