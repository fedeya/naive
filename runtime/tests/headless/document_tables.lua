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
naive.keymap.set("n","gx",function(ctx)
  saved = ctx.cursor.source_byte
  assert(not ctx.anchor and not ctx.shape)
end,{buffer=doc})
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
      app:lua(("assert(not naive.ui.cursor().anchor and naive.registers.get().text==%q); saved = nil"):format(expected))
      app:feed("gx")
      app:lua("assert(saved)")
    end
  end
  compare(
    "vG$",
    "alpha",
    "END",
    "alpha\ttexto  界 é\tsuper_long_identifier_1234567890\nbeta\ta|b * \\\t\nomega\tdone\tEND"
  )
  compare("vwe", "alpha", "texto", "alpha\ttexto")
  compare("wvgj0e", "texto", "beta", "texto  界 é\tsuper_long_identifier_1234567890\nbeta")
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

local function report(markdown)
  app = naive.headless.new { width = 40, height = 18 }
  app:open("/work/report")
  app:feed("<Esc>")
  app:lua(([[
    local ui = naive.ui
    local res = naive.resources.create { render = function() end }
    local doc = naive.buffers.get_or_create(res, "report")
    doc:replace {
      { id = "intro", lines = { { id = "title", text = "Before" } } },
      { id = "table", markdown_table = %q },
      { id = "end", lines = { { id = "tail", text = "After" } } },
    }
    ui.root(function() return ui.document { key = "report", buffer = doc } end)
  ]]):format(markdown))
end

local function drag_both(x, y, u, v, expected)
  app:drag(x, y, u, v)
  eq(expected, copied())
  app:lua("assert(not naive.ui.cursor().anchor)")
  app:drag(u, v, x, y)
  eq(expected, copied())
  app:lua("assert(not naive.ui.cursor().anchor)")
end

local function wrapped()
  report("| A | Notes |\n|---|---|\n| h1 | h2 |\n| one two three four five six seven | xval |")
  local x, y = find("┌")
  local u, v = find("┘")
  drag_both(x, y, u, v, "A\tNotes\nh1\th2\none two three four five six seven\txval")
  app:feed("<Esc>")
  local a, b = find("xval")
  local c, d = find("seven")
  drag_both(a, b, c, d, "seven\tx")
end

local function vertical()
  report("| A | Notes |\n|---|---|\n| alpha long | uno |\n| beta x | dos |\n| gamma | tres |")
  local x, y = find("long")
  drag_both(x, y, x, y + 2, "long\tuno\nbeta x\tdos\ngamma")
end

local function cursor()
  report("| A | Notes |\n|---|---|\n| alpha | first |\n| | |\n| beta | last |")
  local function bg(x, y)
    for col, row, _, _, color in app:cells() do
      if col == x and row == y then
        return color
      end
    end
    error("missing cell")
  end
  local x, y = find("A ")
  local plain = bg(x, y)
  app:feed("j")
  assert(bg(x, y) ~= plain, "invisible header cursor\n" .. app:screen())
  app:feed("jj")
  local _, last = find("beta")
  assert(bg(x, last - 1) ~= plain, "invisible empty row")
  app:feed("l")
  assert(bg(x, last - 1) ~= plain, "invisible empty row after l")
  app:feed("Gk")
  assert(bg(x, last) ~= plain, "invisible last row")
end

local function empty_header()
  report("| | |\n|---|---|\n| x | y |")
  find("x")
  app:feed("jj0v$y")
  eq("x\ty", copied())
end

local function references()
  report("| [x][r]&#x301; | n |\n|---|---|\n| a | b |\n\n[r]: http://example.test")
  find("http://example.test")
  app:feed("j0v$y")
  eq("x́\tn", copied())
end

local function rows_and_counts()
  local tables = {
    "| Name | Data | Details |\n|---|---|---|\n| | text | end |",
    "| | Data | |\n|---|---|---|\n| | | end |\n| | | |\n| one two three | | four five |",
    "| A | B |\n|---|---|\n| | |\n| | last words here |",
  }
  for n, markdown in ipairs(tables) do
    report(markdown)
    app:lua([[naive.keymap.set({"n","x"}, "X", function(ctx)
      local c = ctx.cursor
      at = c.item .. ":" .. c.line .. ":" .. c.byte
    end)]])
    for _, width in ipairs { 24, 40, 80 } do
      app:resize(width, 30)
      for _, visual in ipairs { "", "v" } do
        local label = ("table %d at %d%s"):format(n, width, visual)
        local function at(keys)
          app:feed("<Esc>gg" .. visual .. keys .. "X")
          return assert(load("return " .. app:lua("return at")))()
        end
        local stops = { at("") }
        while true do
          local next = at(("j"):rep(#stops))
          if next == stops[#stops] then break end
          stops[#stops + 1] = next
          assert(#stops < 40, label)
        end
        eq("end:tail:0", stops[#stops])
        local last = #stops - 1
        for i = 1, last do
          assert(at(i .. "j") == stops[i + 1], ("%s: %dj gave %s, not %s"):format(label, i, at(i .. "j"), stops[i + 1]))
          local repeated, counted = at(last .. "j" .. ("k"):rep(i)), at(last .. "j" .. i .. "k")
          assert(repeated == stops[#stops - i], ("%s: %d k gave %s, not %s"):format(label, i, repeated, stops[#stops - i]))
          assert(counted == repeated, ("%s: %dk gave %s, not %s"):format(label, i, counted, repeated))
        end
      end
    end
  end
end

rows_and_counts()
wrapped()
vertical()
cursor()
empty_header()
references()
