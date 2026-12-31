local M = {}

local function append_spans(into, value)
  if type(value) ~= "table" then
    return value
  end
  local result = type(into) == "table" and into or {}
  if value.text ~= nil then
    result[#result + 1] = value
  else
    for i = 1, #value do
      result[#result + 1] = value[i]
    end
  end
  return result
end

local function append_list(into, value)
  if type(value) ~= "table" then
    return value
  end
  local result = type(into) == "table" and into or {}
  for i = 1, #value do
    result[#result + 1] = value[i]
  end
  return result
end

local function merge(base, extra)
  if not extra then
    return base
  end
  if not base then
    return extra
  end
  local result = {}
  for key, value in pairs(base) do
    if key == "suffix" or key == "right" then
      result[key] = append_spans(nil, value)
    elseif key == "graphics" then
      result[key] = append_list(nil, value)
    else
      result[key] = value
    end
  end
  for key, value in pairs(extra) do
    if key == "suffix" or key == "right" then
      result[key] = append_spans(result[key], value)
    elseif key == "graphics" then
      result[key] = append_list(result[key], value)
    elseif key == "redraw_after" and type(result[key]) == "number" and type(value) == "number" then
      result[key] = math.min(result[key], value)
    else
      result[key] = value
    end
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
  naive.notify(("Decoration %s failed: %s"):format(failure.name, failure.message), { kind = "error" })
end)

function M.report(layer, message)
  if layer.failed then
    return
  end
  layer.failed = true
  report(tostring(layer), { name = layer.name, message = message })
end

return M
