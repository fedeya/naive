local M = {}
local routes = require("naive.hook").new { name = "display.route" }

local function route(request)
  local rules = routes:run {}
  for i = #rules, 1, -1 do
    local placement = rules[i](request)
    if placement then
      return placement
    end
  end
end

function M.register(rule, opts)
  assert(type(rule) == "function", "expected a display rule")
  local function collect(rules)
    rules[#rules + 1] = rule
  end
  if opts and opts.scope then
    return opts.scope:hook(routes, collect, opts)
  end
  return routes:add(collect, opts)
end

M.remove_context = M.register(function(req)
  if
    not req.split
    and not req.overlay
    and (req.uri:match("^github://") or req.uri:match("^epic://") or req.uri:match("^diff://"))
  then
    return { group = "context", direction = "right", min_width = req.kind == "epic" and 32 or nil }
  end
end, { desc = "Group PRs, Goals and local diffs" })

return { api = M, route = route }
