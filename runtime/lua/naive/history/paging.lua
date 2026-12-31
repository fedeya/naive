local ensure = require("naive.history.maps").ensure
local materialize = require("naive.history.turns")

local function publish(state, order, changes)
  if changes and state.page_total == state.total and state.order and #order == #state.order then
    local updated, stable = {}, true
    for _, t in ipairs(changes) do
      local old = state.at[t.index]
      if not old or old.run ~= t.run or #old.rows ~= #t.rows then
        stable = false
        break
      end
      for n, row in ipairs(t.rows) do
        local i = state.index[row.id]
        local row_owner = t.owners and t.owners[row.id] or t
        if
          not i
          or old.rows[n].id ~= row.id
          or state.rows[i].parent ~= row.parent
          or not state.owner[row.id]
          or state.owner[row.id].run ~= row_owner.run
        then
          stable = false
          break
        end
        if state.rows[i] ~= row then
          updated[#updated + 1] = row
        end
      end
    end
    if stable then
      if #updated > 0 then
        assert(state.buffer:patch(state.buffer.revision, { updated = updated }))
      end
      for _, t in ipairs(changes) do
        for _, row in ipairs(t.rows) do
          state.rows[state.index[row.id]], state.owner[row.id] = row, t.owners and t.owners[row.id] or t
        end
      end
      state.order = order
      return
    end
  end
  local rows, index, owner, parents = {}, {}, {}, {}
  local updated, removed, inserted, moved = {}, {}, {}, {}
  local pages, next_index = {}, 1
  local function defer(last)
    if next_index > last then
      return
    end
    local id = ("pages/%d/%d"):format(next_index, last)
    local page = state.rows[state.index[id]]
      or { id = id, first = next_index, last = last, deferred = last - next_index + 1 }
    pages[#pages + 1] = page
    rows[#rows + 1] = page
    index[id] = #rows
    if not state.index[id] then
      inserted[#inserted + 1] = { index = #rows, item = page }
    end
  end
  for _, t in ipairs(order) do
    if t.index then
      defer(t.index - 1)
      next_index = t.index + 1
    end
    for _, row in ipairs(t.rows) do
      local id = row.id
      rows[#rows + 1] = row
      index[id], owner[id] = #rows, t.owners and t.owners[id] or t
      if row.parent then
        parents[row.parent] = true
      end
      local old = state.index[id]
      if not old then
        inserted[#inserted + 1] = { index = #rows, item = row }
      elseif state.rows[old] ~= row then
        updated[#updated + 1] = row
      end
    end
  end
  defer(state.total)
  state.pages, state.page_total = pages, state.total
  local retained = {}
  for _, row in ipairs(state.rows) do
    if not index[row.id] then
      removed[#removed + 1] = row.id
    else
      retained[#retained + 1] = row.id
    end
  end
  local i = 0
  for _, row in ipairs(rows) do
    if state.index[row.id] then
      i = i + 1
      if retained[i] ~= row.id then
        local j = i + 1
        while retained[j] ~= row.id do
          j = j + 1
        end
        table.insert(retained, i, table.remove(retained, j))
        moved[#moved + 1] = { id = row.id, index = i }
      end
    end
  end
  local ops = {}
  for k, v in pairs { updated = updated, removed = removed, inserted = inserted, moved = moved } do
    if #v > 0 then
      ops[k] = v
    end
  end
  if next(ops) then
    assert(state.buffer:patch(state.buffer.revision, ops))
  end
  state.rows, state.owner, state.order, state.index, state.parents = rows, owner, order, index, parents
end

local function load(state, id, backward, count, offset)
  local page = state.rows[state.index[id]]
  assert(page and page.deferred, "stale page")
  local first = backward and page.last - count + 1 or page.first + (offset or 0)
  assert(first >= page.first and count > 0 and first + count - 1 <= page.last, "invalid page range")
  local snapshot = setmetatable({ searching = true }, { __index = state })
  local order = { table.unpack(state.order) }
  local cache = {}
  local function accept(t)
    state.at[t.index], state.turns[t.run], state.offsets[t.run] = t, t, t.offsets
    order[#order + 1] = t
  end
  for index = first, first + count - 1 do
    if not state.at[index] then
      materialize(snapshot, index, false, false, accept, cache)
    end
  end
  table.sort(order, function(a, b)
    return a.index < b.index
  end)
  publish(state, order)
  state.expanded = true
end

local function pages(state, key, from, backward, selection)
  if #state.order == state.total then
    return
  end
  local turn = state.owner[from.item]
  if not turn or not turn.index then
    return
  end
  local start, step = turn.index, backward and -1 or 1
  local offset = 0
  local snapshot = setmetatable({ jobs = {}, searching = true }, { __index = state })
  return function()
    if offset > state.total then
      return
    end
    local n = start + step * offset
    offset = offset + 1
    local index = (n - 1) % state.total + 1
    local t = state.at[index] or materialize(snapshot, index, false, false)
    local rows = t.rows
    local first, last = index, index
    if t.group then
      first, last = t.group.first, t.group.last
      rows = t.group.head.rows
      offset = offset + (backward and index - first or last - index)
    end
    return rows,
      n < 1 or n > state.total,
      function(doc)
        ensure(state, doc, selection and math.min(start, first) or first, selection and math.max(start, last) or last)
        state.targets[key] = index
      end
  end
end

return { publish = publish, load = load, search = pages }
