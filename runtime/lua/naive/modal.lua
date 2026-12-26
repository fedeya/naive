-- Default vocabulary for native modal streams. The host owns the grammar,
-- registers, pending input, selections and repeat state.
local M = naive.modal
local create = M.new

local function defaults(spec, line)
  spec.normal = spec.normal or {}
  spec.visual = spec.visual or {}
  for _, bindings in ipairs({spec.normal, spec.visual}) do
    for key, action in pairs({ v = "visual", V = line, p = "put", P = "before" }) do
      bindings[key] = bindings[key] or action
    end
  end
  spec.normal["."] = spec.normal["."] or "repeat"
  spec.visual["."] = spec.visual["."] or "ignore"
  spec.visual.o = spec.visual.o or "swap"
  spec.operators = spec.operators or {}
  spec.operators.y = spec.operators.y or "yank"
  spec.objects = spec.objects or {}
end

-- A dialog can reserve other keys by replacing entries in the returned map.
local function keys(view, close)
  close = close or naive.ui.close
  local map = {}
  for code = 32, 126 do
    local key = string.char(code)
    map[key] = function() view:feed(key) end
  end
  map["<Esc>"] = function()
    if not view:feed("<Esc>") then close() end
  end
  return map
end

local function indexed(view)
  local spec = view.spec
  defaults(spec, "visual")
  spec.motions = spec.motions or {}
  for key, motion in pairs({
    j = function(i, n) return i + n end, k = function(i, n) return i - n end,
    gg = function(_, n) return n end, G = function(_, _, size) return size end,
  }) do
    spec.motions[key] = spec.motions[key] or motion
  end
  spec.empty = spec.empty or function() naive.notify("No loaded objects") end
  spec.missing = spec.missing or function() naive.notify("Empty register") end
  view.keys = keys
  return view
end

function M.new(spec) return indexed(create(spec)) end
indexed(M.workspace)
indexed(M.list)

local text = M.text
text.passthrough = { y = true, ['"'] = true }
text.normal = {
  i = "insert", a = "append", I = "first_insert", A = "end_insert",
  o = "below", O = "above", R = "replace", X = "backspace", J = "join",
  ["~"] = "case", x = "cut", s = "substitute", D = "cut_end", C = "change_end",
  u = "undo", ["\18"] = "redo",
}
text.visual = { x = "delete", s = "change", I = "block_insert", A = "block_append" }
text.operators = { d = "delete", c = "change" }
require("naive.text_keys")(text)
-- Dialog fields have their own key handling and skip the text keymap.
text.field_motions = { j = "down", k = "up", gj = "row_down", gk = "row_up" }
text.arguments.r = "replace_char"
text.normal["."], text.visual["."] = "repeat", "ignore"

return M
