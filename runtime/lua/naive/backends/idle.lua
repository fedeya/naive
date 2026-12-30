local M = { LIMIT = 4 }

---@generic T: { used: integer }
---@param conversations table<any, T>
---@param is_idle fun(conv: T, session: any): boolean
---@param evict fun(conv: T)
---@param limit? integer
function M.retire(conversations, is_idle, evict, limit)
  local idle = {}
  for session, conv in pairs(conversations) do
    if is_idle(conv, session) then
      idle[#idle + 1] = conv
    end
  end
  table.sort(idle, function(a, b)
    return a.used > b.used
  end)
  for i = (limit or M.LIMIT) + 1, #idle do
    evict(idle[i])
  end
end

return M
