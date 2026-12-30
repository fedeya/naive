local ui = require("naive.ui")
local M = {}

local registry, listeners = {}, {}
local sequence = 0
local valid_needs = { files = true, commits = true, threads = true }

local function clean_text(text)
  return (text:gsub("%c", " "))
end

local function notify(name)
  local snapshot = {}
  for fn in pairs(listeners) do
    snapshot[#snapshot + 1] = fn
  end
  for _, fn in ipairs(snapshot) do
    fn(name)
  end
end

local function normalize_needs(needs)
  if needs == nil then
    return {}
  end
  assert(type(needs) == "table", "expected needs to be a list of resource names")
  local out, seen = {}, {}
  for _, name in ipairs(needs) do
    assert(valid_needs[name], "unsupported review section resource: " .. tostring(name))
    if not seen[name] then
      seen[name] = true
      out[#out + 1] = name
    end
  end
  return out
end

local function normalize_span(part)
  if type(part) == "string" then
    return ui.span(clean_text(part))
  end
  if type(part) == "table" and type(part.text) == "string" then
    local span = ui.span(clean_text(part.text), part.style, part.bold)
    span.italic = part.italic
    span.background = part.background
    return span
  end
end

local function normalize_lines(lines)
  local out = {}
  for _, line in ipairs(lines) do
    if type(line) == "string" then
      out[#out + 1] = { ui.span(clean_text(line)) }
    elseif type(line) == "table" then
      local row = {}
      for _, part in ipairs(line) do
        local span = normalize_span(part)
        if span then
          row[#row + 1] = span
        end
      end
      if type(line.background) == "string" then
        row.background = line.background
      end
      if type(line.url) == "string" and line.url:find("%S") then
        row.url = line.url
      end
      if type(line.file) == "string" and line.file:find("%S") then
        row.file = line.file
      end
      out[#out + 1] = row
    end
  end
  return out
end

local function normalize_status(status, style)
  if type(status) == "string" and status:find("%S") then
    return ui.span(clean_text(status), type(style) == "string" and style or "muted")
  end
  if type(status) == "table" and type(status.text) == "string" and status.text:find("%S") then
    return normalize_span(status)
  end
end

local function normalize_result(entry, value)
  if not value then
    return nil
  end
  local spec = entry.spec
  if type(value) == "string" then
    if not value:find("%S") then
      return nil
    end
    return {
      name = entry.name,
      title = clean_text(spec.title or entry.name),
      folded = spec.folded == true,
      markdown = value,
    }
  end
  if type(value) ~= "table" then
    return nil
  end
  local markdown = type(value.markdown) == "string" and value.markdown:find("%S") and value.markdown or nil
  local lines = type(value.lines) == "table" and normalize_lines(value.lines) or nil
  if lines and #lines == 0 then
    lines = nil
  end
  local status = normalize_status(value.status, value.status_style)
  if not markdown and not lines and not status then
    return nil
  end
  local title = type(value.title) == "string" and value.title:find("%S") and value.title or spec.title or entry.name
  local folded = value.folded
  if folded == nil then
    folded = spec.folded == true
  end
  return {
    name = entry.name,
    title = clean_text(title),
    status = status,
    folded = folded == true,
    markdown = markdown,
    lines = lines,
  }
end

local function ordered()
  local list = {}
  for _, entry in pairs(registry) do
    list[#list + 1] = entry
  end
  table.sort(list, function(a, b)
    if a.order == b.order then
      return a.seq < b.seq
    end
    return a.order < b.order
  end)
  return list
end

local function ensure(model)
  if not model.section_state then
    model.section_state = { entries = {}, tasks = {}, generations = {} }
    model.section_version = model.section_version or 0
  end
  return model.section_state
end

local function stop_task(state, name)
  local task = state.tasks[name]
  state.tasks[name] = nil
  if task then
    task:close()
  end
end

local function context(model, scope)
  local data = model.data
  return {
    repo = model.repo,
    number = tonumber(model.number) or model.number,
    url = model.url,
    session = model.session,
    head = data.headRefOid,
    base = data.baseRefOid,
    from = data.headRefName,
    to = data.baseRefName,
    title = data.title,
    state = data.state,
    draft = data.isDraft == true,
    data = data,
    files = model.files,
    commits = model.commits,
    threads = model.threads,
    scope = scope,
  }
end

local function error_result(entry, err)
  local message = tostring(err):gsub("^.-%.lua:%d+: ", "")
  return {
    name = entry.name,
    title = clean_text(entry.spec.title or entry.name),
    status = ui.span("error", "warning"),
    folded = true,
    lines = { { ui.span(clean_text(message), "warning") } },
  }
end

---@param name string
---@param spec? Naive.ReviewSection
---@return Naive.ReviewSection?
function M.register(name, spec)
  assert(type(name) == "string" and name ~= "", "expected a review section name")
  assert(
    spec == nil or (type(spec) == "table" and type(spec.load) == "function"),
    "expected a review section table with a load function or nil"
  )
  local previous = registry[name] and registry[name].spec or nil
  if spec == nil then
    registry[name] = nil
  else
    assert(spec.match == nil or type(spec.match) == "function", "expected match to be a function")
    assert(spec.order == nil or type(spec.order) == "number", "expected order to be a number")
    assert(spec.title == nil or type(spec.title) == "string", "expected title to be a string")
    sequence = sequence + 1
    registry[name] = {
      name = name,
      spec = spec,
      needs = normalize_needs(spec.needs),
      order = spec.order or 100,
      seq = sequence,
    }
  end
  notify(name)
  return previous
end

---@param name? string
function M.invalidate(name)
  assert(name == nil or (type(name) == "string" and name ~= ""), "expected a review section name or nil")
  notify(name)
end

---@param fn fun(name?: string)
---@return fun()
function M.on_change(fn)
  assert(type(fn) == "function", "expected a listener")
  listeners[fn] = true
  return function()
    listeners[fn] = nil
  end
end

function M.reset(model, name)
  local state = model.section_state
  if not state then
    return false
  end
  local changed = false
  if name then
    stop_task(state, name)
    state.generations[name] = (state.generations[name] or 0) + 1
    if state.entries[name] then
      state.entries[name] = nil
      changed = true
    end
  else
    for key in pairs(state.tasks) do
      stop_task(state, key)
    end
    for key in pairs(state.entries) do
      state.entries[key] = nil
      changed = true
    end
    for key in pairs(registry) do
      state.generations[key] = (state.generations[key] or 0) + 1
    end
  end
  if changed then
    model.section_version = (model.section_version or 0) + 1
  end
  return changed
end

function M.close(model)
  local state = model.section_state
  if not state then
    return
  end
  for key in pairs(state.tasks) do
    stop_task(state, key)
  end
end

function M.sync(model, load_resource)
  if not model.data or not model.scope or model.scope.closed then
    return
  end
  local state = ensure(model)
  local changed = false
  for key in pairs(state.entries) do
    if not registry[key] then
      stop_task(state, key)
      state.entries[key] = nil
      changed = true
    end
  end
  local revision = tostring(model.data.headRefOid or "") .. ":" .. tostring(model.data.baseRefOid or "")
  for _, entry in ipairs(ordered()) do
    local name, spec = entry.name, entry.spec
    local matched = true
    if spec.match then
      local ok, value = pcall(spec.match, context(model))
      matched = ok and value and true or false
    end
    if not matched then
      stop_task(state, name)
      if state.entries[name] then
        state.entries[name] = nil
        changed = true
      end
    else
      local ready = true
      for _, resource in ipairs(entry.needs) do
        if model[resource] == nil then
          ready = false
          if not model.errors[resource] and load_resource then
            load_resource(model, resource)
          end
        end
      end
      if ready then
        local deps = { revision, entry.seq, state.generations[name] or 0 }
        for _, resource in ipairs(entry.needs) do
          deps[#deps + 1] = model[resource]
        end
        local current = state.entries[name]
        local same = current and #current.deps == #deps
        if same then
          for i = 1, #deps do
            if current.deps[i] ~= deps[i] then
              same = false
              break
            end
          end
        end
        if not same then
          stop_task(state, name)
          local task_scope = model.scope:child()
          state.tasks[name] = task_scope
          local token = {}
          local slot = { deps = deps, token = token, loading = true }
          state.entries[name] = slot
          task_scope:spawn(function()
            local ok, value = pcall(spec.load, context(model, task_scope))
            if model.scope.closed or task_scope.closed or state.entries[name] ~= slot or slot.token ~= token then
              return
            end
            slot.loading = false
            slot.result = ok and normalize_result(entry, value) or error_result(entry, value)
            model.section_version = (model.section_version or 0) + 1
            if model.publish then
              model.publish()
            end
          end)
        end
      end
    end
  end
  if changed then
    model.section_version = (model.section_version or 0) + 1
    if model.publish then
      model.publish()
    end
  end
end

function M.rendered(pr)
  local state = pr.section_state
  if not state then
    return {}
  end
  local out = {}
  for _, entry in ipairs(ordered()) do
    local slot = state.entries[entry.name]
    if slot and slot.result then
      out[#out + 1] = slot.result
    end
  end
  return out
end

return M
