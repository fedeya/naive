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
  u = "undo", ["\18"] = "redo", ["\22"] = "block",
}
text.visual = { x = "delete", s = "change", I = "block_insert", A = "block_append", ["\22"] = "block" }
text.operators = { d = "delete", c = "change" }
text.arguments = { f = "f", F = "F", t = "t", T = "T", r = "replace_char" }
text.motions = {
  h = "left", l = "right", j = "down", k = "up", gg = "first", G = "last",
  ["0"] = "start", ["^"] = "nonblank", ["$"] = "end",
  w = "word", W = "WORD", b = "back", B = "BACK", e = "end_word", E = "END_WORD",
  [";"] = "again", [","] = "reverse",
}
defaults(text, "line")
for key in ([=[wW()[]{}<>bB"']=]):gmatch(".") do
  text.objects["i" .. key], text.objects["a" .. key] = "inner:" .. key, "around:" .. key
end

return M
