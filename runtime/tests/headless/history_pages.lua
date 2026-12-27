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
