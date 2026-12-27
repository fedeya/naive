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
  local notes = naive.bridge.call("epic.notes", target.epic)
  if not notes or not utf8.len(notes.text) then
    return
  end
  local session = naive.sessions.list({ uuid = target.uuid })[1]
  if not session or session.uuid ~= target.uuid then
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
  local writable = naive.sessions.list({ uuid = session.uuid, writable = true })[1]
  if not writable or session.queued or session.status == "needs_input" or session.busy and not session.steerable then
    naive.notify("Session cannot accept a reply · use gd to open it")
    return false
  end
  return true
end

function M.reply(target, compose)
  local session = resolve(target)
  if not session then
    return changed()
  end
  if not accepts(session) then
    return
  end
  local answer, cleanup = compose(session)
  if not answer or not answer:find("%S") then
    return
  end
  local function send()
    local current, coordinator = resolve(target)
    if not current or current.id ~= session.id then
      cleanup()
      return changed()
    end
    if not accepts(current) then
      cleanup()
      return
    end
    if not current.busy and not naive.sessions.turns(current.id, { last = 0 }) then
      cleanup()
      return naive.notify("History unavailable · reply not sent")
    end
    local submit = current.busy and naive.sessions.steer or naive.sessions.follow_up
    local prompt = "Reply to this epic item:\n> " .. target.text:gsub("\n", "\n> ") .. "\n\n" .. answer
    submit(current.id, prompt, { origin = { kind = "epic.reply", data = target.epic } })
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
  if session.busy or naive.sessions.turns(session.id, { last = 0 }) then
    return send()
  end
  naive.sessions.load(session.id, send)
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
    path = ui.select(choices, { prompt = "Review evidence", action = "open" })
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
  links.open(path)
end

return M
