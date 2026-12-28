local ui = require("naive.ui")
local M = {}

---@class Naive.AsyncCacheOpts
---@field limit? integer Maximum retained entries before LRU trimming. Defaults to 64.
---@field concurrency? integer Maximum concurrent loader tasks. Defaults to 2.
---@field load fun(key: string, spec: any): any
---@field on_done? fun(key: string, value: any, spec: any)
---@field on_evict? fun(key: string, value: any)

---@param opts Naive.AsyncCacheOpts
function M.new(opts)
  assert(type(opts) == "table" and type(opts.load) == "function", "expected cache options with load()")
  local limit = opts.limit or 64
  local concurrency = opts.concurrency or 2
  local entries, recent = {}, {}
  local running, generation = 0, 0

  local function evict(key, entry)
    if opts.on_evict and entry and entry.done and entry.value ~= nil then
      opts.on_evict(key, entry.value)
    end
    entries[key] = nil
  end

  local function remember(key)
    recent[#recent + 1] = key
    if #recent <= limit then
      return
    end
    local keep = {}
    for _, id in ipairs(recent) do
      local entry = entries[id]
      if entry and generation - entry.used <= 2 then
        keep[#keep + 1] = id
      else
        evict(id, entry)
      end
    end
    recent = keep
    generation = generation + 1
  end

  local request, pending = ui.loader(function(key, spec)
    if entries[key] or running >= concurrency then
      return
    end
    local entry = { used = generation, done = false }
    entries[key] = entry
    running = running + 1
    local ok, value = pcall(opts.load, key, spec)
    running = running - 1
    if entries[key] ~= entry then
      return
    end
    if ok then
      entry.value = value
    end
    entry.done = true
    remember(key)
    if opts.on_done then
      opts.on_done(key, entry.value, spec)
    end
  end, concurrency)

  local cache = {}

  ---@param key string
  ---@return any value, boolean found, boolean done
  function cache.get(key)
    local entry = entries[key]
    if not entry then
      return nil, false, false
    end
    entry.used = generation
    return entry.done and entry.value or nil, true, entry.done
  end

  ---@param key string
  ---@param spec any
  ---@return any value
  function cache.resolve(key, spec)
    local value, found = cache.get(key)
    if found then
      return value
    end
    if running < concurrency and not pending(key) then
      request(key, spec)
    end
    return nil
  end

  ---@param predicate fun(key: string): boolean
  function cache.delete_where(predicate)
    for key, entry in pairs(entries) do
      if predicate(key) then
        evict(key, entry)
      end
    end
  end

  function cache.clear()
    for key, entry in pairs(entries) do
      evict(key, entry)
    end
    entries, recent = {}, {}
  end

  return cache
end

return M
