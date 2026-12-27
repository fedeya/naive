local app = naive.headless.new { width = 90, height = 36 }
app:open("/work/tables")
app:feed("<Esc>")
app:lua([[
local ui = naive.ui
local res = naive.resources.create { render = function() end }
local doc = naive.buffers.get_or_create(res, "tables")
local md = [=[| Name | Notes | Identifier |
|---|---|---|
| alpha | [texto](https://example.test)  界 é | super_long_identifier_1234567890 |
| beta | a\|b \* \\ | |
| omega | done | END |]=]
doc:replace { { id = "report", markdown_table = md } }
naive.keymap.set("n","gx",function(ctx) saved = ctx.cursor.source_byte end,{buffer=doc})
ui.root(function() return ui.document { key="table",buffer=doc } end)
expected = md:find("xto",1,true)-1
]])
local function eq(a, b)
  assert(a == b, ("%q expected %q\n%s"):format(tostring(b), tostring(a), app:screen()))
end
local function copied()
  app:wait(20)
  return app:inspect().clipboard
end
local function find(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local x = line:find(text, 1, true)
    if x then
      return utf8.len(line:sub(1, x - 1)), y
    end
    y = y + 1
  end
  error(text .. " missing\n" .. app:screen())
end
app:feed("ggj0wll")
for _, width in ipairs { 90, 34, 52, 90 } do
  app:resize(width, 36)
  app:feed("gx")
  app:lua("assert(saved==expected,tostring(saved)..' expected '..expected)")
end
app:feed("gg0l")
for _, width in ipairs { 90, 34, 52, 90 } do
  app:resize(width, 36)
  app:feed("gx")
  app:lua("assert(saved==3,tostring(saved))")
end
for _, width in ipairs { 90, 52, 34, 24 } do
  app:resize(width, 36)
  eq(width >= 52, app:screen():find("┌", 1, true) ~= nil)
  local function background(x, y)
    for col, row, _, _, bg in app:cells() do
      if col == x and row == y then
        return bg
      end
    end
    error("cell missing")
  end
  local function mouse(kind, x, y)
    app:input { Mouse = { kind = { [kind] = "Left" }, column = x, row = y, modifiers = "" } }
  end
  local x, y = find("alpha")
  local tx, ty = find("texto")
  local hx, hy = find("https")
  local ux, uy = find("super")
  local function painted()
    local selected = background(x, y)
    assert(selected ~= background(0, y))
    eq(selected, background(tx, ty))
    eq(background(0, y), background(hx, hy))
    eq(background(0, y), background(tx - 1, ty))
  end
  app:feed("ggj0vf_")
  painted()
  app:feed("<Esc>")
  mouse("Down", ux + 5, uy)
  mouse("Drag", x, y)
  painted()
  mouse("Up", x, y)
  eq("alpha\ttexto  界 é\tsuper_", copied())
  app:feed("<Esc>ggj05lviwy")
  eq("texto", copied())
  app:feed("hviwy")
  eq("alpha", copied())
  app:feed("wtov0y")
  eq("alpha\ttext", copied())
  app:feed("jkwbviwy")
  eq("alpha", copied())
  if width >= 52 then
    local right, bottom = find("┘")
    app:drag(0, 0, 0, bottom)
    eq("alpha", copied())
    app:lua("assert(not naive.ui.cursor().anchor)")
    app:drag(0, 0, right, bottom)
    eq(
      "Name\tNotes\tIdentifier\nalpha\ttexto  界 é\tsuper_long_identifier_1234567890\nbeta\ta|b * \\\t\nomega\tdone\tEND",
      copied()
    )
    app:feed("<Esc>")
    app:drag(right, bottom, 0, 0)
    eq(
      "Name\tNotes\tIdentifier\nalpha\ttexto  界 é\tsuper_long_identifier_1234567890\nbeta\ta|b * \\\t\nomega\tdone\tEND",
      copied()
    )
    app:feed("<Esc>")
  end
  app:feed("ggj0wviwy")
  eq("texto", copied())
  local function compare(keys, first, last, expected)
    app:feed("<Esc>ggj0" .. keys .. "y")
    eq(expected, copied())
    local x, y = find(first)
    local u, v = find(last)
    u = u + #last - 1
    for _, reverse in ipairs { false, true } do
      app:feed("<Esc>")
      if reverse then
        app:drag(u, v, x, y)
      else
        app:drag(x, y, u, v)
      end
      eq(expected, copied())
      app:lua(("assert(naive.ui.cursor().anchor and naive.registers.get().text==%q)"):format(expected))
      app:feed("y")
      eq(expected, copied())
    end
  end
  compare(
    "vG$",
    "alpha",
    "END",
    "alpha\ttexto  界 é\tsuper_long_identifier_1234567890\nbeta\ta|b * \\\t\nomega\tdone\tEND"
  )
  compare("vwe", "alpha", "texto", "alpha\ttexto")
  compare("wvj0e", "texto", "beta", "texto  界 é\tsuper_long_identifier_1234567890\nbeta")
  app:feed("<Esc>ggj0viwy")
  eq("alpha", copied())
  local function empty(label)
    local x, y = find(label)
    app:drag(x, y, x + 3, y)
    eq("alpha", copied())
    app:lua("assert(not naive.ui.cursor().anchor and naive.registers.get().text=='alpha')")
  end
  empty(width >= 52 and "┌" or "Notes:")
  empty("https")
end
