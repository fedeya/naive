local ui = require("naive.ui")
local conversation = require("naive.conversation")
local reports = require("naive.reports")
local M = {}
M.keys = { right = "<C-v>", below = "<C-s>", tab = "<C-t>" }
local link = "naive:subagent"

local labels = {
  working = "Running", running = "Running", preparing = "Starting", sending = "Sending",
  needs_input = "Waiting", done = "Completed", completed = "Completed", failed = "Failed",
  error = "Failed", interrupted = "Interrupted", saved = "Saved", loading = "Loading", new = "New",
}
local busy = { working = true, running = true, sending = true, needs_input = true, preparing = true }
local function clean(text)
  return (text:gsub("%s+", " "):gsub("^ ", ""))
end

local function agent_key(child)
  local key = child.links[link]
  return key == "spawn" and "spawn:" .. child.id or key
end

---@param item Naive.TranscriptItem
---@param sessions? fun(): Naive.Session[]
local function describe(item, sessions)
  local agent = type(item.data) == "table" and item.data.agent
  if type(agent) ~= "table" then return end
  if type(agent.session) == "string" then
    local entry = { key = "session:" .. agent.session, spawn = agent.spawn, missing = true,
      title = type(agent.title) == "string" and clean(agent.title) or nil, status = item.status }
    for _, child in ipairs((sessions or naive.sessions.list)()) do
      if child.uuid == agent.session then
        entry.key, entry.session, entry.missing = agent_key(child) or entry.key, child.id, nil
        entry.title, entry.status = clean(conversation.title(child)), child.status
      end
    end
    return entry
  end
  if type(agent.title) ~= "string" and type(agent.id) ~= "string" then return end
  if agent.id and (type(agent.id) ~= "string" or type(agent.provider) ~= "string") then return end
  return {
    key = agent.id and (agent.provider .. ":" .. agent.id) or item.id,
    id = agent.id, provider = agent.provider, spawn = agent.spawn,
    title = type(agent.title) == "string" and clean(agent.title) or nil, status = agent.status or item.status,
  }
end

function M.list(parent)
  local result, seen, all = {}, {}, nil
  local function sessions()
    all = all or naive.sessions.list()
    return all
  end
  local function append(entry)
    local previous = seen[entry.key]
    if previous then
      previous.status = entry.status
      previous.title = previous.title or entry.title
      previous.session = entry.session
    elseif entry.spawn or not entry.id then
      seen[entry.key] = entry
      result[#result + 1] = entry
      entry.index = #result
    end
  end
  for _, turn in ipairs(naive.sessions.turns(parent) or {}) do
    for _, item in ipairs(turn.items) do
      local entry = describe(item, sessions)
      if entry and not entry.missing and (entry.spawn or not entry.session) then append(entry) end
    end
  end
  for _, child in ipairs(sessions()) do
    if child.parent == parent and child.links[link] then
      local key = agent_key(child)
      if not seen[key] or busy[child.status] or child.finished then
        append({ key = key, title = conversation.title(child), status = child.status,
          session = child.id, spawn = true,
          id = child.native_id and key == child.conversation_provider .. ":" .. child.native_id and child.native_id or nil,
          provider = child.conversation_provider })
      end
    end
  end
  table.sort(result, function(a, b)
    if busy[a.status] ~= busy[b.status] then return busy[a.status] end
    return a.index < b.index
  end)
  return result
end

local function display(session, direction, origin)
  local windows = naive.windows
  local win = origin and windows.get(origin) or windows.current()
  naive.locations.mark()
  if direction == "tab" then
    windows.open(session.conversation, { tab = true })
  elseif direction then
    local existing = win and windows.find { visible = true, resource = session.conversation }
    if existing then return windows.focus(existing.id) end
    windows.open(session.conversation, { split = direction })
  elseif win then
    windows.set_resource(win.id, session.conversation)
  else
    naive.sessions.focus(session.id)
  end
end

function M.focus(session, origin)
  local win = origin and naive.windows.get(origin) or naive.windows.current()
  local parent = win and naive.windows.find { group = win.group, resource = session.conversation }
  parent = parent or naive.windows.find { resource = session.conversation }
  if parent then
    naive.locations.mark()
    return naive.windows.focus(parent.id)
  end
  display(session, nil, origin)
end

local function show(child, direction, follow, origin)
  display(child, direction, origin)
  if follow then
    naive.defer(0, function()
      if naive.windows.session() == child.id then naive.sessions.focus(child.id, { follow = true }) end
    end)
  end
end

---@param origin? integer Window that shows the parent. Defaults to the focused one.
local function open(parent, entry, direction, origin)
  if not origin and naive.windows.session() ~= parent then return end
  if entry.missing then return naive.notify("Conversation no longer exists") end
  if not entry.id and not entry.session then
    return naive.notify("This agent did not provide a resumable conversation")
  end
  for _, child in ipairs(naive.sessions.list()) do
    if not entry.id and child.id == entry.session then return show(child, direction, nil, origin) end
    if entry.id and child.conversation_provider == entry.provider and child.native_id == entry.id then
      if child.parent ~= parent or child.provider ~= entry.provider then
        return naive.notify("Conversation already belongs to a different session or agent")
      end
      return show(child, direction, not child.busy and not child.queued, origin)
    end
  end
  if not entry.id then return naive.notify("Conversation no longer exists") end
  local current = origin and naive.windows.get(origin) or naive.windows.current()
  naive.sessions.create({
    parent = parent, backend = entry.provider, native_id = entry.id, background = current ~= nil,
    title = naive.str.truncate(entry.title or entry.id, 64), links = { [link] = entry.key },
  })
  if current then
    naive.defer(0, function()
      local win = naive.windows.current()
      if naive.windows.session() ~= parent or not win or win.id ~= current.id then return end
      for _, child in ipairs(naive.sessions.list()) do
        if child.parent == parent and agent_key(child) == entry.key then return show(child, direction) end
      end
    end)
  end
end

---The row of a conversation that an action refers to.
---@class Naive.SubagentTarget
---@field window? integer Window that shows it.
---@field session integer
---@field turn? integer One-based index of its turn.
---@field item? integer One-based index in the turn, or zero for the prompt.
---@field key? string Key of a block that a plugin added.

---Open the subagent of a row. Without a target, use the row that has the cursor
---in the focused window.
---@param direction? Naive.Split|"tab"
---@param target? Naive.SubagentTarget
---@return boolean? opened
function M.enter(direction, target)
  if not target then
    local win = naive.windows.current()
    if not win then return end
    target = { session = naive.windows.session(), turn = win.anchor_turn, item = win.anchor_item, key = win.anchor_key }
  end
  local parent = target.session
  if parent == 0 or not target.turn or not target.item then return end
  local turns = naive.sessions.turns(parent, { through = target.turn, last = 1 })
  local turn = turns and turns[1]
  local item = turn and (target.item == 0 and turn.prompt_item or turn.items[target.item])
  local agent = item and reports.agent(item, target.key)
  local entry = agent and describe({ data = { agent = agent } }) or item and describe(item)
  if entry and entry.id and not entry.spawn then
    for _, candidate in ipairs(M.list(parent)) do
      if candidate.key == entry.key then entry = candidate break end
    end
  end
  if entry and (entry.spawn or entry.session or not entry.id and not direction) then
    open(parent, entry, direction, target.window)
    return true
  end
end

function M.pick()
  local parent = naive.windows.session()
  if parent == 0 then return naive.notify("Open a session first") end
  local items = M.list(parent)
  if #items == 0 then return naive.notify("No subagents in this conversation") end
  local scope = naive.scope()
  local actions = {}
  local function split(key, desc, direction)
    if key then
      actions[#actions + 1] = {
        key = key, desc = desc, run = function(entry) scope:close() open(parent, entry, direction) end,
      }
    end
  end
  split(M.keys.right, "right", "right")
  split(M.keys.below, "below", "down")
  split(M.keys.tab, "tab", "tab")
  local picker = require("naive.ui.picker").open(items, {
    preset = "dropdown", prompt = "Subagents", action = "open", actions = actions, placeholder = "Search by task…",
    search_detail = true, empty = "No matching subagents.",
    format_item = function(entry)
      local status = entry.status
      local icon = status == "running" and "working" or status == "completed" and "done"
        or status == "failed" and "error" or status
      local detail = labels[status] or status
      if not entry.id and not entry.session then detail = detail .. " · summary only" end
      return entry.title or entry.id, detail, conversation.icons[icon]
    end,
  }, function(entry)
    scope:close()
    if entry then open(parent, entry) end
  end)
  local revision = naive.sessions.revision(parent)
  local function refresh(event)
    if scope.closed then return end
    if not ui.is_open(picker.float) then return scope:close() end
    if naive.windows.session() ~= parent then
      scope:close()
      return ui.close()
    end
    local session = event and event.session
    if session and session.id ~= parent and session.parent ~= parent then return end
    local current = naive.sessions.revision(parent)
    if not event and current == revision then return end
    revision = current
    local selected = picker:current()
    picker:load(M.list(parent))
    if selected then
      for i, match in ipairs(picker.matches) do
        if match.item.key == selected.key then picker:select(i) break end
      end
    end
  end
  local request = ui.loader(function() refresh() end)
  picker.float.render = function(ctx)
    if naive.sessions.revision(parent) ~= revision then request(parent) end
    return picker:render(ctx)
  end
  local events = naive.sessions.events
  for _, stream in ipairs { events.created, events.started, events.finished, events.synced, events.request, events.deleted } do
    scope:on(stream, refresh)
  end
  scope:watch(naive.workspace.active_session, function() refresh() end)
end

function M.header(ctx, win, child)
  child = child or ctx.session
  if not child.parent or not child.links[link] then return end
  local parents, by_id = {}, {}
  for _, s in ipairs(ctx.sessions) do by_id[s.id] = s end
  local parent = by_id[child.parent]
  while parent and #parents < #ctx.sessions do
    table.insert(parents, 1, parent)
    parent = by_id[parent.parent]
  end
  return ui.text(function(width)
    local badge = "Subagent"
    local room = math.max(0, width - naive.str.width(badge) - 4)
    local name = naive.str.truncate(clean(conversation.title(child)), math.max(0, room * 2 // 3))
    local left = room - naive.str.width(name)
    local line = { background = "panel" }
    for i = #parents, 1, -1 do
      if left < 6 then break end
      local target = parents[i]
      local count = math.min(i, left // 6)
      local label = naive.str.truncate(clean(conversation.title(target)), left // count - 3)
      local span = ui.span(label, "muted")
      span.on_click = function() M.focus(target, win.id) end
      table.insert(line, 1, ui.span(" › ", "muted"))
      table.insert(line, 1, span)
      left = left - naive.str.width(label) - 3
    end
    table.insert(line, 1, ui.span(" "))
    line[#line + 1] = ui.span(name, "text", true)
    line[#line + 1] = ui.span(string.rep(" ", left + 2) .. badge, "info", true)
    return { line }
  end, { key = "ancestry-" .. win.id, height = 1, dim_with = win:key("naive.history") })
end

return M
