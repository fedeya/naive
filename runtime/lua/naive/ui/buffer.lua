-- A buffer is a sequence of list items. Rebuild it from plugin state on
-- resize or refresh. Marks refer to item IDs so inserted rows don't shift them.
local plain = require("naive.ui.selection").plain
local Buffer = {}
Buffer.__index = Buffer

function Buffer:line(line, item)
  item = item or {}
  item.id = item.id or item.fold or #self + 1
  item.parent = item.parent or self.parent
  item.line = type(line) == "string" and { naive.ui.span(line) } or line
  self[#self + 1] = item
  return item
end

function Buffer:append(lines)
  for _, line in ipairs(lines) do self:line(line) end
end

function Buffer:mark(name, item)
  self.marks[name] = item.id
end

function Buffer:resolve(name)
  return self.marks[name]
end

function Buffer:open(id)
  local value = self.expanded[id]
  if value == nil and self.default_open then return self.default_open(id) end
  return value == true
end

function Buffer:toggle(id)
  self.expanded[id] = not self:open(id)
  return id
end

function Buffer:fold(id, header, children)
  local item = self:line(header, { fold = id })
  if self:open(id) then
    local parent = self.parent
    self.parent = id
    children(self)
    self.parent = parent
  end
  return item
end

function Buffer:map(keys, action)
  self.keys[keys] = action
end

-- Several rows can show one source line. Copy that line once, without the
-- gutter or the breaks that wrapping added.
local function copy(items)
  local rows, last = {}, nil
  for _, item in ipairs(items) do
    if not item.source then rows[#rows + 1] = item.line
    elseif item.source ~= last then rows[#rows + 1] = item.source.text end
    last = item.source
  end
  return plain(rows)
end

function Buffer:view(opts)
  local spec = {
    render = function(item) return { item.line } end,
    copy = copy,
    on_activate = function(item)
      if item.fold then return self:toggle(item.fold) end
      return item.id
    end,
  }
  for key, value in pairs(opts) do spec[key] = value end
  spec.items, spec.keys = self, self.keys
  return naive.ui.list(spec)
end

return function(opts)
  opts = opts or {}
  return setmetatable({
    marks = {}, keys = {}, expanded = opts.expanded or {}, default_open = opts.default_open,
  }, Buffer)
end
