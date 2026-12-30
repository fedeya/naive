local M = {}
local objects = {}
local readers = setmetatable({}, { __mode = "k" })
function M._attach(buffer, bind)
  readers[buffer] = bind
  if not bind then return end
  for key, entry in pairs(objects) do bind(key, entry) end
end

---@class Naive.Object
---@field kind string
---@field text string
---@field session? integer
---@field uuid? string
---@field root? string
---@field first? integer
---@field last? integer

function M.resolve(key)
  local win = naive.windows.current() or {}
  local a = win.cursor or win.anchor_turn
  if not a then return end
  local b = win.selection_start or a
  a, b = math.min(a, b), math.max(a, b)
  local spec = objects[key]
  local session = naive.sessions.list({ active = true })[1]
  if not session then naive.notify("Open a session first") return end
  local opts = { output = spec.output }
  if not spec.all then opts.through, opts.last = b, b - a + 1 end
  local turns, reason = naive.sessions.turns(session.id, opts)
  if not turns or #turns == 0 then naive.notify(reason or "No loaded turns") return end
  local text = spec.read(turns, session)
  assert(text == nil or type(text) == "string", "object reader must return text or nil")
  if not text or text == "" then naive.notify("No matching content") return end
  return {
    kind = key, text = text, session = session.id, uuid = session.uuid, root = session.root,
    first = turns[1].index, last = turns[#turns].index,
  }
end

---@param key string
---@param read fun(turns: Naive.Turn[], session: Naive.Session): string?
---@param opts? {all?: boolean, output?: boolean, desc?: string}
function M.object(key, read, opts)
  opts = opts or {}
  objects[key] = { read = read, all = opts.all, desc = opts.desc, output = opts.output }
  for _, bind in pairs(readers) do bind(key, objects[key]) end
end

return M
