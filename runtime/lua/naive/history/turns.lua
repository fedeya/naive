local projection = require("naive.history.project")
local render = require("naive.history.render")
local project = projection.render
local turn_spec = projection.turn_spec
local diagnostic = render.diagnostic
local lines = render.lines

local function copy_turn(t)
  local copy = {}
  for k, v in pairs(t) do
    copy[k] = v
  end
  return copy
end

local function read_turn(state, index, changed, resized)
  local api = naive.transcript
  local entry = naive.sessions.turns(state.session, {
    output = true,
    offsets = state.offsets,
    last = 1,
    through = index,
  })[1]
  local dirty = type(entry) == "table"
  local run = dirty and entry.run or entry
  local old = state.turns[run]
  local t = dirty and entry or old
  local sizes = old and old.offsets
  if dirty then
    local cache = { prompt = t.prompt, count = #t.items, active = t.active, revision = t.revision }
    sizes = { t.structure, cache }
    for n, item in ipairs(t.items) do
      item.index = n
      local before = old and old.items[n]
      local size = item.offset + #item.text
      local chunks = item.offset > 0 and before.chunks or {}
      local count = item.offset > 0 and before.count or 0
      if #item.text > 0 then
        count = count + 1
        chunks[count] = item.text
      end
      item.count = count
      item.bytes, item.chunks, item.text = size, chunks, nil
      sizes[item.id] = size
      cache[2 * n - 1], cache[2 * n] = item.revision, item.id
    end
    t.offsets = sizes
  end
  local reflow = not dirty and resized and (t.sensitive or state.columns < (t.minwidth or 0))
  if dirty or t.pending or changed or reflow or old.index ~= index then
    if not dirty then
      t = copy_turn(old)
    end
    t.index = index
    t.identity = not dirty and old.identity or {}
  end
  return t
end

local function fallback_turn(state, t, warning)
  t.rows, t.jobs, t.pending, t.minwidth, t.owners, t.group = warning and { warning } or {}, {}, nil, 0, nil, nil
  t.sensitive = t.prompt_item.data ~= nil
  if not pcall(project, state, { t }, true) then
    t.rows, t.jobs, t.pending, t.sources, t.owned_rows, t.owners = warning and { warning } or {}, {}, nil, {}, {}, nil
    local function fallback(id, body)
      local row = { id = t.run .. "/raw/" .. id, lines = {} }
      for i, line in ipairs(lines(body)) do
        row.lines[i] = { id = tostring(i), spans = line }
      end
      t.rows[#t.rows + 1] = row
      t.owned_rows[#t.owned_rows + 1] = row
    end
    fallback("prompt", "› " .. t.prompt)
    for i, item in ipairs(t.items) do
      if item.kind ~= "message" then
        fallback(i .. "/title", item.title)
      end
      fallback(i, table.concat(item.chunks))
    end
  end
  t.height = 0
  for _, row in ipairs(t.rows) do
    if not row.parent then
      t.height = t.height + (row.line_count or 1)
    end
  end
end

local function render_group(state, members, group_key, group_prefix, join_error)
  local dirty = join_error ~= nil
  for _, member in ipairs(members) do
    local old = state.turns[member.run]
    if old ~= member or not member.group or member.group.key ~= group_key or member.group.prefix ~= group_prefix then
      dirty = true
      break
    end
  end
  if not dirty then
    return members
  end
  local fresh = {}
  local sensitive = state.render ~= naive.transcript.views.full
  for i, member in ipairs(members) do
    local old = state.turns[member.run]
    local t = old == member and copy_turn(old) or member
    t.rows, t.jobs, t.pending, t.minwidth, t.owners, t.owned_rows, t.sources = {}, {}, nil, 0, nil, {}, {}
    t.sensitive = sensitive or t.prompt_item.data ~= nil
    t.height = 0
    fresh[i] = t
  end
  local head = fresh[1]
  local group = { first = head.index, last = fresh[#fresh].index, head = head, prefix = group_prefix, key = group_key }
  for _, member in ipairs(fresh) do
    member.group = group
  end
  local ok, err
  if join_error then
    ok, err = false, join_error
  else
    ok, err = pcall(project, state, fresh, false, group_prefix)
  end
  if not ok then
    local warning = { id = head.run .. "/warning", lines = { diagnostic(err) } }
    for i, member in ipairs(fresh) do
      fallback_turn(state, member, i == 1 and warning or nil)
    end
    return fresh
  end
  for _, row in ipairs(head.rows) do
    if not row.parent then
      head.height = head.height + (row.line_count or 1)
    end
  end
  return fresh
end

local function materialize(state, index, changed, resized, accept, cache)
  if not accept and state.scanned and state.scanned[index] then
    return state.scanned[index]
  end
  local function read(n)
    if cache and cache[n] then
      return cache[n]
    end
    local t = read_turn(state, n, changed, resized)
    if cache then
      cache[n] = t
    end
    return t
  end
  local t = read(index)
  if type(state.render) ~= "table" then
    local rendered = render_group(state, { t }, tostring(t.run), t.run .. "/")[1]
    if accept then
      accept(rendered)
    end
    return rendered
  end
  local join = state.render.join
  if type(join) ~= "function" then
    local rendered = render_group(state, { t }, tostring(t.run), t.run .. "/", "Expected a transcript join function")[1]
    if accept then
      accept(rendered)
    end
    return rendered
  end
  local order = { [index] = t }
  local first, last, join_error = index, index, nil
  for _, step in ipairs { -1, 1 } do
    for n = index + step, step < 0 and 1 or state.total, step do
      local neighbor = read(n)
      local prev = step < 0 and neighbor or order[n - 1]
      local next_t = step < 0 and order[n + 1] or neighbor
      local ok, joined = pcall(state.draw, join, turn_spec(state, prev), turn_spec(state, next_t))
      if not ok then
        join_error = joined
        break
      end
      if not joined then
        break
      end
      order[n] = neighbor
      if step < 0 then
        first = n
      else
        last = n
      end
    end
    if join_error then
      break
    end
  end
  local members, runs, prefix = {}, {}, nil
  for n = first, last do
    local member = order[n]
    members[#members + 1] = member
    runs[#runs + 1] = member.run
    local old = state.turns[member.run]
    if not prefix and old and old.group and old.group.prefix == member.run .. "/" then
      prefix = old.group.prefix
    end
  end
  prefix = prefix or members[1].run .. "/"
  local group_key = table.concat(runs, ",")
  local rendered = render_group(state, members, group_key, prefix, join_error)
  local scanned = {}
  for i, member in ipairs(rendered) do
    local n = first + i - 1
    scanned[n] = member
    if accept then
      accept(member)
    end
  end
  if not accept then
    state.scanned = scanned
  end
  return scanned[index]
end

return materialize
