local worker = naive --[[@as Naive.Worker]]
local M = { LIMIT = 4 }

function M.cancel(conv)
  if conv.cancel_idle then
    conv.cancel_idle()
    conv.cancel_idle = nil
  end
end

---@generic T: { used: integer, cancel_idle?: fun() }
---@param conversations table<any, T>
---@param is_idle fun(conv: T, session: any): boolean
---@param evict fun(conv: T, expired: boolean)
---@param limit? integer
function M.retire(conversations, is_idle, evict, limit)
  local idle = {}
  for session, conv in pairs(conversations) do
    if is_idle(conv, session) then
      idle[#idle + 1] = conv
    else
      M.cancel(conv)
    end
  end
  table.sort(idle, function(a, b)
    return a.used > b.used
  end)
  for i, conv in ipairs(idle) do
    if i > (limit or M.LIMIT) then
      M.cancel(conv)
      evict(conv, false)
    elseif not conv.cancel_idle then
      conv.cancel_idle = worker.after(5 * 60 * 1000, function()
        conv.cancel_idle = nil
        evict(conv, true)
      end)
    end
  end
end

return M
