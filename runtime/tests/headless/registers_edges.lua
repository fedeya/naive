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

case("a resize that moves an end of the selection cancels", 210, function(app, press)
  local clipboard = app:inspect().clipboard
  app:lua([[shape = "character"]])
  press("Gkvit")
  app:lua([[
    function shown()
      local length
      assert(naive.ui.document_action(naive.ui.cursor().list,function(ctx)
        local a,z=ctx.document:item_bounds("log")
        length=#ctx.document:slice(a,z)
      end))
      return length
    end
    before = shown()
  ]])
  app:resize(110, 30)
  app:lua("assert(shown() < before and naive.ui.cursor().anchor)")
  press("y")
  app:lua("cancelled()")
  assert(app:inspect().clipboard == clipboard)
  press("oy")
  app:lua("cancelled(); assert(naive.ui.cursor().anchor)")
  press("ly")
  app:lua("assert(#yanks == 1 and not yanks[1].text:find('<', 1, true), yanks[1].text)")
end)

for _, keys in ipairs { "y", "oy", "ooy" } do
  case("an image that changes height keeps the export for " .. keys, 180, function(app, press)
    app:lua([[
      function strips()
        local key=naive.ui.cursor().list
        return naive.ui.document_row(key,"after").y-naive.ui.document_row(key,"photo").y
      end
    ]])
    press("ggvit")
    app:lua("tall = strips()")
    app:resize(110, 30)
    app:lua("assert(strips() < tall, strips())")
    press(keys)
    app:lua([[
      assert(#yanks == 1 and yanks[1].text == "<caption\nALT>", yanks[1] and yanks[1].text)
      assert(yanks[1].partial == false)
    ]])
  end)
end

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

case("a put does nothing without a listener", 100, function(app, press)
  press("ggZX")
  app:lua([[
    assert(naive.sessions.draft(1) == "", naive.sessions.draft(1))
    assert(naive.registers.get().text == "caption" and #yanks == 1)
    assert(at == "text", "the rest of the mapping is discarded, not run at " .. tostring(at))
  ]])
end)

case("a put continues its mapping", 100, function(app, press)
  app:lua("put_in_draft()")
  press("ggZX")
  app:lua([[
    assert(naive.sessions.draft(1) == "caption", naive.sessions.draft(1))
    assert(at == "photo", tostring(at))
  ]])
end)

case("an empty put stops its mapping", 100, function(app, press)
  app:lua("put_in_draft()")
  press("ggWX")
  app:lua([[assert(at == "text" and naive.sessions.draft(1) == "", tostring(at))]])
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
