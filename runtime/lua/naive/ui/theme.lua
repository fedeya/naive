return function(lent)
local color = require("naive.ui.color")
local schemes = require("naive.ui.schemes")
local highlights = require("naive.ui.highlights")
local aliases = {
  ["rose-pine"] = "rose-pine-main", dawn = "rose-pine-dawn",
  catppuccin = "catppuccin-mocha", tokyonight = "tokyonight-night",
}
local M = {}
local defaults, active, resolved, publish, listeners = {}, nil, {}, nil, {}

local function copy(t)
  local result = {}
  for k, v in pairs(t) do result[k] = v end
  return result
end

local flags = { dim = true, bold = true, italic = true, underline = true, strikethrough = true, reverse = true }

local function overlay(groups, layer)
  for name, spec in pairs(layer) do
    assert(type(name) == "string" and type(spec) == "table", "Expected a named highlight table")
    local previous = groups[name]
    local group = not spec.link and previous or { dim = previous and previous.dim }
    for key, value in pairs(spec) do
      if flags[key] then
        assert(type(value) == "boolean", name .. "." .. key .. " must be boolean")
      else
        assert((key == "fg" or key == "bg" or key == "link") and type(value) == "string",
          "Invalid highlight field " .. name .. "." .. tostring(key))
      end
      group[key] = value
    end
    groups[name] = group
  end
end

local function resolve(state, plugins)
  local scheme = state.scheme
  local light = scheme.background == "light"
  assert(light or scheme.background == nil or scheme.background == "dark", "Expected light or dark")
  local colors = copy(schemes[light and "paper" or "naive"].colors)
  colors.border = nil
  for key, hex in pairs(scheme.colors or {}) do
    color.rgb(hex)
    colors[key] = hex
  end
  local groups = highlights(colors, light)
  overlay(groups, plugins)
  overlay(groups, scheme.highlights or {})
  overlay(groups, state.overrides)

  local result, visiting = {}, {}
  local function get(name)
    if result[name] then return result[name] end
    assert(not visiting[name], "Highlight cycle at " .. name)
    local spec = assert(groups[name], "Unknown highlight " .. name)
    visiting[name] = true
    local paint = spec.link and copy(get(spec.link)) or {}
    for key, value in pairs(spec) do
      if key == "fg" or key == "bg" then
        if value:sub(1, 1) == "#" then
          color.rgb(value)
          paint[key] = value
        else
          paint[key] = assert(colors[value], "Unknown color " .. value .. " for " .. name)
        end
      elseif flags[key] then
        paint[key] = value
      end
    end
    visiting[name], result[name] = nil, paint
    return paint
  end
  for name in pairs(groups) do get(name) end
  for _, section in ipairs({ "panel", "statusline.git" }) do
    result[section .. ".edge"] = { fg = get(section).bg }
  end
  for _, mode in ipairs({ "normal", "insert", "visual", "terminal" }) do
    local key = "statusline." .. mode
    result[key] = result[key] or { fg = get("base").bg, bg = get(mode).fg, bold = true }
  end
  return result
end

local function apply(state, plugins)
  local previous = active
  local next_groups = resolve(state, plugins)
  if publish then publish(next_groups) end
  active, defaults, resolved = state, plugins, next_groups
  if previous then
    local snapshot = {}
    for fn in pairs(listeners) do snapshot[#snapshot + 1] = fn end
    for _, fn in ipairs(snapshot) do fn(active.name) end
  end
end

function M.on_change(fn)
  assert(type(fn) == "function", "expected a listener")
  listeners[fn] = true
  return function() listeners[fn] = nil end
end

function lent.attach_theme(callback)
  callback(resolved)
  publish = callback
end

function M.defaults(groups)
  local next_defaults = copy(defaults)
  for name, spec in pairs(groups) do next_defaults[name] = copy(spec) end
  apply(active, next_defaults)
end

function M.get(name)
  if resolved[name] then return copy(resolved[name]) end
end

function naive.colorscheme(name, opts)
  if not name then return active.name end
  assert(name:match("^[%w_-]+$"), "Invalid colorscheme name")
  name = aliases[name] or name
  local scheme = schemes[name] or require("colors." .. name)
  assert(type(scheme) == "table", "Expected a colorscheme table")
  apply({ name = name, scheme = scheme, overrides = opts and opts.overrides or {} }, defaults)
end

function M.command(name)
  if name then
    local ok, err = pcall(naive.colorscheme, name)
    if not ok then
      local detail = tostring(err):match("^[^\n]*"):gsub("^.-:%d+: ", "")
      if detail:find("module 'colors." .. name .. "' not found", 1, true) then
        detail = "Unknown colorscheme " .. name
      end
      naive.notify(detail, { kind = "error" })
    end
    return
  end
  local previous = active
  local names = {}
  for key in pairs(schemes) do names[#names + 1] = key end
  if not schemes[previous.name] then names[#names + 1] = previous.name end
  table.sort(names)
  local function restore() apply(previous, defaults) end
  local function preview(key)
    if not key or key == previous.name then return restore() end
    naive.colorscheme(key)
  end
  naive.ui.select(names, {
    preset = "corner", prompt = "Colorscheme", start_on_marked = true, on_move = preview, on_empty = restore,
    format_item = function(key)
      local scheme = schemes[key] or previous.scheme
      return key, scheme.background or "dark", key == previous.name
    end,
  }, preview)
end

naive.colorscheme("naive")
return M
end
