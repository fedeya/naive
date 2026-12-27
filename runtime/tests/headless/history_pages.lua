local failures = {}
local function check(name, run)
  local ok, err = pcall(run)
  if not ok then
    failures[#failures + 1] = name .. " " .. tostring(err)
  end
end

local function fixture(count, height)
  local app = naive.headless.new { width = 108, height = 20 }
  app:open("/work/paging")
  app:lua([[
    naive.g.hide_sidebar = true
    function reader()
      return naive.ui.document_state("@window:" .. naive.windows.current().id .. ":naive.history")
    end
  ]])
  local lines = {}
  for i = 1, count do
    local prompt = ("Question %03d"):format(i)
    app:submit(prompt)
    lines[#lines + 1] = prompt
    local body = {}
    for j = 1, height do
      body[j] = ("Answer %03d line %02d"):format(i, j)
      lines[#lines + 1] = body[j]
    end
    app:notify("reply", { session = 1, text = table.concat(body, "\n") })
  end
  app:feed("<Esc><C-k>")
  local function copy(keys, first, last)
    check(keys, function()
      app:feed("<Esc>Gyy" .. keys)
      local actual = app:lua("print(naive.registers.get().text)")
      local want = table.concat(lines, "\n", first, last)
      assert(actual == want, ("%d vs %d bytes, ends with %s"):format(#actual, #want, actual:sub(-24)))
    end)
  end
  return app, copy, lines
end

check("jump and search across a deferred series of agent reports", function()
  local chat = naive.headless.new { width = 84, height = 16 }
  chat:open("/work/demo")
  chat:lua([[
  naive.g.hide_sidebar=true
  naive.transcript.render=naive.transcript.views.summary
  function report(i)
    local p = require("naive.reports").message(naive.sessions.list({id=1})[1], "Detail "..i, false)
    naive.sessions.follow_up(1,p.text,{origin=p.origin})
  end
]])
  chat:submit("Begin")
  chat:notify("reply", { session = 1, text = "Starting." })
  for i = 1, 24 do
    chat:lua("report(" .. i .. ")")
    chat:notify("reply", { session = 1, text = "Response " .. i })
  end
  assert(chat:screen():find("24 agent updates"), chat:screen())
  chat:feed("<Esc><C-k>gg]t]t")
  chat:lua("assert(naive.windows.current().anchor_turn==25, naive.windows.current().anchor_turn)")
  chat:feed("i")
  chat:submit("Next")
  chat:notify("reply", { session = 1, text = ("Long reply\n"):rep(50) })
  chat:feed("<Esc><C-k>G?Detail 17<CR>")
  assert(chat:screen():find("Detail 17"), chat:screen())
  chat:lua("assert(naive.windows.current().anchor_turn==18, naive.windows.current().anchor_turn)")
end)

local short, copy = fixture(20, 30)
copy("ggyG", 1, 620)
copy("ggVGy", 1, 620)
copy("gg120jyy", 121, 121)
copy("ggV/Question 020<CR>y", 1, 590)
copy("ggy/Question 020<CR>", 1, 589)
check("active label", function()
  short:feed("<Esc>G:vsplit<CR>gg" .. ("j"):rep(240))
  local status = short:screen():match("[^\n]+$")
  assert(status:find("turn 8"), status)
end)
check("split label", function()
  short:lua([[require("naive.defaults").setup { statusline = false }]])
  short:feed("<Esc>Ggg" .. ("j"):rep(240))
  local header = short:screen():match("^[^\n]*")
  assert(header:find("turn 8"), header)
end)
local long, yank, lines = fixture(100, 16)
yank("ygg", 1, 1700)
yank("ggV60jy", 1, 61)
yank("gg" .. ("20j"):rep(8) .. "yy", 161, 161)
yank("G300kyy", 1400, 1400)
yank("gg100}yy", 851, 851)
yank("ggV19]ty", 1, 324)
yank("G?Question 020<CR>yy", 324, 324)
check("set_turn", function()
  long:feed("<Esc>G")
  long:lua("naive.windows.set_turn(50, 20)")
  long:lua([[
    local r = reader()
    assert(r.anchor and r.anchor.item:match("^20/") and r.cursor.item:match("^50/"), r.cursor.item)
  ]])
  long:feed("y")
  local selected = long:lua("print(naive.registers.get().text)")
  assert(selected == table.concat(lines, "\n", 19 * 17 + 1, 50 * 17), selected:sub(-36))
end)
local function rapid(separator, stride)
  local app = naive.headless.new { width = 100, height = 50 }
  app:open("/work/pages")
  app:lua("naive.g.hide_sidebar = true")
  local text, start = {}, {}
  for i = 1, 80 do
    local prompt = ("Question %03d"):format(i)
    app:submit(prompt)
    start[i] = #text + 1
    text[start[i]] = prompt
    local body = {}
    for j = 1, 12 + i * stride % 12 do
      body[j] = ("Answer %03d paragraph %02d"):format(i, j)
      text[#text + 1] = body[j]
    end
    app:notify("reply", { session = 1, text = table.concat(body, separator) })
  end
  app:feed("<Esc><C-k>")
  return function(key, count, turn, paragraph, visual)
    local forward = key == "f" or key == "d"
    local chord = "<C-" .. key .. ">"
    check((visual and "V" or "") .. count .. chord, function()
      local from = forward and "gg" or "G"
      app:feed("<Esc>Gyy" .. from .. (visual and "V" or "") .. chord:rep(count) .. (visual and "y" or "yy"))
      local got = app:lua("print(naive.registers.get().text)")
      local at = start[turn] + paragraph
      local first, last = visual and forward and 1 or at, visual and not forward and #text or at
      local want = table.concat(text, "\n", first, last)
      assert(got == want, ("%d vs %d bytes, ends at %s instead of %s"):format(#got, #want, got:sub(-23), text[last]))
    end)
  end
end

local page = rapid("\n\n", 7)
page("f", 35, 41, 22)
page("f", 36, 43, 0)
page("f", 37, 44, 7)
page("f", 45, 53, 17, true)
page("d", 90, 52, 6, true)
page("b", 45, 30, 1, true)
page("u", 90, 30, 5, true)
local compact = rapid("\n", 1)
compact("d", 90, 80, 20, true)
compact("b", 45, 1, 0, true)

check("non-progressing page loader", function()
  local plugin = naive.headless.new { width = 60, height = 16 }
  plugin:open("/work/loader")
  plugin:feed("<Esc>")
  plugin:lua([[
    local ui = naive.ui
    local resource = naive.resources.create { render = function() end }
    local buffer = naive.buffers.get_or_create(resource, "log")
    calls = 0
    local function publish()
      buffer:replace {
        { id = "start", lines = { { id = "1", text = "Start" } } },
        { id = "pending-" .. calls, deferred = 2 },
        { id = "last", lines = { { id = "1", text = "Last" } } },
      }
    end
    publish()
    ui.root(function()
      return ui.document { key = "log", buffer = buffer, load = function()
        calls = calls + 1
        assert(calls < 2, "retried without progress")
        publish()
      end }
    end)
  ]])
  local ok, err = pcall(function()
    plugin:feed("j")
  end)
  assert(not ok and tostring(err):find("page loader made no progress", 1, true), tostring(err))
  plugin:lua("assert(calls == 1)")
end)

local colors = naive.headless.new { width = 70, height = 24 }
colors:open("/work/colors")
colors:lua([[
  naive.g.hide_sidebar = true
  local document = naive.ui.document
  naive.ui.document = function(opts)
    if opts.key == "naive.history" then
      local prepare = opts.prepare
      opts.prepare = function(widths, draw, views)
        for _, view in ipairs(views) do
          assert(view.key and view.height)
          for key in pairs(view) do
            assert(key == "key" or key == "height", key)
          end
          prepared = true
        end
        return prepare(widths, draw, views)
      end
    end
    return document(opts)
  end
]])
colors:submit("Prompt")
colors:notify("reply", { session = 1, text = "Prose\n\n```lua\nprint(42)\n```\n\nLast" })
colors:lua("assert(prepared)")
local base, prompt, code
for x, y, symbol, _, bg in colors:cells() do
  if x == 0 and y == 0 then
    base = bg
  end
  if x == 1 and y == 0 then
    prompt = bg
  end
  if symbol == "p" and y > 4 and y < 9 then
    code = x
  end
end
check("chat background", function()
  assert(base == "#16151d" and prompt == "#24232f", tostring(base) .. " / " .. tostring(prompt))
end)
check("code inset", function()
  assert(code == 3, tostring(code))
end)
assert(#failures == 0, table.concat(failures, "\n"))

do
  local app = naive.headless.new { width = 90, height = 20, backend = "history" }
  app:open("/work/operator")
  for i = 1, 120 do
    app:submit(("Question %03d"):format(i))
    if i == 20 then
      app:notify("tool", { id = "read", title = "Read  cache.rs", text = "hidden gem" })
    end
    app:notify("append", { text = "Answer " .. i })
    app:notify("finish", {})
  end
  app:feed("<Esc><C-k>gg/gem<CR>")
  app:wait(20)
  assert(app:screen():find("hidden gem", 1, true), app:screen())
  app:feed("kza")
  assert(not app:screen():find("hidden gem", 1, true), app:screen())
  app:feed("gg")
  app:lua([[naive.registers.set { text = "kept", kind = "character" }]])
  for _, keys in ipairs { "yn", "yN" } do
    app:feed(keys)
    app:wait(20)
    local screen = app:screen()
    assert(screen:find("› Question 001", 1, true) and not screen:find("Lua ·", 1, true), keys .. "\n" .. screen)
    local text = app:lua("=naive.registers.get().text")
    assert(text == '"kept"', keys .. " copies " .. text)
  end
end
