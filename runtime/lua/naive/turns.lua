local M = {}

---The latest loaded turn that matches, without its items.
---@param id Naive.SessionId
---@param matches fun(turn: Naive.Turn): boolean
---@return Naive.Turn?
function M.latest(id, matches)
  local through
  while through ~= 0 do
    local turn = (naive.sessions.turns(id, { last = 1, through = through, items = 0 }) or {})[1]
    if not turn or matches(turn) then
      return turn
    end
    through = turn.index - 1
  end
end

---Find a loaded turn, such as the one of an event whose session may already be
---in a later turn.
---@param id Naive.SessionId
---@param uuid string
---@param opts? {items?: integer, output?: boolean}
---@return Naive.Turn?
function M.find(id, uuid, opts)
  local turn = M.latest(id, function(turn)
    return turn.uuid == uuid
  end)
  if not turn then
    return
  end
  local query = { last = 1, through = turn.index }
  for key, value in pairs(opts or {}) do
    query[key] = value
  end
  return naive.sessions.turns(id, query)[1]
end

local pending

---Move the transcript of the active session to a saved turn, loading older
---pages until it appears. Does nothing after the user leaves the session.
---@param id Naive.SessionId
---@param session string Session UUID.
---@param turn string Turn UUID.
function M.reveal(id, session, turn)
  local seen, revealed = 0, false
  if pending then naive.cancel_timer(pending) end
  local locate
  local function schedule()
    if pending == locate then naive.defer(16, locate) end
  end
  function locate()
    if pending ~= locate then return end
    local active = naive.sessions.list({ active = true })[1]
    if not active or active.uuid ~= session then
      pending = nil
      return
    end
    local current = naive.windows.current()
    if not current or current.resource ~= active.conversation then
      if revealed then
        pending = nil
        return
      end
      revealed = true
      local win = naive.windows.find { resource = active.conversation }
      if win then
        naive.windows.focus(win.id)
      else
        naive.tabs.agent()
      end
      return schedule()
    end
    local count = active.loaded_turns - seen
    if count > 0 then
      for _, loaded in ipairs(naive.sessions.turns(id, { through = count, items = 0 }) or {}) do
        if loaded.uuid == turn then
          pending = nil
          return naive.windows.set_turn(loaded.index)
        end
      end
    end
    if not active.has_older or count <= 0 then
      pending = nil
      return naive.notify("Could not find the selected turn")
    end
    seen = active.loaded_turns
    naive.sessions.load_older(id, 10, schedule)
  end
  pending = locate
  naive.sessions.load(id, schedule)
end

return M
