local t = require("test")
local ui = naive.ui
require("naive.defaults").setup { sidebar = false }
local function setup(app)
  app:open("/demo")
  app:turn("First question", "First **answer**")
  app:turn("Second question", "Second answer")
  local function key(keys)
    app:feed(keys)
    app:panes(80, 22)
  end
  app:panes(80, 22)
  return key
end
t.it("navigates native history with motions, visual selections and turn exports", function(app)
  local key = setup(app)
  key("gg")
  key("yit")
  t.eq("User: First question\n\nAssistant: First **answer**", naive.registers.get().text)
  key("}")
  key("V")
  key("y")
  t.eq("First answer", naive.registers.get().text)
  key("{")
  key("v")
  key("it")
  key("j")
  key("y")
  assert(naive.registers.get().text:find("Second question", 1, true))
  key("G")
  key("v")
  key("at")
  key("y")
  t.eq("User: Second question\n\nAssistant: Second answer", naive.registers.get().text)
end)
t.it("remembers independent readers for the four built-in projections", function(app)
  local key = setup(app)
  local buffers = {}
  for _, name in ipairs { "full", "compact", "summary", "minimal" } do
    naive.transcript.render = naive.transcript.views[name]
    app:panes(79, 22)
    key("gg")
    key("yit")
    local buffer = naive.buffers.get_or_create(app:current().conversation, "history/" .. name)
    assert(buffer.revision > 0 and not buffers[buffer])
    buffers[buffer] = true
  end
end)
t.it("deduplicates pending redraw timers and cancels them when suspended", function(app)
  local real_markdown = naive.buffers.markdown
  local real_defer = naive.defer
  local real_cancel = naive.cancel_timer
  local scheduled, cancelled = {}, {}
  naive.buffers.markdown = function(opts)
    local stream = real_markdown(opts)
    local blocked = true
    return {
      append = function(_, ...)
        return stream:append(...)
      end,
      resize = function(_, ...)
        return stream:resize(...)
      end,
      poll = function(_, index)
        if blocked then
          return {}, false
        end
        return stream:poll(index)
      end,
      close = function()
        blocked = false
        return stream:close()
      end,
    }
  end
  naive.defer = function(ms, fn, ...)
    if ms == 10 then
      scheduled[#scheduled + 1] = fn
      return
    end
    return real_defer(ms, fn, ...)
  end
  naive.cancel_timer = function(fn)
    if fn == scheduled[1] then
      cancelled[#cancelled + 1] = fn
    end
    return real_cancel(fn)
  end
  local ok, err = pcall(function()
    app:open("/demo")
    local long = string.rep("Paragraph text for streaming markdown. ", 500)
    app:turn("Question", long .. "\n\n" .. long)
    app:panes(80, 22)
    t.eq(1, #scheduled)
    t.eq(0, #cancelled)
    app:panes(79, 22)
    t.eq(1, #scheduled)
    app:open("/other")
    app:panes(80, 22)
    t.eq(1, #cancelled)
    t.eq(scheduled[1], cancelled[1])
  end)
  naive.buffers.markdown = real_markdown
  naive.defer = real_defer
  naive.cancel_timer = real_cancel
  assert(ok, err)
end)
t.it("reuses cached image_rows across frames instead of recomputing every frame", function(app)
  local real_image_rows = ui.image_rows
  local decorate_calls = 0
  ui.image_rows = function(image, slot, cell)
    if type(slot) == "table" then
      decorate_calls = decorate_calls + 1
    end
    return real_image_rows(image, slot, cell)
  end
  local thumb = { width = 400, height = 400, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
  local old_override = naive.transcript.markdown.paragraph
  naive.transcript.markdown.paragraph = function()
    return {
      lines = {
        { id = "pic", media = { id = 1, width_px = 400, height_px = 400, max_rows = 2, max_columns = 4 } },
      },
      images = { thumb },
    }
  end
  local ok, err = pcall(function()
    app:open("/img")
    app:turn("Show", "hello")
    app:panes(80, 22)
    local first = decorate_calls
    assert(first > 0, "expected image_rows to render")
    app:panes(80, 22)
    t.eq(first, decorate_calls)
  end)
  ui.image_rows = real_image_rows
  naive.transcript.markdown.paragraph = old_override
  assert(ok, err)
end)
