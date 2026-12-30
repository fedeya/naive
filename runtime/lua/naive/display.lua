local M, rules = {}, {}

local function route(request)
  for i = #rules, 1, -1 do
    local placement = rules[i](request)
    if placement then
      return placement
    end
  end
end

function M.register(rule)
  table.insert(rules, rule)
  return function()
    for i, item in ipairs(rules) do
      if item == rule then
        table.remove(rules, i)
        break
      end
    end
  end
end

M.remove_context = M.register(function(req)
  if not req.split and not req.overlay and (req.uri:match("^github://") or req.uri:match("^epic://")) then
    return { group = "context", direction = "right", min_width = req.kind == "epic" and 32 or nil }
  end
end)

return { api = M, route = route }
