local ui = require("naive.ui")
local color = require("naive.ui.color")

local M = naive.markdown
M.blocks = M.blocks or {}

local cache, recent, listeners, by_graphic = {}, {}, {}, {}
local running, generation, limit = 0, 0, 64

local function normalize_language(language)
  assert(type(language) == "string" and language ~= "", "expected a fenced block language")
  return language:lower()
end

local function clean_text(text)
  return (text:gsub("%c", " "))
end

local function normalize_lines(lines)
  local out = {}
  for i, line in ipairs(lines) do
    local normalized = {}
    if type(line) == "string" then
      normalized[1] = ui.span(clean_text(line))
    elseif type(line) == "table" then
      for j, part in ipairs(line) do
        if type(part) == "string" then
          normalized[j] = ui.span(clean_text(part))
        elseif type(part) == "table" and type(part.text) == "string" then
          local span = ui.span(clean_text(part.text), part.style, part.bold)
          span.italic = part.italic
          normalized[j] = span
        end
      end
      normalized.background = line.background
    end
    out[i] = normalized
  end
  return out
end

local function normalize_result(result)
  if type(result) ~= "table" then
    return nil
  end
  if type(result.image) == "table" then
    return {
      image = result.image,
      alt = type(result.alt) == "string" and clean_text(result.alt) or nil,
    }
  end
  if type(result.lines) == "table" then
    return { lines = normalize_lines(result.lines) }
  end
  return nil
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

local function evict(key, entry)
  if entry and entry.result and entry.result.image and entry.result.image.graphic then
    by_graphic[entry.result.image.graphic] = nil
  end
  cache[key] = nil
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
      evict(id, entry)
    end
  end
  recent = keep
  generation = generation + 1
end

local function drop_language(language)
  local prefix = language .. "\0"
  for key, entry in pairs(cache) do
    if key:sub(1, #prefix) == prefix then
      evict(key, entry)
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
  if ok then
    local normalized = normalize_result(result)
    if normalized then
      entry.result = normalized
      if normalized.image and type(normalized.image.graphic) == "string" then
        by_graphic[normalized.image.graphic] = normalized.image
      end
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
  local lang = normalize_language(language)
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
