local modal = require("naive.modal")
local spec = modal.workspace.spec
local M = { get = modal.get, yank = modal.yank }
local objects = {}
local readers = setmetatable({}, { __mode = "k" })
function M._attach(buffer, bind)
  readers[buffer] = bind
  if not bind then return end
  for key, entry in pairs(objects) do bind(key, entry) end
end
spec.descriptions = {}

---@class Naive.Object
---@field kind string
---@field text string
---@field session? integer
---@field uuid? string
---@field root? string
---@field first? integer
---@field last? integer

function spec.position()
  local id = naive.windows.session()
  if id == 0 then return end
  local last = naive.sessions.turns(id, { last = 1, items = 0 })
  if not last or not last[1] then return end
  local view = naive.windows.current() or {}
  return view.cursor or view.anchor_turn or last[1].index, view.selection_start, last[1].index, view.id
end
spec.select = naive.windows.set_turn

function M.resolve(key)
  local cursor, anchor = spec.position()
  if not cursor then return end
  anchor = anchor or cursor
  return assert(spec.objects[key], "unknown object: " .. key)(math.min(cursor, anchor), math.max(cursor, anchor))
end

local function resolve(key, a, b)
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
  objects[key] = { read = read, all = opts.all, output = opts.output }
  spec.descriptions[key] = opts.desc
  spec.objects[key] = function(a, b) return resolve(key, a, b) end
  for _, bind in pairs(readers) do bind(key, objects[key]) end
end

M.operator = modal.operator
return M
