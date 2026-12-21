---@type Naive.UI
local ui = naive.ui
---@type Naive.Root
local root

-- Return the installed function so plugins can wrap an existing view.
---@overload fun(): Naive.Root
---@param render Naive.Root
function ui.root(render)
  if render == nil then return root end
  assert(type(render) == "function", "ui.root expects a render function")
  root = render
end

-- Keep the filter in place while the result list shrinks below it.
---@param ctx Naive.PickerContext
---@return Naive.Rect
function ui.picker_layout(ctx)
  local width = math.min(ctx.width - 2, 76, math.max(50, ctx.width * 2 // 3))
  local height = math.min(14, math.max(5, ctx.height // 2))
  return {
    x = (ctx.width - width) // 2,
    y = (ctx.height - height) // 2,
    width = width,
    height = math.min(height, 4 + math.max(1, ctx.count)),
  }
end

---@param kind "row"|"column"|"list"|"input"|"window"
---@return fun(spec: table): Naive.Node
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

---@param spec Naive.Stack
---@return Naive.Node
function ui.stack(spec)
  local active = spec.active or 1
  assert(spec[active], "ui.stack needs a view at the active index")
  return spec[active]
end

---@param text string
---@param style? Naive.Style
---@return Naive.Span
function ui.span(text, style)
  return { text = text, style = style }
end

---@param id integer
---@param opts? Naive.Size
---@return Naive.Node
function ui.surface(id, opts)
  local node = opts or {}
  ---@cast node Naive.Node
  node.kind, node.id = "surface", id
  return node
end

---@param text string
---@param opts? Naive.TextOptions
---@return Naive.Node
function ui.text(text, opts)
  local node = opts or {}
  ---@cast node Naive.Node
  node.kind, node.text = "text", text
  return node
end

---@param spec Naive.Scroll
---@return Naive.Node
function ui.scroll(spec)
  assert(spec.key, "ui.scroll needs a stable key")
  spec.scroll = true
  return ui.text(spec.text, spec)
end

return ui
