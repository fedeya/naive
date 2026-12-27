local epic = require("naive.epic")
local links = require("naive.links")
local ui = require("naive.ui")
local M = {}

function M.target(coordinator, section, text)
  local key = epic.request_key(section, text)
  local raw = coordinator.links[key]
  local ok, source = pcall(naive.json.decode, raw or "{}")
  if not ok or type(source) ~= "table" then
    source = {}
  end
  return {
    key = key,
    text = text,
    section = section,
    raw = raw,
    epic = coordinator.links[epic.links.notes],
    coordinator = coordinator.uuid,
    host = coordinator.host,
    uuid = not raw and coordinator.uuid or source.uuid,
    anchor = source.anchor,
    blocks = type(source.blocks) == "string" and source.blocks or nil,
    recommendation = type(source.recommendation) == "string" and source.recommendation or nil,
    answer = type(source.answer) == "string" and source.answer or nil,
    options = type(source.options) == "table" and source.options or nil,
  }
end

local function resolve(target)
  if type(target.uuid) ~= "string" then
    return
  end
  local notes = naive.bridge.call("epic.notes", target.epic, nil, { host = target.host })
  if not notes or not utf8.len(notes.text) then
    return
  end
  local session
  for _, candidate in ipairs(naive.sessions.list { uuid = target.uuid }) do
    if candidate.uuid == target.uuid and candidate.host == target.host then
      session = candidate
    end
  end
  if not session then
    return
  end
  local coordinator, id = epic.find(naive.sessions.list(), session.id)
  if id ~= target.epic or coordinator.uuid ~= target.coordinator or coordinator.links[target.key] ~= target.raw then
    return
  end
  for _, part in ipairs(epic.outline(notes.text)) do
    if part.name == target.section then
      for _, block in ipairs(part.blocks) do
        if block.item and block.text == target.text then
          return session, coordinator
        end
      end
    end
  end
end

local function changed()
  naive.notify("Request changed or source unavailable · reopen the epic")
end

local function accepts(session)
  local writable = naive.sessions.list({ id = session.id, writable = true })[1]
  if not writable or session.queued or session.status == "needs_input" or session.busy and not session.steerable then
    naive.notify("Session cannot accept a reply · use gd to open it")
    return false
  end
  return true
end

local function delivery(session, token)
  local current = naive.sessions.list({ id = session.id })[1]
  if not current or current.uuid ~= session.uuid then
    return
  end
  local turns = naive.sessions.turns(current.id, session.busy and { last = 1 } or { last = 1, items = 0 })
  local turn = turns and turns[1]
  if not turn then
    return
  end
  local function status(item)
    local origin = item.data and item.data.origin
    if origin and origin.kind == "epic.reply" and type(origin.data) == "table" and origin.data.token == token then
      return item.status
    end
  end
  if not session.busy then
    return status(turn.prompt_item)
  end
  for _, item in ipairs(turn.items) do
    if item.kind == "prompt" then
      local state = status(item)
      if state then
        return state
      end
    end
  end
end

function M.reply(target, compose)
  local session = resolve(target)
  if not session then
    return changed()
  end
  if not accepts(session) then
    return
  end
  if not session.busy and not naive.sessions.turns(session.id, { last = 0 }) then
    naive.sessions.load(session.id)
  end
  compose(session, function(answer)
    local current = resolve(target)
    if not current or current.id ~= session.id then
      changed()
      return "changed"
    end
    if not accepts(current) then
      return
    end
    if not current.busy and not naive.sessions.turns(current.id, { last = 0 }) then
      naive.notify("History unavailable · reply not sent")
      return
    end
    local submit = current.busy and naive.sessions.steer or naive.sessions.follow_up
    local prompt = "Reply to this epic item:\n> " .. target.text:gsub("\n", "\n> ") .. "\n\n" .. answer
    local token = ("%x-%x"):format(os.time(), math.random(0, 0x7fffffff))
    submit(current.id, prompt, { origin = { kind = "epic.reply", data = { epic = target.epic, token = token } } })
    naive.sleep(0)
    local state = delivery(current, token)
    while state == "running" do
      naive.sleep(100)
      state = delivery(current, token)
    end
    if state ~= "completed" then
      return
    end
    local _, coordinator = resolve(target)
    if coordinator then
      naive.sessions.set_link(
        coordinator.id,
        target.key,
        naive.json.encode {
          uuid = current.uuid,
          anchor = target.anchor,
          blocks = target.blocks,
          recommendation = target.recommendation,
          options = target.options,
          answer = answer,
        }
      )
    end
    return "accepted"
  end)
end

function M.jump(target)
  local session = resolve(target)
  if not session then
    return changed()
  end
  local id = session.id
  local visible = naive.windows.find { resource = session.conversation, visible = true }
  if visible then
    naive.windows.focus(visible.id)
  else
    naive.windows.open(session.conversation, { split = "right", collapse_below = 100 })
  end
  if not target.anchor then
    return
  end
  naive.defer(0, function()
    local win = naive.windows.current()
    if not win or win.resource ~= session.conversation then
      return
    end
    naive.sessions.load(id, function()
      for page = 1, 8 do
        local view = naive.windows.current()
        if not view or view.id ~= win.id or view.resource ~= session.conversation then
          return
        end
        local found
        for _, turn in ipairs(naive.sessions.turns(id, { items = 0 }) or {}) do
          if epic.anchor(turn.prompt) == target.anchor then
            if found then
              return naive.notify("Multiple turns match this request")
            end
            found = turn.index
          end
        end
        if found then
          return naive.windows.set_turn(found)
        end
        local current = naive.sessions.list({ id = id })[1]
        if not current or not current.has_older or page == 8 or not naive.sessions.load_older(id, 24) then
          break
        end
      end
      naive.notify("Original turn unavailable")
    end)
  end)
end

function M.open(target)
  local choices, seen = {}, {}
  for _, action in ipairs(links.actions("message", target.text)) do
    local path = action.value
    if not seen[path] then
      seen[path] = true
      choices[#choices + 1] = path
    end
  end
  if #choices == 0 then
    return M.jump(target)
  end
  local path = choices[1]
  if #choices > 1 then
    path = ui.select(choices, { preset = "select", prompt = "Review evidence", action = "open" })
  end
  if not path then
    return
  end
  local session = resolve(target)
  if not session then
    return changed()
  end
  if path:sub(1, 2) == "./" then
    path = session.cwd .. path:sub(2)
  end
  links.open(path, { host = session.host or false })
end

return M
