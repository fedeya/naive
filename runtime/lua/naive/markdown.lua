local ui = require("naive.ui")
local color = require("naive.ui.color")

local M = naive.markdown
M.blocks = M.blocks or {}

local cache, recent, listeners, by_graphic = {}, {}, {}, {}
local running, generation, limit = 0, 0, 64

local function normalize(language)
  assert(type(language) == "string" and language ~= "", "expected a fenced block language")
  return language:lower()
end

local function palette()
  local get = ui.highlight.get
  local function hex(name, field, fallback)
    local group = get(name)
    return group and group[field] or fallback
  end
  local bg = hex("base", "bg", "#1a1b26")
  local r, g, b = color.rgb(bg)
  local dark = (0.2126 * r + 0.7152 * g + 0.0722 * b) < 128
  local colors = {
    dark = dark,
    background = bg,
    surface = hex("surface", "bg", bg),
    panel = hex("panel", "bg", bg),
    text = hex("text", "fg", dark and "#c0caf5" or "#1f2335"),
    muted = hex("muted", "fg", dark and "#565f89" or "#6b7280"),
    border = hex("border", "fg", dark and "#3b4261" or "#cbd5e1"),
    accent = hex("accent", "fg", dark and "#7aa2f7" or "#2563eb"),
    info = hex("info", "fg", dark and "#7dcfff" or "#0284c7"),
    special = hex("special", "fg", dark and "#bb9af7" or "#7c3aed"),
  }
  local key = table.concat({
    tostring(naive.colorscheme() or ""),
    colors.dark and "1" or "0",
    colors.background,
    colors.surface,
    colors.panel,
    colors.text,
    colors.muted,
    colors.border,
    colors.accent,
    colors.info,
    colors.special,
  }, ",")
  return colors, key
end

local function notify(language, key)
  local snapshot = {}
  for fn in pairs(listeners) do
    snapshot[#snapshot + 1] = fn
  end
  for _, fn in ipairs(snapshot) do
    fn(language, key)
  end
end

local function remember(key)
  recent[#recent + 1] = key
  if #recent <= limit then
    return
  end
  local keep = {}
  for _, id in ipairs(recent) do
    local entry = cache[id]
    if entry and generation - entry.used <= 2 then
      keep[#keep + 1] = id
    else
      if entry and entry.result and entry.result.image and entry.result.image.graphic then
        by_graphic[entry.result.image.graphic] = nil
      end
      cache[id] = nil
    end
  end
  recent = keep
  generation = generation + 1
end

local function drop_language(language)
  local prefix = language .. "\0"
  for key, entry in pairs(cache) do
    if key:sub(1, #prefix) == prefix then
      if entry.result and entry.result.image and entry.result.image.graphic then
        by_graphic[entry.result.image.graphic] = nil
      end
      cache[key] = nil
    end
  end
end

local request, pending = ui.loader(function(key, spec)
  if cache[key] or running >= 2 then
    return
  end
  if M.blocks[spec.language] ~= spec.renderer then
    return
  end
  local entry = { used = generation, done = false }
  cache[key] = entry
  running = running + 1
  local ok, result = pcall(spec.renderer, spec.source, {
    language = spec.language,
    colors = spec.colors,
    scheme = naive.colorscheme(),
  })
  running = running - 1
  if cache[key] ~= entry then
    return
  end
  if ok and type(result) == "table" and (type(result.image) == "table" or type(result.lines) == "table") then
    entry.result = result
    if type(result.image) == "table" and type(result.image.graphic) == "string" then
      by_graphic[result.image.graphic] = result.image
    end
  end
  entry.done = true
  remember(key)
  if naive.transcript and naive.transcript.invalidate then
    naive.transcript.invalidate()
  end
  notify(spec.language, key)
  ui.redraw()
end, 2)

---@param language string
---@param renderer? Naive.FencedBlockRenderer
---@return Naive.FencedBlockRenderer?
function M.register(language, renderer)
  local lang = normalize(language)
  assert(renderer == nil or type(renderer) == "function", "expected a fenced block renderer or nil")
  local previous = M.blocks[lang]
  M.blocks[lang] = renderer
  drop_language(lang)
  if naive.transcript and naive.transcript.invalidate then
    naive.transcript.invalidate()
  end
  notify(lang)
  return previous
end

---@param fn fun(language?: string, key?: string)
---@return fun()
function M.on_change(fn)
  assert(type(fn) == "function", "expected a listener")
  listeners[fn] = true
  return function()
    listeners[fn] = nil
  end
end

function M.clear()
  cache, recent, by_graphic = {}, {}, {}
  if naive.transcript and naive.transcript.invalidate then
    naive.transcript.invalidate()
  end
  notify()
end

---@param language string
---@param source string
---@return Naive.FencedBlockResult?
function M.lookup(language, source)
  local lang = type(language) == "string" and language:lower() or ""
  if not M.blocks[lang] then
    return nil
  end
  local _, theme_key = palette()
  local entry = cache[lang .. "\0" .. theme_key .. "\0" .. source]
  if not entry then
    return nil
  end
  entry.used = generation
  return entry.done and entry.result or nil
end

---@param language string
---@param source string
---@return Naive.FencedBlockResult?
function M.resolve(language, source)
  local lang = type(language) == "string" and language:lower() or ""
  local renderer = M.blocks[lang]
  if not renderer then
    return nil
  end
  local colors, theme_key = palette()
  local key = lang .. "\0" .. theme_key .. "\0" .. source
  local entry = cache[key]
  if entry then
    entry.used = generation
    return entry.done and entry.result or nil
  end
  if running < 2 and not pending(key) then
    request(key, { language = lang, source = source, renderer = renderer, colors = colors })
  end
  return nil
end

---@param graphic string
---@return Naive.Thumbnail?
function M.find_image(graphic)
  return by_graphic[graphic]
end

if ui.highlight and ui.highlight.on_change then
  ui.highlight.on_change(function()
    if not next(M.blocks) then
      return
    end
    if naive.transcript and naive.transcript.invalidate then
      naive.transcript.invalidate()
    end
    notify()
  end)
end

return M
