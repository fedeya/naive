---@type Naive.UI
local ui = naive.ui
ui.theme = require("naive.ui.theme")
---@type Naive.Root
local root

---@param ctx Naive.Context
function ui.compose(ctx)
  if ctx.group then return ui.terminal_tab(ctx) end
  return root(ctx)
end

-- Return the installed function so plugins can wrap an existing view.
---@overload fun(): Naive.Root
---@param render Naive.Root
function ui.root(render)
  if render == nil then return root end
  assert(type(render) == "function", "ui.root expects a render function")
  root = render
end

---@param kind "row"|"column"|"list"|"input"|"window"|"frame"|"field"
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

---@param spec Naive.Bar
---@return Naive.Node
function ui.bar(spec)
  return { kind = "bar", height = 1, key = spec.key, background = spec.background, render = spec.render }
end
ui.input = constructor("input")
ui.window = constructor("window")
ui.frame = constructor("frame")
ui.field = constructor("field")

---@param item Naive.TranscriptItem
---@return Naive.Node
function ui.item(item)
  return { kind = "item", source = item }
end

---@param spec Naive.Fold
---@return Naive.Node
function ui.fold(spec)
  return { kind = "fold", key = spec.key, summary = spec.summary, children = spec.children }
end

---@return Naive.Node
function ui.rule()
  return { kind = "rule", height = 1 }
end

---@param spec Naive.Stack
---@return Naive.Node
function ui.stack(spec)
  local active = spec.active or 1
  assert(spec[active], "ui.stack needs a view at the active index")
  return spec[active]
end

---@param text string
---@param style? Naive.Style
---@param bold? boolean
---@return Naive.Span
function ui.span(text, style, bold)
  return { text = text, style = style, bold = bold }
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

---@param text Naive.Lines Root views only take a string.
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
