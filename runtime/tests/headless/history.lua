local app = naive.headless.new { width = 133, height = 30, backend = "history" }
app:open("/work/demo")
app:lua([[
naive.g.hide_sidebar=true
function read()
 local w=naive.windows.current()
 return naive.ui.document_state("@window:"..w.id..":naive.history")
end
naive.transcript.on_click=function(value) opened=value end
]])
app:submit("Review the changes")
app:notify("tool", { id = "read", title = "Read  cache.rs", text = "needle in a stack" })
app:notify("append", { text = "See [report](https://example.org)." })
app:notify("finish", {})
app:submit("More")
app:notify("append", { text = ("more text\n"):rep(50) .. "live" })
app:feed("<Esc><C-k>G<C-w>v")
app:lua([[naive.windows.resize_cells("right",18)]])
app:feed("gg]iza")
app:lua([[
 assert(read().width==44)
 narrow=read().buffer
 top=read().top
]])
app:feed("vit")
app:lua("assert(read().anchor)")
app:notify("append", { text = " delta" })
app:resize(145, 30)
app:lua([[
 assert(read().anchor and read().top.item==top.item and not read().follow)
]])
app:feed("y")
app:lua(
  [[assert(naive.registers.get().text=="User: Review the changes\n\nAssistant: See [report](https://example.org).",naive.registers.get().text)]]
)
app:resize(133, 30)
app:feed("<C-h>")
app:lua("assert(read().width == 80 and read().follow and read().buffer == narrow)")
assert(app:screen():find("live delta", 1, true))
app:feed("gg")
assert(app:screen():find("▸ Read") and app:screen():find("▾ Read"))
app:feed("/needle<CR>")
app:lua([[assert(read().cursor.item:match("read/body$"))]])
app:feed("?Review<CR>nN")
app:lua([[assert(read().cursor.item=="1/item/0:")]])
local function find(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then
      return utf8.len(line:sub(1, at - 1)), y
    end
    y = y + 1
  end
  error(app:screen())
end
app:click(find("report"))
app:lua([[assert(opened=="https://example.org",tostring(opened))]])
local x, y = find("needle")
app:drag(x, y, x + 5, y)
app:wait(20)
assert(app:inspect().clipboard == "needle" and app:inspect().mode == "Normal")
app:feed("Gvit")
app:lua([[saved=naive.registers.get().text]])
app:notify("append", { text = " more" })
app:feed("y<Esc>")
app:lua([[assert(naive.registers.get().text==saved)]])
app:feed("ihello<Esc>")
app:lua([[assert(naive.sessions.draft(1)=="hello")]])
app:feed("u")
app:lua([[assert(naive.sessions.draft(1)=="")]])

app:notify("image", {
  name = "palette.png",
  base64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==",
})
app:feed("<C-k>G")
app:notify("append", { text = "!" })
app:click(find("▀"))
app:lua([[assert(opened:match("^image:"))]])

local wrap = naive.headless.new { width = 50, height = 20, backend = "history" }
wrap:open("/work/wrap")
wrap:lua([[
  naive.g.hide_sidebar = true
  function cursor()
    return naive.ui.document_state("@window:"..naive.windows.current().id..":naive.history").cursor
  end
]])
wrap:submit("Wrap")
wrap:notify("append", { text = ("word "):rep(17) .. "end\nnext line" })
wrap:feed("<Esc><C-k>gg}j")
wrap:lua([[assert(cursor().line=="1" and cursor().byte>0)]])
wrap:feed("kgj")
wrap:lua([[assert(cursor().line=="2")]])
wrap:feed("gkvjy")
wrap:lua([[local r=naive.registers.get() assert(r.kind=="character" and not r.text:find("next"))]])
wrap:feed("yj")
wrap:lua([[local r=naive.registers.get() assert(r.kind=="line" and r.text:find("next line"),r.kind)]])

local function shows(text)
  for _ = 1, 200 do
    if wrap:screen():find(text, 1, true) then
      return
    end
    wrap:wait(10)
  end
  error(wrap:screen())
end
wrap:feed("G")
wrap:notify("append", { text = "\n\n" .. (("abc "):rep(255) .. "\n\n"):rep(1026) .. "large tail" })
shows("large tail")
wrap:notify("append", { text = " more" })
wrap:resize(62, 20)
shows("large tail more")

local custom = naive.headless.new { width = 90, height = 20, backend = "history" }
custom:open("/work/links")
custom:lua([[
 naive.g.hide_sidebar=true
 naive.transcript.actions=function(kind,text)
   local first,last=text:find("#%d+")
   if first then return {{first=first,last=last,value=kind..text:sub(first,last)}} end
   return {}
 end
 naive.transcript.on_click=function(value) destination=value end
]])
custom:submit("Review\nsee #42")
custom:notify("append", { text = "Working on #43" })
local function issue(n)
  for x, y, s in custom:cells() do
    if s == "#" then
      n = n - 1
      if n == 0 then
        custom:click(x, y)
        return
      end
    end
  end
  error(custom:screen())
end
issue(1)
custom:lua([[assert(destination=="prompt#42",tostring(destination))]])
custom:notify("append", { text = " now" })
issue(2)
custom:lua([[assert(destination=="message#43",tostring(destination))]])

do
  local chat = naive.headless.new { width = 100, height = 32 }
  chat:open("/work/demo")
  chat:lua([[
    naive.g.hide_sidebar = true
    local reports = require("naive.reports")
    function report(i)
      local child = naive.sessions.list()[2 + i % 2]
      local p = reports.results { { title = "Check " .. i, agent = "codex", session = child.uuid,
        status = "completed", text = "Finding " .. i } }
      naive.sessions.follow_up(1, p.text, { origin = p.origin })
    end
  ]])
  chat:feed("<Esc>:set verbosity=summary<CR>i")
  chat:submit("Check both clients")
  chat:notify("reply", { session = 1, text = "Checking now." })
  for i = 1, 2 do
    chat:lua(([[naive.sessions.create { parent = 1, background = true, prompt = "Work", title = "Check %d",
      links = { ["naive:subagent"] = "spawn" } }]]):format(i))
  end
  for i = 1, 12 do
    chat:lua("report(" .. i .. ")")
    if i == 2 then
      chat:notify("task", { session = 1, id = 2, text = "Check again" })
    end
    chat:notify("reply", { session = 1, text = i == 12 and "All clear." or "Waiting " .. i })
  end
  local screen = chat:screen()
  assert(screen:find("12 agent updates") and screen:find("1 delegation"), screen)
  assert(select(2, screen:gsub("Worked", "")) == 1 and not screen:find("Waiting"), screen)
  assert(screen:find("Checking now.") and screen:find("All clear."), screen)
  chat:feed("<Esc><C-k>gg")
  chat:lua("naive.windows.set_turn(13)")
  chat:lua("assert(naive.windows.current().anchor_turn == 13)")
  chat:feed("yia")
  chat:lua([[assert(naive.registers.get().text=="All clear.", naive.registers.get().text)]])
  chat:feed("gg]iza")
  assert(chat:screen():find("Waiting 1"), chat:screen())
  chat:lua([[
    local p = require("naive.reports").message(naive.sessions.list()[2], "One more detail", false)
    naive.sessions.follow_up(1, p.text, { origin = p.origin })
  ]])
  chat:notify("reply", { session = 1, text = "Sync verified." })
  chat:feed("gg")
  screen = chat:screen()
  assert(screen:find("▾ Worked") and screen:find("13 agent updates") and screen:find("Waiting 1"), screen)
  chat:feed("]iza")
  screen = chat:screen()
  assert(screen:find("Sync verified.") and not screen:find("All clear."), screen)
  chat:submit("And the history?")
  chat:notify("reply", { session = 1, text = "It stays available." })
  chat:lua("report(14)")
  chat:notify("reply", { session = 1, text = "Checked again." })
  screen = chat:screen()
  assert(select(2, screen:gsub("Worked", "")) == 2, screen)
  assert(
    screen:find("Sync verified.") and screen:find("And the history?") and screen:find("It stays available."),
    screen
  )
  chat:feed("<Esc><C-k>gg/Finding 7<CR>")
  assert(chat:screen():find("Finding 7"), chat:screen())
  chat:feed("<CR>")
  assert(chat:inspect().session == 3, chat:screen())
end

local boxes = naive.headless.new { width = 70, height = 24 }
boxes:open("/work/boxes")
boxes:lua("naive.g.hide_sidebar = true")
for _, prompt in ipairs { "First", "Second" } do
  boxes:submit(prompt)
  boxes:notify("reply", { session = 1, text = "Answer" })
end
local grid, prompts = {}, {}
for x, y, symbol, _, bg in boxes:cells() do
  grid[y] = grid[y] or {}
  grid[y][x] = bg
  if symbol == "›" then
    assert(x == 2, boxes:screen())
    prompts[#prompts + 1] = y
  end
end
assert(#prompts == 2 and prompts[1] == 1, boxes:screen())
local panel, shade = grid[0][0], grid[1][1]
assert(panel ~= shade, boxes:screen())
for _, y in ipairs(prompts) do
  for row = y - 1, y + 1 do
    for x = 0, 69 do
      assert(grid[row][x] == ((x == 0 or x == 69) and panel or shade), x .. "," .. row .. "\n" .. boxes:screen())
    end
  end
  for x = 0, 69 do
    assert(grid[y + 2][x] == panel)
    if y > 1 then
      assert(grid[y - 2][x] == panel)
    end
  end
end
boxes:feed("<Esc><C-k>ggyy")
boxes:lua([[assert(naive.registers.get().text == "First", naive.registers.get().text)]])
boxes:feed("jjyy")
boxes:lua([[assert(naive.registers.get().text == "Second")]])
boxes:feed("kVjy")
boxes:lua([[assert(naive.registers.get().text == "Answer\nSecond", naive.registers.get().text)]])
local pages = naive.headless.new { width = 80, height = 18 }
pages:open("/work/pages")
pages:lua([[
  naive.g.hide_sidebar = true
  function page()
    return naive.ui.document_state("@window:" .. naive.windows.current().id .. ":naive.history")
  end
]])
for i = 1, 16 do
  pages:submit("Question " .. i)
  local topic = i % 4 == 0 and "Marker" or "Topic"
  pages:notify(
    "reply",
    { session = 1, text = "## " .. topic .. " " .. i .. "\n\n" .. ("Page " .. i .. " line\n"):rep(38) .. "End " .. i }
  )
end
pages:lua([[
  calls = 0
  local blocks = naive.buffers.markdown_blocks
  naive.buffers.markdown_blocks = function(...)
    calls = calls + 1
    return blocks(...)
  end
  naive.transcript.render = function(turn, view)
    return naive.transcript.views.full(turn, view)
  end
]])
pages:resize(78, 19)
pages:lua([[assert(calls > 0 and calls <= 2, calls)]])
assert(pages:screen():find("End 16"), pages:screen())
pages:feed("<Esc><C-k>gg")
assert(pages:screen():find("Question 1\n"), pages:screen())
pages:feed("vit")
pages:resize(64, 18)
pages:feed("y")
pages:lua([[assert(naive.registers.get().text:match("^User: Question 1\n\nAssistant: .*End 1$"))]])
pages:feed("/Marker<CR>")
pages:lua([[assert(page().cursor.item:match("^4/"),page().cursor.item)]])
pages:feed("n")
pages:lua([[assert(page().cursor.item:match("^8/"),page().cursor.item)]])
pages:feed("N")
pages:lua([[assert(page().cursor.item:match("^4/"),page().cursor.item)]])
pages:feed("?Topic 2<CR>yit")
pages:lua(
  [[assert(naive.registers.get().text:match("^User: Question 2\n\nAssistant: .*End 2$"),naive.registers.get().text)]]
)
pages:feed("yis")
pages:lua([[
  local text = naive.registers.get().text
  for i = 1, 16 do
    assert(text:find("User: Question " .. i .. "\n", 1, true), i)
  end
  assert(text:match("End 16$"))
]])
pages:feed("G")
assert(pages:screen():find("End 16"), pages:screen())
for _ = 1, 18 do
  pages:scroll(32, 6, "up")
end
assert(pages:screen():find("Page 15 line"), pages:screen())

local app = naive.headless.new { width = 70, height = 24, backend = "history" }
app:open("/work/cursorline")
app:lua("naive.g.hide_sidebar=true")
app:submit("Inspect")
app:notify("tool", { id = "read", title = "Read  cache.rs", text = "ignored" })
app:notify("append", { text = "Plain text\n\n```lua\nprint(42)\n```" })
app:notify("finish", {})
app:feed("<Esc><C-k>gg")
local active
for _, row in ipairs { 1, 4, 6, 8 } do
  local line, panel, prompt, code
  for x, y, _, _, bg in app:cells() do
    if x == 60 then
      if y == row then
        line = bg
      end
      if y == 3 then
        panel = bg
      end
      if y == 0 then
        prompt = bg
      end
      if y == 8 then
        code = bg
      end
    end
  end
  active = active or line
  assert(active and line == active and line ~= panel and line ~= prompt and (row == 8 or line ~= code))
  local screen = app:screen()
  for _, value in ipairs { "› Inspect", "▸ Read", "Plain text", "print(42)" } do
    assert(screen:find(value, 1, true), screen)
  end
  app:feed("j")
end

local function backgrounds()
  local rows = {}
  for x, y, _, _, bg in app:cells() do
    rows[y] = rows[y] or {}
    rows[y][x] = bg
  end
  return rows
end
app:feed("gg")
local focused = backgrounds()
app:feed("<C-j>")
app:lua("assert(not naive.ui.document_state('@window:' .. naive.windows.current().id .. ':naive.history').focused)")
local idle = backgrounds()
assert(focused[1][1] == active and focused[1][68] == active, "the line covers the prompt box and its margins")
assert(focused[1][0] == idle[1][0] and focused[1][69] == idle[1][69], "the line stays inside the prompt box")
for y = 0, 8 do
  assert(idle[y][60] ~= active, "no line without the focus on row " .. y)
end
assert(idle[1][60] == idle[0][60] and idle[1][1] == idle[0][1], "the prompt box returns")

local rules = naive.headless.new { width = 50, height = 24, backend = "history" }
rules:open("/work/rules")
rules:lua("naive.g.hide_sidebar = true")
rules:submit("Rules")
rules:notify("append", { text = "Before\n\n---\n\n> Quoted\n>\n> ---\n>\n> More\n\n- Item\n\n  ***\n\nAfter" })
for _, width in ipairs { 50, 34 } do
  rules:resize(width, 24)
  local color = rules:lua("=naive.ui.highlight.get('muted').fg"):match("#%x+")
  local bars = {}
  for x, y, symbol, fg in rules:cells() do
    if symbol == "─" then
      assert(fg == color, tostring(fg))
      local bar = bars[#bars]
      if not bar or bar.y ~= y then
        bar = { y = y, first = x, count = 0 }
        bars[#bars + 1] = bar
      end
      bar.count, bar.last = bar.count + 1, x
    end
  end
  assert(#bars == 3, rules:screen())
  for _, bar in ipairs(bars) do
    assert(bar.last == width - 3 and bar.count == bar.last - bar.first + 1, rules:screen())
  end
  assert(bars[1].first == 2 and bars[2].first == 4 and bars[3].first == 4, rules:screen())
end
rules:feed("<Esc><C-k>ggVGy")
rules:lua([[
  local text = naive.registers.get().text
  assert(text:find("Before", 1, true) and text:find("After", 1, true) and not text:find("─", 1, true), text)
]])

local links = naive.headless.new { width = 90, height = 24 }
links:open("/work/links")
links:lua([[
  naive.g.hide_sidebar = true
  opened = {}
  require("naive.links").register(function(link, pos)
    opened[#opened + 1] = link .. (pos and pos.line and (":" .. pos.line) or "")
    return true
  end)
]])
links:submit("Check src/main.rs:42 first")
links:notify("reply", {
  session = 1,
  text = "Read [the guide](https://example.org/guide) or visit https://example.org/plain today.\n\n- [x] See [checklist link](https://example.org/check)",
})
links:feed("<Esc><C-k>gg")
links:feed("gx")
assert(links:screen():find("No link under cursor", 1, true), links:screen())
links:feed("fsgx")
links:lua([[assert(opened[#opened] == "./src/main.rs:42", tostring(opened[#opened]))]])
links:feed("/the guide<CR>gx")
links:lua([[assert(opened[#opened] == "https://example.org/guide", tostring(opened[#opened]))]])
links:feed("/checklist link<CR>gx")
links:lua([[assert(opened[#opened] == "https://example.org/check", tostring(opened[#opened]))]])
links:feed("/https://example.org/plain<CR>viWgx")
links:lua([[assert(opened[#opened] == "https://example.org/plain", tostring(opened[#opened]))]])
links:lua([[assert(not naive.ui.document_state("@window:" .. naive.windows.current().id .. ":naive.history").anchor)]])
links:feed("<C-j>iOpen https://example.org/draft now<Esc>0fhgx")
links:lua([[assert(opened[#opened] == "https://example.org/draft", tostring(opened[#opened]))]])
links:feed("0gx")
assert(links:screen():find("No link under cursor", 1, true), links:screen())
