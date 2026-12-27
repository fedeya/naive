local failures = {}

local function case(name, width, run)
  local app = naive.headless.new { width = width, height = 30 }
  app:open("/work/edges")
  app:feed("<Esc>")
  app:lua([[
    naive.windows.open(edges, { split = "right" })
    naive.registers.set { text = "kept" }
    function cancelled()
      assert(#yanks == 0, #yanks .. " yanks: " .. tostring(yanks[1] and yanks[1].text))
      assert(naive.registers.get().text == "kept", naive.registers.get().text)
    end
  ]])
  local function press(keys)
    app:feed(keys)
    app:wait(20)
  end
  local ok, err = pcall(run, app, press)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err):sub(1, 300)
  end
end

case("a resize that moves an end of the selection cancels", 180, function(app, press)
  local clipboard = app:inspect().clipboard
  press("ggvit")
  app:resize(110, 30)
  press("y")
  app:lua("cancelled()")
  assert(app:inspect().clipboard == clipboard)
  press("oy")
  app:lua("cancelled(); assert(naive.ui.cursor().anchor)")
  press("jy")
  app:lua("assert(#yanks == 1 and not yanks[1].text:find('<', 1, true), yanks[1].text)")
end)

case("the selection keeps its text after a resize that moves nothing", 180, function(app, press)
  press("ggvit")
  app:resize(170, 24)
  press("y")
  app:lua([[assert(#yanks == 1 and yanks[1].text:find("^<caption"), #yanks)]])
end)

case("a wider preview cancels", 100, function(app, press)
  press("Gkvit")
  app:resize(210, 30)
  press("y")
  app:lua("cancelled()")
end)

for _, shape in ipairs { "line", "character" } do
  case("a structured " .. shape .. " yank of a preview is partial", 100, function(app, press)
    app:lua(("shape = %q"):format(shape))
    press("Gkyit")
    app:lua("assert(#yanks == 1 and yanks[1].partial == true)")
    press("Gkvity")
    app:lua("assert(#yanks == 2 and yanks[2].partial == true)")
    press("ggyit")
    app:lua("assert(#yanks == 3 and yanks[3].partial == false)")
  end)
end

case("registers cannot change during render", 100, function(app)
  app:lua("probe = true; naive.ui.redraw()")
  app:wait(20)
  app:lua([[
    assert(stored == false and tostring(reason):find("during render"), tostring(reason))
    cancelled()
  ]])
end)

case("invalid names and text leave registers alone", 100, function(app)
  app:lua([[
    for _, name in ipairs { "A", "_", "😁", "", "ab", '"', 1 } do
      assert(not pcall(naive.registers.set, { text = "lost" }, name), tostring(name))
      assert(not pcall(naive.registers.get, name), tostring(name))
    end
    assert(not pcall(naive.registers.set, { text = "bad \255" }, "a"))
    assert(not pcall(naive.registers.set, { text = "lost", kind = "\255" }, "a"))
    assert(naive.registers.get("a") == nil)
    cancelled()
  ]])
end)

for _, keys in ipairs { "ggyit", "ggvity" } do
  case("an export with invalid UTF-8 cancels " .. keys, 100, function(app, press)
    app:lua([[result = "bad \255"]])
    press(keys)
    app:lua("cancelled()")
  end)
  case("validate has to return true for " .. keys, 100, function(app, press)
    app:lua([[verdict = "denied"]])
    press(keys)
    app:lua("cancelled()")
  end)
end

case("a put continues its mapping", 100, function(app, press)
  press("ggZX")
  app:lua([[
    assert(naive.sessions.draft(1) == "caption", naive.sessions.draft(1))
    assert(at == "photo", tostring(at))
  ]])
end)

case("an empty put stops its mapping", 100, function(app, press)
  press("ggWX")
  app:lua([[assert(at == "text" and naive.sessions.draft(1) == "", tostring(at))]])
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
