---@type Naive.UI
local ui = naive.ui
ui.color = require("naive.ui.color")
ui.parts = require("naive.ui.parts")
ui.highlight = require("naive.ui.theme")
---@type Naive.Root
local root

---@overload fun(): Naive.Root
---@param render Naive.Root
---@param owner? table
function ui.root(render, owner)
  if render == nil then return root end
  assert(type(render) == "function", "ui.root expects a render function")
  ui.redraw()
  root, ui.layout_owner = render, owner
end

---@param kind "row"|"column"|"input"|"split"|"overlay"|"windows"|"frame"|"field"|"image"
---@return fun(spec: table): Naive.Node
local function constructor(kind)
  return function(spec)
    spec.kind = kind
    return spec
  end
end

local function container(kind)
  return function(spec)
    local count, last = 0, 0
    for key in pairs(spec) do
      if math.type(key) == "integer" and key > 0 then
        count, last = count + 1, math.max(last, key)
      end
    end
    if count ~= last then
      local keys = {}
      for key in pairs(spec) do
        if math.type(key) == "integer" and key > 0 then keys[#keys + 1] = key end
      end
      table.sort(keys)
      for i, key in ipairs(keys) do
        if key ~= i then spec[i], spec[key] = spec[key], nil end
      end
    end
    spec.kind = kind
    return spec
  end
end

ui.row = container("row")
ui.column = container("column")
ui.diff = require("naive.ui.diff")

function ui.code(text, language, width)
  language = language or ""
  width = width and math.max(1, width) or nil
  local rows
  if not text:find("\27", 1, true) then
    rows = naive.syntax.highlight(text, language, width)
  else
    rows = naive.ui.ansi(text, width)
  end
  for _, row in ipairs(rows) do
    row.line = nil
    row.background = "code"
    if width then
      local cells = 0
      for _, span in ipairs(row) do cells = cells + naive.str.width(span.text) end
      if cells < width then
        row[#row + 1] = { text = string.rep(" ", width - cells) }
      end
    end
  end
  return rows
end

function ui.markdown(text, width, opts)
  local lines = naive.markdown.layout(text, width, opts and opts.tail, opts and opts.logical, opts and opts.actions)
  if opts and opts.logical then
    for _, line in ipairs(lines) do
      if line.continuation then
        local tone = "muted"
        for _, span in ipairs(line.prefix_spans or line) do
          if (span.display or span.text):find("▎", 1, true) then
            tone = span.style
            break
          end
        end
        line.continuation_span = ui.span(line.continuation, tone)
      end
    end
  end
  if opts and (opts.bold or opts.styles) then
    for _, line in ipairs(lines) do
      for _, part in ipairs(line) do
        if opts.bold then part.bold = true end
        if opts.styles then part.style = opts.styles[part.style or "text"] or part.style end
      end
    end
  end
  return lines
end

local input = constructor("input")
function ui.input(spec, initial, opts)
  if type(spec) == "string" then return require("naive.ui.prompt")(spec, initial, opts) end
  if spec.conceal then
    local render = spec.conceal
    local node = {}
    for key, value in pairs(spec) do node[key] = value end
    node.conceal = function(text, id, mode)
      local options = naive.bo[id]
      if options.conceallevel == 0 then return nil end
      return render(text), options.concealcursor:find(mode, 1, true) ~= nil
    end
    return input(node)
  end
  return input(spec)
end

ui.overlay = constructor("overlay")
ui.split = constructor("split")
ui.windows = constructor("windows")
ui.window_separators = require("naive.ui.separators")
ui.frame = constructor("frame")
ui.card = require("naive.ui.card")
ui.completion = require("naive.ui.completion")
ui.field = constructor("field")
ui.image = constructor("image")

local function default_view(win)
  return win:view()
end

function ui.responsive(render)
  return { kind = "responsive", render = render }
end

function ui._prepare_window(win, ctx, scopes, scope)
  local peers = scope and scopes[scope] or {}
  if scope then scopes[scope] = peers end
  win.context = ctx
  naive.resources._prepare(win)
  peers[#peers + 1] = win
  return peers
end

---@param render? Naive.WindowRenderer
---@param win Naive.WindowLeaf
---@param peers Naive.WindowLeaf[]
function ui._render_window(render, win, peers)
  local node = ui._track(false, render or default_view, win, peers)
  assert(not win.view, "a split layout must include win:view()")
  return node
end

---@param item Naive.TranscriptItem
---@return Naive.Node
function ui.item(item)
  return { kind = "item", source = item }
end

---@param spec Naive.Fold
---@return Naive.Node
function ui.fold(spec)
  return {
    kind = "fold", key = spec.key, summary = spec.summary, children = spec.children,
  }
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
