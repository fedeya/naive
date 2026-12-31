local default = {}
local Cache = {}
Cache.__index = Cache

local function unlink(cache, entry)
  if entry.prev then
    entry.prev.next = entry.next
  else
    cache.first = entry.next
  end
  if entry.next then
    entry.next.prev = entry.prev
  else
    cache.last = entry.prev
  end
end

local function touch(cache, entry)
  entry.prev, entry.next = cache.last, nil
  if cache.last then
    cache.last.next = entry
  else
    cache.first = entry
  end
  cache.last = entry
end

function Cache:get(key, variant)
  local bucket = self.entries[key]
  local entry = bucket and bucket[variant or default]
  if entry then
    if self.last ~= entry then
      unlink(self, entry)
      touch(self, entry)
    end
    return entry.value
  end
end

function Cache:set(key, value, variant)
  variant = variant or default
  local bucket = self.entries[key]
  local entry = bucket and bucket[variant]
  if entry then
    unlink(self, entry)
    if value == nil then
      bucket[variant] = nil
      if not next(bucket) then
        self.entries[key] = nil
      end
      self.size = self.size - 1
      return
    end
  elseif value ~= nil then
    bucket = bucket or {}
    self.entries[key] = bucket
    entry = { key = key, variant = variant }
    bucket[variant] = entry
    self.size = self.size + 1
  else
    return
  end
  entry.value = value
  touch(self, entry)
  if self.size > self.limit then
    self:set(self.first.key, nil, self.first.variant)
  end
end

return function(limit)
  return setmetatable({ limit = limit, size = 0, entries = {} }, Cache)
end
