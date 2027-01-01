local t = require("test")

package.path = package.path .. ";" .. package.path:match("^(.*)/%?%.lua") .. "/../lua/?.lua"
local idle = require("naive.backends.idle")

t.it("keeps the original expiry when another conversation finishes", function()
  local timers, evicted = {}, {}
  naive.after = function(ms, callback)
    t.eq(300000, ms)
    local id = #timers + 1
    timers[id] = callback
    return function()
      timers[id] = false
    end
  end
  local conversations = {}
  local function retire()
    idle.retire(conversations, function(conv)
      return not conv.busy
    end, function(conv)
      conversations[conv.used] = nil
      evicted[#evicted + 1] = conv.used
    end)
  end

  for i = 1, 5 do
    conversations[i] = { used = i }
    retire()
  end
  t.eq({ 1 }, evicted)
  t.eq(false, timers[1])
  t.eq(5, #timers)
  conversations[2].busy = true
  retire()
  t.eq(false, timers[2])
  timers[3]()
  t.eq({ 1, 3 }, evicted)
  conversations[2].busy = false
  retire()
  timers[6]()
  t.eq({ 1, 3, 2 }, evicted)
end)
