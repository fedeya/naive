local ui = require("naive.ui")
local conversation = require("naive.conversation")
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
    -- A Naive session rather than a conversation of the provider.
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
      -- Skip deleted sessions and those that only received a message.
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

-- Existing splits in this tab take priority when navigating up.
local function display(session, direction, origin)
  local windows = naive.windows
  local win = origin and windows.get(origin) or windows.current()
  if direction == "tab" then
    windows.open(session.conversation, { tab = true })
  elseif direction then
    local existing = win and windows.find { group = win.group, resource = session.conversation }
    if existing then return windows.focus(existing.id) end
    windows.open(session.conversation, {
      split = direction, collapse_below = direction == "right" and 72 or 0,
    })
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
  if parent then return naive.windows.focus(parent.id) end
  display(session, nil, origin)
end

local function show(child, direction, follow)
  display(child, direction)
  if follow then
    naive.defer(0, function()
      if naive.windows.session() == child.id then naive.sessions.focus(child.id, { follow = true }) end
    end)
  end
end

local function open(parent, entry, direction)
  if naive.windows.session() ~= parent then return end
  if entry.missing then return naive.notify("Conversation no longer exists") end
  if not entry.id and not entry.session then
    return naive.notify("This agent did not provide a resumable conversation")
  end
  -- A picker row can outlive a refresh. Resolve the thread again at open time.
  for _, child in ipairs(naive.sessions.list()) do
    if not entry.id and child.id == entry.session then return show(child, direction) end
    if entry.id and child.conversation_provider == entry.provider and child.native_id == entry.id then
      if child.parent ~= parent or child.provider ~= entry.provider then
        return naive.notify("Conversation already belongs to a different session or agent")
      end
      return show(child, direction, not child.busy and not child.queued)
    end
  end
  if not entry.id then return naive.notify("Conversation no longer exists") end
  local current = naive.windows.current()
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

-- A report or message names the sessions it came from.
local function enter_prompt(parent, text, direction)
  local item = naive.transcript.prompt_item(text)
  local agents = item and type(item.data) == "table" and item.data.agents
  if type(agents) ~= "table" or #agents == 0 then return end
  if #agents == 1 then
    open(parent, describe({ data = { agent = agents[1] } }), direction)
    return true
  end
  local wanted = {}
  for _, agent in ipairs(agents) do wanted[agent.session] = true end
  M.pick(function(session) return wanted[session.uuid] end)
  return true
end

function M.enter(direction)
  local win = naive.windows.current()
  if not win or not win.anchor_turn or not win.anchor_item then return end
  local parent = naive.windows.session()
  if parent == 0 then return end
  local turns = naive.sessions.turns(parent, { through = win.anchor_turn, last = 1 })
  local turn = turns and turns[1]
  local item = turn and turn.items[win.anchor_item]
  local prompt = turn and win.anchor_item == 0 and turn.prompt or item and item.kind == "prompt" and item.text
  if prompt then return enter_prompt(parent, prompt, direction) end
  local entry = item and describe(item)
  if entry and entry.id and not entry.spawn then
    for _, candidate in ipairs(M.list(parent)) do
      if candidate.key == entry.key then entry = candidate break end
    end
  end
  if entry and (entry.spawn or entry.session or not entry.id and not direction) then
    open(parent, entry, direction)
    return true
  end
end

---@param only? fun(session: Naive.Session): boolean? Leave out the other sessions.
function M.pick(only)
  local parent = naive.windows.session()
  if parent == 0 then return naive.notify("Open a session first") end
  local function list()
    local items = M.list(parent)
    if type(only) ~= "function" then return items end
    local wanted, result = {}, {}
    for _, session in ipairs(naive.sessions.list()) do wanted[session.id] = only(session) end
    for _, item in ipairs(items) do
      if item.session and wanted[item.session] then result[#result + 1] = item end
    end
    return result
  end
  local items = list()
  if #items == 0 then return naive.notify("No subagents in this conversation") end
  local actions = {}
  local function split(key, desc, direction)
    if key then
      actions[#actions + 1] = {
        key = key, desc = desc, run = function(entry) open(parent, entry, direction) end,
      }
    end
  end
  split(M.keys.right, "right", "right")
  split(M.keys.below, "below", "down")
  split(M.keys.tab, "tab", "tab")
  local picker = require("naive.ui.picker").open(items, {
    prompt = "Subagents", action = "open", actions = actions, placeholder = "Search by task…",
    max_width = 64, max_height = 12,
    search_detail = true, empty = "No matching subagents.",
    format_item = function(entry)
      local status = entry.status
      local icon = status == "running" and "working" or status == "completed" and "done"
        or status == "failed" and "error" or status
      local detail = labels[status] or status
      if not entry.id and not entry.session then detail = detail .. " · summary only" end
      return entry.title or entry.id, detail, conversation.icons[icon]
    end,
  }, function(entry) if entry then open(parent, entry) end end)
  local function revision()
    local parts = { tostring(naive.sessions.revision(parent)) }
    for _, s in ipairs(naive.sessions.list()) do
      if s.parent == parent then parts[#parts + 1] = s.id .. ":" .. s.status end
    end
    return table.concat(parts, "/")
  end
  local last = revision()
  local function refresh()
    if not naive.ui.is_open(picker.float) then return end
    if naive.windows.session() ~= parent then return naive.ui.close() end
    local next_revision = revision()
    if next_revision == last then return naive.defer(500, refresh) end
    last = next_revision
    local selected = picker:current()
    picker:load(list())
    if selected then
      for i, match in ipairs(picker.matches) do
        if match.item.key == selected.key then picker:select(i) break end
      end
    end
    naive.defer(500, refresh)
  end
  naive.defer(500, refresh)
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
  end, { key = "ancestry-" .. win.id, height = 1 })
end

return M
