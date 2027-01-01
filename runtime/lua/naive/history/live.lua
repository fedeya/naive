local ui = require("naive.ui")

local status = { running = "working", completed = "done", failed = "error" }

local function latest_turn(id)
  local session = naive.sessions.list({ id = id })[1]
  return session and session.latest_turn
end

local function valid_rows(lines)
  if not lines or #lines == 0 then
    return false
  end
  for _, line in ipairs(lines) do
    if type(line) ~= "string" then
      for _, span in ipairs(line) do
        if type(span.text) ~= "string" then
          return false
        end
      end
    end
  end
  return true
end

return function(area, render, height, key)
  local session_id, win, sessions = area.session.id, area.window, area.sessions
  return ui.text(function(width, rows, vim)
    local latest = latest_turn(session_id)
    if not latest then
      return
    end
    local state, index = win.state, latest.index
    if state.activity_turn ~= index or state.activity_session ~= session_id then
      state.activity_turn, state.activity_session = index, session_id
      state.activity_start = naive.now_ms()
    end
    local turn = {
      session = session_id,
      sessions = sessions,
      window = win.id,
      window_state = state,
      index = index,
      status = status[latest.status] or latest.status,
      waiting = latest.requests,
      progress = latest.progress,
      activity = latest.activity,
      error = latest.error,
      duration_ms = latest.duration_ms,
      elapsed_ms = naive.now_ms() - state.activity_start,
      width = width,
      height = rows,
      mode = naive.mode(),
      vim = vim,
      latest_item = function(kind)
        local entry = latest.items[kind]
        return index, entry and entry.id, entry and entry.bytes
      end,
    }
    local published = false
    if latest.interruptible then
      function turn.interrupt()
        local current = published and latest_turn(session_id)
        if current and current.index == index then
          naive.sessions.interrupt(session_id)
        end
      end
    end
    local reading = ui.document_state(key)
    if reading and not reading.follow and reading.rows > reading.height then
      function turn.follow()
        if published then
          ui.document_action(key, function(ctx)
            ctx.reader:follow(true)
          end)
        end
      end
    end
    local lines, delay = render(turn)
    published = width > 0 and rows > 0 and valid_rows(lines)
    return lines, delay
  end, { height = height, dim_with = key })
end
