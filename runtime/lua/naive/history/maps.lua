local materialize = require("naive.history.turns")

local function ensure(state, doc, a, b)
  local first, last = math.min(a, b), math.max(a, b)
  for _, page in ipairs(state.pages) do
    local start = math.max(page.first, first)
    local finish = math.min(page.last, last)
    if start <= finish then
      doc:load(page.id, start - page.first, finish - start + 1)
    end
  end
end

local function visible(ctx, turn, last, state)
  local list = turn.owned_rows or turn.rows
  for i = last and #list or 1, last and 1 or #list, last and -1 or 1 do
    local a, b = ctx.document:item_bounds(list[i].id)
    if a then
      return last and b or a
    end
  end
  for i = last and #list or 1, last and 1 or #list, last and -1 or 1 do
    local parent = list[i].parent
    while parent do
      local a, b = ctx.document:item_bounds(parent)
      if a then
        return last and b or a
      end
      local at = state and state.index[parent]
      local row = at and state.rows[at]
      parent = row and row.parent
    end
  end
end

local function seek(state, ctx, index)
  if index < 1 or index > state.total then
    return ctx:no_target()
  end
  ensure(state, ctx.document, index, index)
  local t = state.at[index]
  if t then
    local first = visible(ctx, t, false, state)
    if first then
      if ctx.mode == "n" and (not ctx.cursor or first.item ~= ctx.cursor.item or first.line ~= ctx.cursor.line) then
        naive.locations.mark(naive.locations.current { ctx = ctx })
      end
      state.targets[ctx.key] = index
      ctx.reader:move(first)
      return ctx:handled()
    end
  end
  return ctx:no_target()
end

local function maps(state)
  local function map(mode, key, fn, target, desc)
    naive.keymap.set(mode, key, fn, { buffer = state.buffer, target = target, desc = desc })
  end
  for _, key in ipairs { "i", "a", "I", "A" } do
    map("n", key, naive.sessions.edit)
  end
  map("n", "<CR>", function(ctx)
    if not ctx.cursor then
      return
    end
    if ctx.cursor.item == "status" and state.retry then
      naive.sessions.focus(state.session)
      return ctx:handled()
    end
    local id = ctx.cursor.item
    local current = state.rows[state.index[id]]
    if not ctx.column and current and current.media_actions and current.media_actions[ctx.document:link()] then
      if ctx.reader:open_link() then
        return ctx:handled()
      end
    end
    local turn = state.owner[id]
    local source = turn and turn.sources and turn.sources[id]
    local target = { window = ctx.window and ctx.window.id, session = state.session }
    if source then
      target.turn, target.item, target.key = turn.index, source.item, source.key
    end
    if require("naive.subagents").enter(nil, target) then
      return
    end
    if state.parents[id] then
      ctx.reader:fold(id, not ctx.reader:folded(id))
    end
  end, "item")
  map("n", "gg", function(ctx)
    if ctx.count_given then
      return ctx:no_target()
    end
    return seek(state, ctx, 1)
  end)
  map("n", "G", function(ctx)
    if not ctx.count_given then
      if not ctx.reader:follow() then
        naive.locations.mark(naive.locations.current { ctx = ctx })
      end
      ctx.reader:follow(true)
      return ctx:handled()
    end
    return ctx:no_target()
  end)
  for key, step in pairs { ["[i"] = -1, ["]i"] = 1 } do
    map("n", key, function(ctx)
      local i = ctx.cursor and state.index[ctx.cursor.item]
      if not i then
        return ctx:no_target()
      end
      local count = ctx.count
      local turn = state.owner[ctx.cursor.item]
      if not turn or not turn.index then
        return ctx:no_target()
      end
      local snapshot = setmetatable({ jobs = {}, searching = true }, { __index = state })
      local n = turn.group and (step > 0 and turn.group.first or turn.group.last) or turn.index
      while n >= 1 and n <= state.total do
        local t = state.at[n] or materialize(snapshot, n, false, false)
        local head = t.group and t.group.head or t
        local rows = head.rows
        local start, stop = 1, #rows
        if step < 0 then
          start, stop = stop, start
        end
        for j = start, stop, step do
          local row = rows[j]
          local at = state.index[row.id]
          if row.foldable and (not at or (at - i) * step > 0) then
            local p = ctx.document:item_bounds(row.id)
            if p or not at and not row.parent then
              count = count - 1
              if count == 0 then
                if ctx.mode == "n" then
                  naive.locations.mark(naive.locations.current { ctx = ctx })
                end
                local row_owner = head.owners and head.owners[row.id] or t
                state.targets[ctx.key] = row_owner.index
                if p then
                  return ctx:motion(p, "line", "inclusive")
                end
                ctx.reader:jump(row.id)
                return ctx:handled()
              end
            end
          end
        end
        n = (t.group and (step > 0 and t.group.last or t.group.first) or n) + step
      end
      return ctx:no_target()
    end)
  end
  for key, step in pairs { ["{"] = -1, ["}"] = 1, ["[t"] = -1, ["]t"] = 1 } do
    map({ "n", "x", "o" }, key, function(ctx)
      local i = ctx.cursor and state.index[ctx.cursor.item]
      if not i then
        return ctx:no_target()
      end
      local left = ctx.count
      local turn = state.owner[ctx.cursor.item]
      if
        turn
        and turn.index
        and not (turn.group and turn.group.first < turn.group.last)
        and #key > 1
        and ctx.mode == "n"
      then
        return seek(state, ctx, turn.index + step * left)
      end
      while state.rows[i + step] do
        local page = state.rows[i + step]
        if page.deferred then
          local previous = state.rows[i].id
          ctx.document:load(page.id, step > 0 and 0 or page.deferred - 1)
          i = state.index[previous]
        else
          i = i + step
          local id = state.rows[i].id
          local p = ctx.document:item_bounds(id)
          if p and (#key == 1 or turn ~= state.owner[id]) then
            turn = state.owner[id]
            left = left - 1
            if left == 0 then
              return ctx:motion(p, "line", "inclusive")
            end
          end
        end
      end
      if key == "}" and ctx.mode == "n" and left == ctx.count then
        ctx.reader:follow(true)
        return ctx:handled()
      end
      return ctx:no_target()
    end)
  end
  local function object(ctx, spec)
    local all = spec.all
    local turn = ctx.cursor and state.owner[ctx.cursor.item]
    if not turn or not turn.index then
      return ctx:no_target()
    end
    local first, last, covered = nil, nil, {}
    local start = all and 1 or turn.index
    local finish = all and state.total or math.min(state.total, turn.index + ctx.count - 1)
    ensure(state, ctx.document, start, finish)
    for _, t in ipairs(state.order) do
      if t.index >= start and t.index <= finish then
        if t.pending then
          return ctx:no_target()
        end
        covered[#covered + 1] = t
        for _, row in ipairs(t.owned_rows or t.rows) do
          local a, b = ctx.document:item_bounds(row.id)
          if a then
            first, last = first or a, b
          end
        end
      end
    end
    if not first then
      return ctx:no_target()
    end
    local turns = {}
    for n, t in ipairs(covered) do
      local items = {}
      for i, item in ipairs(t.items) do
        local tool = item.kind ~= "message" and item.kind ~= "prompt"
        items[i] = {
          id = item.id,
          kind = item.kind,
          title = item.title,
          data = item.data,
          status = item.status,
          foldable = item.foldable,
          text = (spec.output or not tool) and table.concat(item.chunks) or nil,
        }
      end
      turns[n] = {
        index = t.index,
        run = t.run,
        prompt = t.prompt,
        items = items,
        accepted = t.accepted,
        prompt_item = t.prompt_item,
        status = t.status,
        requests = t.requests,
        duration_ms = t.duration_ms,
        error = t.error,
        notice = t.notice,
        activity = t.activity,
        progress = t.progress,
      }
    end
    local value = spec.read(turns, state.snapshot)
    if type(value) ~= "string" or value == "" then
      return ctx:no_target()
    end
    return ctx:range(first, last, "line", "inclusive", {
      validate = function()
        local offset = state.turns[covered[1].run] and state.turns[covered[1].run].index
        if not offset then
          return false
        end
        for n, t in ipairs(covered) do
          if not state.at[offset + n - 1] or state.at[offset + n - 1].identity ~= t.identity then
            return false
          end
        end
        return true
      end,
      export = function()
        return value
      end,
    })
  end
  require("naive.objects")._attach(state.buffer, function(key, spec)
    local function select(ctx)
      return object(ctx, spec)
    end
    map({ "x", "o" }, key, select, nil, spec.desc)
    if key:sub(1, 1) == "i" then
      map({ "x", "o" }, "a" .. key:sub(2), select, nil, spec.desc)
    end
  end)
end

return { install = maps, ensure = ensure, visible = visible }
