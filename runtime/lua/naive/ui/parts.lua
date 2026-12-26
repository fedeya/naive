-- Each view owns its parts. Names stay in the order even when a renderer
-- returns nil, so an optional row can still be an anchor for another plugin.
---@class Naive.Parts
---@field private order string[]
---@field private renderers table<string, function>
local Parts = {}
Parts.__index = Parts

local function index(self, name)
  for i, key in ipairs(self.order) do
    if key == name then return i end
  end
  error("Unknown part: " .. tostring(name))
end

---@param name string
function Parts:remove(name)
  if not self.renderers[name] then return end
  table.remove(self.order, index(self, name))
  self.renderers[name] = nil
end

local function place(self, anchor, name, render, offset)
  assert(type(name) == "string" and name ~= "", "Expected a part name")
  assert(name ~= anchor, "A part cannot anchor itself")
  local at = index(self, anchor) + offset
  if render == nil then render = self.renderers[name] end
  assert(type(render) == "function", "Missing renderer for " .. name)
  if self.renderers[name] then
    local old = index(self, name)
    table.remove(self.order, old)
    if old < at then at = at - 1 end
  end
  table.insert(self.order, at, name)
  self.renderers[name] = render
end

---Insert or replace a part. Omit render to move an existing part.
---@param anchor string
---@param name string
---@param render? function
function Parts:before(anchor, name, render)
  place(self, anchor, name, render, 0)
end

---@param anchor string
---@param name string
---@param render? function
function Parts:after(anchor, name, render)
  place(self, anchor, name, render, 1)
end

---Draw the requested parts, or all of them in order. Never leave holes
---in a row or column when a component is hidden.
---@param ctx any
---@param ... string
---@return table
function Parts:render(ctx, ...)
  local order = select("#", ...) == 0 and self.order or { ... }
  local nodes = {}
  for _, name in ipairs(order) do
    local render = assert(self.renderers[name], "Unknown part: " .. name)
    nodes[#nodes + 1] = render(ctx)
  end
  return nodes
end

---@param entries table[]
---@return Naive.Parts
return function(entries)
  local parts = setmetatable({ order = {}, renderers = {} }, Parts)
  for i, entry in ipairs(entries) do
    local name, render = entry[1], entry[2]
    assert(type(name) == "string" and name ~= "" and type(render) == "function", "Expected { name, render }")
    assert(not parts.renderers[name], "Duplicate part: " .. name)
    parts.order[i], parts.renderers[name] = name, render
  end
  return parts
end
