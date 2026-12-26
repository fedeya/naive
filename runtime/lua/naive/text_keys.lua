-- Build independent tables so legacy draft extensions cannot mutate readers.
return function(text)
  text.normal = text.normal or {}
  text.visual = text.visual or {}
  text.objects = text.objects or {}
  text.operators = text.operators or {}
  for _, mode in ipairs { text.normal, text.visual } do
    mode.v, mode.V, mode["\22"] = "visual", "line", "block"
    mode.p, mode.P = "put", "before"
  end
  text.visual.o, text.operators.y = "swap", "yank"
  text.arguments = { f = "f", F = "F", t = "t", T = "T" }
  text.motions = {
    gj = "row_down",
    gk = "row_up",
    h = "left",
    l = "right",
    j = "down",
    k = "up",
    gg = "first",
    G = "last",
    ["0"] = "start",
    ["^"] = "nonblank",
    ["$"] = "end",
    w = "word",
    W = "WORD",
    b = "back",
    B = "BACK",
    e = "end_word",
    E = "END_WORD",
    [";"] = "again",
    [","] = "reverse",
  }
  for key in ([=[wW()[]{}<>bB"']=]):gmatch(".") do
    text.objects["i" .. key], text.objects["a" .. key] = "inner:" .. key, "around:" .. key
  end
end
