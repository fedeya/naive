local ui = naive.ui
local root

-- Return the installed function so plugins can wrap an existing view.
function ui.root(render)
  if render == nil then return root end
  assert(type(render) == "function", "ui.root expects a render function")
  root = render
end

local function constructor(kind)
  return function(spec)
    spec.kind = kind
    return spec
  end
end

ui.row = constructor("row")
ui.column = constructor("column")
ui.list = constructor("list")
ui.input = constructor("input")
ui.window = constructor("window")

function ui.stack(spec)
  local active = spec.active or 1
  assert(spec[active], "ui.stack needs a view at the active index")
  return spec[active]
end

function ui.span(text, style)
  return { text = text, style = style }
end

function ui.surface(id, opts)
  local node = opts or {}
  node.kind, node.id = "surface", id
  return node
end

function ui.text(text, opts)
  local node = opts or {}
  node.kind, node.text = "text", text
  return node
end

function ui.scroll(spec)
  assert(spec.key, "ui.scroll needs a stable key")
  spec.scroll = true
  return ui.text(spec.text, spec)
end

return ui
