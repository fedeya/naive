---@type Naive.UI
local ui = naive.ui
ui.theme = require("naive.ui.theme")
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

---@param kind "row"|"column"|"list"|"input"|"window"|"frame"|"field"|"image"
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

local input = constructor("input")
function ui.input(spec)
  if type(spec) == "string" then return require("naive.ui.prompt")(spec) end
  return input(spec)
end
ui.window = constructor("window")

local function view(win)
  return ui.surface(win.id)
end

---@param spec Naive.WindowsSpec
---@return Naive.Node
function ui.windows(spec)
  local render = assert(spec.render, "ui.windows requires a render callback")
  return {
    kind = "windows", key = spec.key, resource = spec.resource, title = spec.title,
    width = spec.width, height = spec.height, follow = spec.follow,
    render = spec.projection,
    compose = function(visible)
      for _, win in ipairs(visible) do win.view = view end
      local nodes = {}
      for i, win in ipairs(visible) do nodes[i] = render(win, visible) end
      return nodes
    end,
  }
end

ui.frame = constructor("frame")
ui.field = constructor("field")
ui.image = constructor("image")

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

---@param text Naive.Lines|Naive.TextRenderer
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
