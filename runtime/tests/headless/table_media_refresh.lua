local function refresh(suffix)
  local app = naive.headless.new { width = 88, height = 26 }
  app:open("/work/changing")
  app:lua([[
  naive.g.hide_sidebar = true
  local start = naive.buffers.markdown
  naive.buffers.markdown = function(opts)
    local job = start(opts)
    local poll = job.poll
    job.poll = function(...)
      if expected and reading() ~= expected then moved = true end
      if hold then paused = true return nil, false end
      local patch, done = poll(...)
      if done then settled = true end
      return patch, done
    end
    return job
  end
  naive.transcript.bodies.message = function(item)
    if removed then return end
    local text = table.concat(item.chunks)
    return {
      format = "markdown",
      images = {{
        offset = text:find(")", 1, true), value = action,
        thumbnail = { columns = 1, rows = 1, rgba = "/wAA/w==" },
      }},
    }
  end
  local key = "@window:"..naive.windows.current().id..":naive.history"
  function reading()
    local s = naive.ui.document_state(key)
    return table.concat({s.top_index,s.top.item,s.top.line,s.top.byte,s.cursor.item,s.cursor.line,s.cursor.byte}, " ")
  end
]])
  app:submit("Long reply")
  local lines = {}
  for i = 1, 800 do
    lines[i] = ("Record %04d with enough text for a background Markdown worker."):format(i)
  end
  local text = table.concat(lines, "\n") .. suffix
  app:notify("reply", { session = 1, text = text })
  local function settle(check)
    for _ = 1, 100 do
      app:wait(10)
      if check then
        check()
      end
      if app:lua("=settled") == "true" then
        return
      end
    end
    error("worker did not finish")
  end
  settle()
  assert(app:screen():find("▀", 1, true))
  app:feed("<Esc><C-k>G30k")
  local before = app:lua("=reading()")
  local record = assert(app:screen():match("Record %d+"), app:screen())
  local function stable()
    assert(app:screen():find(record, 1, true), app:screen())
    local after = app:lua("=reading()")
    assert(after == before, after .. " expected " .. before)
  end
  for _, change in ipairs { 'action = "test:ready"', "removed = true" } do
    app:lua(change .. [[
    expected = reading()
    hold, paused, settled = true, false, false
    naive.transcript.invalidate()
    naive.ui.redraw()
  ]])
    stable()
    app:lua("assert(paused)")
    for _ = 1, 3 do
      app:wait(20)
      stable()
    end
    app:lua("hold=false")
    settle(stable)
    app:lua("assert(not moved)")
  end
  app:feed("G")
  local final = app:screen()
  assert(final:find("test", 1, true) and not final:find("▀", 1, true), final)
end

refresh("\n\n| Preview |\n|---|\n| ![test](a.jpg) |")
refresh("\n![test](a.jpg)")
