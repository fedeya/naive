local M = {}
local context = naive.scope()
local routes = require("naive.hook").new { name = "display.route" }

local function route(request)
  local rules = routes:run {}
  for i = #rules, 1, -1 do
    local placement = rules[i](request)
    if placement ~= nil then
      return placement
    end
  end
end

function M.register(rule, opts)
  assert(type(rule) == "function", "expected a display rule")
  local function collect(rules)
    if opts and opts.context then
      table.insert(rules, 1, rule)
    else
      rules[#rules + 1] = rule
    end
  end
  local scope = opts and opts.scope
  local remove = scope and scope:hook(routes, collect, opts) or routes:add(collect, opts)
  if opts and opts.context then return context:defer(remove) end
  return remove
end

function M.remove_context()
  context:close()
end

M.register(function(req)
  if
    not req.split
    and not req.overlay
    and (req.uri:match("^github://") or req.uri:match("^diff://"))
  then
    return { group = "context", direction = "right" }
  end
end, { context = true, desc = "Group PRs and local diffs" })

return { api = M, route = route }
