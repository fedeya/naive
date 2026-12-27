local app = naive.headless.new { width = 121, height = 24 }
app:open("/work/splits")
app:lua([[
  naive.g.hide_sidebar = true
  naive.transcript.spinner = { interval = 100, frames = { "◜", "◝", "◞", "◟" } }
]])
app:submit("First question")
app:lua([[naive.sessions.create { cwd = "/work/splits" }]])
app:submit("Second question")
app:lua([[naive.windows.open(naive.sessions.list({ id = 1 })[1].conversation, { split = "right" })]])
app:feed("<Esc>")

local frames = { ["◜"] = 0, ["◝"] = 1, ["◞"] = 2, ["◟"] = 3 }
local function footers()
  local found, words = {}, {}
  for x, y, symbol in app:cells() do
    local side = x < 60 and 1 or 2
    if frames[symbol] then
      found[side] = frames[symbol]
    end
    words[y] = words[y] or {}
    words[y][x] = symbol
  end
  for y, row in pairs(words) do
    for side = 1, 2 do
      local text, first = "", side == 1 and 0 or 61
      for x = first, first + 59 do
        text = text .. (row[x] or "")
      end
      local at = text:find("interrupt", 1, true)
      if at then
        found["stop" .. side] = { first + utf8.len(text:sub(1, at - 1)), y }
      end
    end
  end
  return found
end
local function both(label)
  local now = footers()
  assert(now[1] and now[2], label .. ": a working split has no spinner\n" .. app:screen())
  assert(now.stop1 and now.stop2, label .. ": a working split has no interrupt action\n" .. app:screen())
  return now
end

both("two working splits")
for _, keys in ipairs { "<C-k>", "<C-h>", "<C-l>", "<C-h>" } do
  app:feed(keys)
  both("after " .. keys)
end
local first = app:inspect().session
app:feed("<C-l>")
assert(app:inspect().session ~= first, "the splits show two sessions")

local seen = { {}, {} }
for _ = 1, 12 do
  app:wait(60)
  local now = both("animation")
  for side = 1, 2 do
    seen[side][now[side]] = true
  end
end
for side = 1, 2 do
  local count = 0
  for _ in pairs(seen[side]) do
    count = count + 1
  end
  assert(count >= 3, ("the spinner of split %d stays on %d frames"):format(side, count))
end

app:feed("<C-h>")
local left = app:inspect().session
app:feed("<C-l>")
app:click(table.unpack(both("before stopping").stop1))
app:wait(20)
app:lua(([[
  for _, session in ipairs(naive.sessions.list()) do
    local expected = session.id == %d and "interrupted" or "working"
    assert(session.status == expected, session.id .. " is " .. session.status)
  end
]]):format(left))
local now = footers()
assert(not now[1] and now[2], "only the other split keeps working\n" .. app:screen())
