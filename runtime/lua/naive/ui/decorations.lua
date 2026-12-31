local M = {}

local function merge(base, extra)
  if not extra then
    return base
  end
  if not base then
    return extra
  end
  local result = {}
  for key, value in pairs(base) do
    result[key] = value
  end
  for key, value in pairs(extra) do
    result[key] = value
  end
  return result
end

function M.compose(base, extra)
  if not extra then
    return base
  end
  return function(...)
    return merge(base(...), extra(...))
  end
end

function M.set(data, name, render, opts)
  local priority = opts and opts.priority or 0
  assert(math.type(priority) == "integer", "expected an integer decoration priority")
  assert(render == nil or type(render) == "function", "expected a decoration provider or nil")
  local layers = data.layers or {}
  for i, layer in ipairs(layers) do
    if layer.name == name then
      table.remove(layers, i)
      break
    end
  end
  if render then
    layers[#layers + 1] = { name = name, render = render, priority = priority }
    table.sort(layers, function(a, b)
      if a.priority == b.priority then
        return a.name < b.name
      end
      return a.priority < b.priority
    end)
  end
  data.layers = #layers > 0 and layers or nil
end

local report = naive.ui.loader(function(_, failure)
  local layer = failure.layer
  if not layer.failed then
    layer.failed = true
    naive.notify(("Decoration %s failed: %s"):format(layer.name, failure.message), { kind = "error" })
  end
end)

local function provide(layer, validate, style, pos, width, cell)
  local result = layer.render(pos, width, cell)
  assert(result == nil or type(result) == "table", "expected a decoration or nil")
  if result then
    validate(result)
  end
  return merge(style, result)
end

function M.reader(base, layers, validate)
  if not layers then
    return base
  end
  return function(pos, width, cell)
    local style = base and base(pos, width, cell)
    for _, layer in ipairs(layers) do
      if not layer.failed then
        local ok, result = pcall(provide, layer, validate, style, pos, width, cell)
        if ok then
          style = result
        else
          report(tostring(layer), { layer = layer, message = tostring(result) })
        end
      end
    end
    return style
  end
end

return M
