local ui = require("naive.ui")
local conversation = require("naive.conversation")
local M = {}
M.keys = { right = "<C-v>", below = "<C-s>" }
local pair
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

local function describe(item)
  local agent = type(item.data) == "table" and item.data.agent
  if type(agent) ~= "table" or type(agent.title) ~= "string" and type(agent.id) ~= "string" then return end
  if agent.id and (type(agent.id) ~= "string" or type(agent.provider) ~= "string") then return end
  return {
    key = agent.id and (agent.provider .. ":" .. agent.id) or item.id,
    id = agent.id, provider = agent.provider, spawn = agent.spawn,
    title = type(agent.title) == "string" and clean(agent.title) or nil, status = agent.status or item.status,
  }
end

local function agent_key(child)
  local key = child.links[link]
  return key == "spawn" and "spawn:" .. child.id or key
end

function M.list(parent)
  local result, seen = {}, {}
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
      local entry = describe(item)
      if entry then append(entry) end
    end
  end
  for _, child in ipairs(naive.sessions.list()) do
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

local function open(parent, entry, direction)
  if naive.windows.session() ~= parent then return end
  if not entry.id and not entry.session then
    return naive.notify("This agent did not provide a resumable conversation")
  end
  local split = direction and { parent = parent, key = entry.key, direction = direction }
  if not entry.id then
    pair = split
    return naive.sessions.focus(entry.session)
  end
  -- A row can outlive a picker refresh. Resolve the provider thread at open time.
  for _, child in ipairs(naive.sessions.list()) do
    if child.conversation_provider == entry.provider and child.native_id == entry.id then
      if child.parent ~= parent or child.provider ~= entry.provider then
        return naive.notify("Conversation already belongs to a different session or agent")
      end
      pair = split
      return naive.sessions.focus(child.id, { follow = not child.busy and not child.queued })
    end
  end
  pair = split
  naive.sessions.create({
    parent = parent, backend = entry.provider, native_id = entry.id,
    title = naive.str.truncate(entry.title or entry.id, 64), links = { [link] = entry.key },
  })
end

function M.enter(direction)
  local win = naive.windows.current()
  if not win or not win.anchor_turn or not win.anchor_item or win.anchor_item == 0 then return end
  local parent = naive.windows.session()
  if parent == 0 then return end
  local turns = naive.sessions.turns(parent, { through = win.anchor_turn, last = 1 })
  local item = turns and turns[1] and turns[1].items[win.anchor_item]
  local entry = item and describe(item)
  if entry and entry.id and not entry.spawn then
    for _, candidate in ipairs(M.list(parent)) do
      if candidate.key == entry.key then entry = candidate break end
    end
  end
  if entry and (entry.spawn or not entry.id and not direction) then
    open(parent, entry, direction)
    return true
  end
end

function M.pick()
  local parent = naive.windows.session()
  if parent == 0 then return naive.notify("Open a session first") end
  local items = M.list(parent)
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
    picker:load(M.list(parent))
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
    local status = labels[child.status]
    local badge = "Subagent" .. (width >= 38 and " · " .. status or "")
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
      span.on_click = function() naive.sessions.focus(target.id) end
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

-- Only the focused side owns the composer. Both sides keep their own
-- transcript positions and background runs when focus moves.
local function sides(sessions, active)
  if not pair then return end
  local parent, child
  for _, s in ipairs(sessions) do
    if s.id == pair.parent then parent = s end
    if s.parent == pair.parent and agent_key(s) == pair.key then child = s end
  end
  if child and parent and (active == parent.id or active == child.id) then return parent, child end
end

function M.layout(ctx, content)
  local parent, child = sides(ctx.sessions, ctx.active)
  if not parent then return content end
  local right = pair.direction == "right"
  if (right and ctx.width < 72) or (not right and ctx.height < 16) then return content end
  local other = parent.active and child or parent
  local preview = ui.windows {
    key = "companion", title = conversation.title(other), resource = other.conversation,
    render = function(win)
      local header = M.header(ctx, win, other)
      return header and ui.column { header, win:view() } or win:view()
    end,
  }
  local first, second = content, preview
  if child.active then first, second = preview, content end
  if right then first.width = 0.5 else first.height = 0.5 end
  return right and ui.row { first, second } or ui.column { first, second }
end

function M.close()
  local parent, child = sides(naive.sessions.list(), naive.windows.session())
  if not parent then return naive.windows.close() end
  pair = nil
  naive.sessions.focus(parent.active and child.id or parent.id)
end

return M
