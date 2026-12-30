local function new(backend)
  local app = naive.headless.new { width = 80, height = 30, backend = backend }
  app:open("/work/review")
  app:lua([[
    naive.g.hide_sidebar = true
    naive.transcript.on_click = function(value) clicked=value end
  ]])
  return app
end

local function failing()
  local app = new("history")
  app:lua([[
    workers, failures = 0, 0
    local worker = naive.buffers.markdown
    naive.buffers.markdown = function(...)
      workers=workers+1
      return worker(...)
    end
    naive.transcript.markdown.code = function()
      failures=failures+1
      error("always fails")
    end
    naive.transcript.markdown.quote = function()
      return {lines={{id="invalid", text="two\nlines"}}}
    end
    naive.transcript.markdown.heading = function()
      return {lines={{id="title",text="Custom title"}}}
    end
  ]])
  app:submit("Long reply")
  app:notify("append", {
    session = 1,
    text = ("Long paragraph with enough bytes for the worker.\n"):rep(850)
      .. "\n# Title\n\n```txt\nNative code\n```\n\n> Native quote\n\n",
  })
  for _ = 1, 100 do
    app:wait(10)
    if app:screen():find("Native quote", 1, true) or app:lua("=workers > 2") == "true" then
      break
    end
  end
  app:notify("append", { session = 1, text = "End of reply" })
  for _ = 1, 100 do
    app:wait(10)
    if app:screen():find("End of reply", 1, true) or app:lua("=workers > 2") == "true" then
      break
    end
  end
  app:wait(60)
  app:lua([[assert(workers==1 and failures==1, workers.." workers and "..failures.." errors")]])
  local screen = app:screen()
  assert(screen:find("Native code") and screen:find("Native quote") and screen:find("Custom title"), screen)
  local _, warnings = screen:gsub("Lua · ", "")
  assert(warnings == 2 and screen:find("always fails") and screen:find("End of reply"), screen)
end

local function pictures()
  local app = new()
  app:lua([[
    local native = {width=2,height=1,columns=1,rows=1,rgba="/wAA/w=="}
    local custom = {width=2,height=1,columns=1,rows=1,rgba="AAD//w=="}
    naive.transcript.bodies.message = function()
      return {format="markdown",images={{url="original.png",thumbnail=native}}, rows=2}
    end
    naive.transcript.markdown.code = function(block)
      return {id=block.id, images={[1]=custom,chart=custom}, lines={
        {id="label",text="Chart"},
        {id="first",media={id=1,width_px=2,height_px=1,max_rows=2,action="custom"}},
        {id="second",media={id="chart",width_px=2,height_px=1,max_rows=2,action="other"}},
      }}
    end
  ]])
  app:submit("Compare")
  app:notify("reply", { session = 1, text = "![Original](original.png)\n\n```\nplot\n```" })
  local rows = {}
  for x, y, symbol, fg in app:cells() do
    if x == 4 and symbol == "▀" then
      rows[#rows + 1] = { y = y, fg = fg }
    end
  end
  assert(#rows == 6, app:screen())
  assert(rows[1].fg ~= rows[3].fg and rows[3].fg == rows[5].fg, naive.json.encode(rows))
  for i, target in ipairs { "original.png", "custom", "other" } do
    app:click(4, rows[2 * i - 1].y)
    app:lua(("assert(clicked==%q,tostring(clicked)) clicked=nil"):format(target))
  end
  app:feed("<Esc><C-k>G<CR>")
  app:lua([[assert(clicked=="other",tostring(clicked))]])
end

local function fallback()
  local app = new()
  app:lua([[
    local image = {width=2,height=1,columns=1,rows=1,rgba="/wAA/w=="}
    naive.transcript.bodies.message = function()
      return {format="markdown",rows=2,images={
        {thumbnail=image,value="attachment"},
        {thumbnail=image,value="embedded",url="a.png"},
        {thumbnail=image,value="absent",url="b.png"},
        {thumbnail=image,value="stale",offset=3},
      }}
    end
  ]])
  app:submit("Attachments")
  app:notify("reply", { session = 1, text = "![First](a.png)\nLast line" })
  local screen = app:screen()
  local strip = ("▀"):rep(8)
  assert(screen:find(("  " .. strip .. "\n"):rep(2) .. "  Last line" .. ("\n  " .. strip):rep(6), 1, true), screen)
  local _, n = screen:gsub(strip, "")
  assert(n == 8)
  for i, expected in ipairs { "embedded", "attachment", "absent", "stale" } do
    app:click(5, i == 1 and 4 or 3 + 2 * i)
    app:lua(("assert(clicked==%q,tostring(clicked)) clicked=nil"):format(expected))
  end
end

local function malformed()
  for _, image in ipairs {
    { rgba = "not-valid" },
    { columns = 1, rows = 1, rgba = "invalid!" },
    { columns = 1, rows = 1, rgba = "AAAAAAAA" },
    { columns = 0, rows = 1, rgba = "/wAA/w==" },
    { columns = 1, rows = 1, rgba = "/wAA/w==", width = 0, height = 2 },
  } do
    local app = new()
    app:lua(([[
      local image = naive.json.decode(%q)
      naive.transcript.markdown.code = function()
        return {images={plot=image},lines={
          {id="chart",media={id="plot",width_px=2,height_px=1,max_rows=2}}
        }}
      end
    ]]):format(naive.json.encode(image)))
    app:submit("Chart")
    app:notify("reply", { session = 1, text = "Intro\n\n```txt\nNative chart\n```\n\nTail" })
    for _, width in ipairs { 80, 52 } do
      app:resize(width, 30)
      local screen = app:screen()
      local _, warnings = screen:gsub("Lua · ", "")
      assert(warnings == 1 and screen:find("Intro.*Native chart.*Tail"), screen)
      assert(not screen:find("▀", 1, true), screen)
    end
  end
end

local function nested_list_override()
  local app = new()
  app:lua([[
    seen_source = nil
    replace_list = true
    naive.markdown.register("card", function(src)
      return { lines = { { naive.ui.span("CARD:" .. src, "accent") } } }
    end)
    naive.transcript.markdown.list = function(block)
      seen_source = block.source()
      if not replace_list then return nil end
      return { lines = { { id = "custom", text = "CUSTOM-LIST" } } }
    end
  ]])
  app:submit("Nested")
  local body = "- before\n\n  ```card\n  hello\n  ```\n\n- after"
  app:notify("reply", { session = 1, text = body })
  local screen = app:screen()
  assert(screen:find("CUSTOM-LIST", 1, true), screen)
  assert(not screen:find("before", 1, true) and not screen:find("after", 1, true), screen)
  app:lua(([[assert(seen_source == %q, tostring(seen_source))]]):format(body))
  app:lua([[replace_list = false; naive.transcript.invalidate()]])
  for _ = 1, 50 do
    app:wait(10)
    if app:screen():find("CARD:hello", 1, true) then
      break
    end
  end
  local fallback_screen = app:screen()
  assert(
    fallback_screen:find("before", 1, true)
      and fallback_screen:find("CARD:hello", 1, true)
      and fallback_screen:find("▸ card", 1, true)
      and fallback_screen:find("after", 1, true),
    fallback_screen
  )
end

nested_list_override()
malformed()
failing()
pictures()
fallback()
