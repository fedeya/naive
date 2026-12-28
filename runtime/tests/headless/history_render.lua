local app = naive.headless.new { width = 92, height = 58, backend = "history" }
app:open("/work/render")
app:lua([[
 naive.g.hide_sidebar = true
 naive.transcript.formats.prompt = "markdown"
 naive.transcript.items.report = function()
   return {naive.ui.text("- Result\n\n---\n\n```rs\nlet report = 1;\n```", {key="body",format="markdown"})}
 end
]])
local missing = {}
local function check(ok, label)
  if not ok then
    missing[#missing + 1] = label
  end
end
local function shows(label)
  check(app:screen():find(label, 1, true), label)
end
shows("the terminal is dead.")
shows("yet here you are.")
app:submit("**Audit**")
app:notify(
  "append",
  { text = "See src/main.rs and https://example.com\n\n- outer\n  - inner\n\n> ```diff\n> -before\n> +after\n> ```" }
)
local function tool(id, kind, title, text, status)
  app:notify("tool", { id = id, kind = kind, title = title, text = text, status = status })
end
tool("report", "report", "Report", "")
tool("edit", "edit", "Edit  lib.rs", "@@ -1 +1 @@\n-old\n+new")
tool("empty", "command", "Empty", "")
tool("leaf", "thinking", "Thinking…", "", "running")
tool("live", "thinking", "Reasoning", "hidden\ninspect results\ncheck colors", "running")
tool("pending", "edit", "Pending", "@@ -0,0 +1,20 @@\n" .. ("+updated\n"):rep(20), "running")
app:feed("<Esc><C-k>gg]i<CR>]i<CR>]i")
shows("› Audit")
shows("• Result")
shows("────────")
shows("No output")
shows("· Thinking…")
shows(" │ inspect results")
shows(" ╰ check colors")
shows("… 5 more lines")
local screen = app:screen()
local _, count = screen:gsub("%+updated", "")
check(count == 15, "diff preview length")
local colors, underlined = {}, {}
for x, y, s, fg, bg, bold, italic, underline in app:cells() do
  if underline then
    underlined[#underlined + 1] = s
  end
  colors[y] = colors[y] or {}
  colors[y][x] = { fg = fg, bg = bg, bold = bold }
end
check(table.concat(underlined) == "src/main.rshttps://example.com", "underlines")
local function cell(label)
  local y = 0
  for line in (screen .. "\n"):gmatch("(.-)\n") do
    local i = line:find(label, 1, true)
    if i then
      return colors[y][utf8.len(line:sub(1, i - 1))]
    end
    y = y + 1
  end
  return {}
end
check(cell("◦").fg == cell("•").fg and cell("◦").fg ~= cell("inner").fg, "nested marker")
check(
  cell("-old").bg ~= cell("+new").bg and cell("-old").bg == cell("-before").bg and cell("+new").bg == cell("+after").bg,
  "diff backgrounds"
)
check(cell("▎").bg ~= cell("-before").bg and cell("▎").bg == cell("inner").bg, "quote outside code background")
check(cell("let report").bg ~= cell("Result").bg, "report code")
check(cell("▸ Pending").fg ~= cell("▾ Empty").fg, "status icon")
check(not screen:find("▸ ·", 1, true), "duplicate marker")
app:notify("finish", {})
app:submit("Second")
app:feed("<Esc><C-k>G:prevturn<CR>")
local function reading()
  return app:lua(
    [[local s=naive.ui.document_state("@window:"..naive.windows.current().id..":naive.history") print(s.cursor.item,s.anchor~=nil)]]
  )
end
check(reading():find("1/item", 1, true), "prevturn")
app:feed(":nextturn<CR>")
check(reading():find("2/item", 1, true), "nextturn")
app:feed(":selectturn<CR>")
check(reading():find("true"), "selectturn")
assert(#missing == 0, table.concat(missing, ", ") .. "\n" .. screen)

local tools = naive.headless.new { width = 76, height = 35, backend = "history" }
tools:open("/work/output")
tools:lua([[
  naive.g.hide_sidebar = true
  naive.transcript.bodies.pixel = function(_, v)
    if v.live_preview then saw_preview = true end
    return {format="image", thumbnail={columns=1, rows=1, rgba="/wAA/w=="}, columns=3, rows=2}
  end
]])
tools:submit("Output")
tools:notify("tool", {
  id = "grep",
  kind = "command",
  title = "Search  lib",
  data = { actions = { { type = "search" } } },
  text = "lib.rs:1:fn first() {}\n\nlib.rs:2:fn second() {}\n",
})
tools:notify("tool", {
  id = "code",
  kind = "command",
  title = "Read  lib.rs",
  data = { actions = { { type = "read", path = "lib.rs" } } },
  text = "let result = " .. ("x"):rep(90),
})
tools:notify("tool", { id = "image", kind = "pixel", title = "Chart", text = "Caption", status = "running" })
tools:feed("<Esc><C-k>gg]iza]iza]iza")
local output = tools:screen()
assert(
  output:find(" │ lib.rs\n   │    1  fn first() {}\n   │\n   │ lib.rs\n   ╰    2  fn second() {}", 1, true),
  output
)
assert(output:find(" ╰ let result = ", 1, true) and output:find(" │ xxx", 1, true), output)
assert(output:find(" │ ▀", 1, true) and output:find(" ╰ Caption", 1, true), output)
tools:lua("assert(saw_preview)")
local split = naive.headless.new { width = 133, height = 24, backend = "history" }
split:open("/work/splits")
split:lua("naive.g.hide_sidebar=true")
split:submit("Split")
split:notify("tool", { id = "separator", kind = "compaction", title = "Compacted", text = "" })
local title = "Build  cargo test --workspace --all-targets --features preview"
split:notify("tool", { id = "cmd", title = title, text = "ok", status = "running" })
split:feed("<Esc><C-k><leader>wv")
split:lua([[naive.windows.resize_cells("right",18)]])
local wide = split:screen()
assert(wide:find(title, 1, true), wide)
local _, separators = wide:gsub("Compacted", "")
assert(separators == 2, wide)

for _, view in ipairs { "summary", "compact" } do
  local panes = naive.headless.new { width = 155, height = 24, backend = "history" }
  panes:open("/work/" .. view)
  panes:lua("naive.g.hide_sidebar=true")
  panes:feed("<Esc>:set verbosity=" .. view .. "<CR>i")
  panes:submit("Split")
  panes:notify("tool", { id = "cmd", title = title, text = "ok", status = "running" })
  panes:feed("<Esc><C-k><leader>wv")
  panes:lua([[naive.windows.resize_cells("right",25)]])
  local headings = panes:screen()
  local _, folded = headings:gsub("1 tool call  Build", "")
  check(folded == 2 and headings:find("1 tool call  " .. title:gsub("  ", " "), 1, true), view .. " split heading")
end

local rows = naive.headless.new { width = 62, height = 32, backend = "history" }
rows:open("/work/guides")
rows:lua([[
  naive.g.hide_sidebar=true
  naive.transcript.items.report = function()
    return {naive.ui.text("> [!WARNING]\n> "..("wrapped words "):rep(7),{key="alert",format="markdown",guide="muted"})}
  end
]])
rows:submit("Inspect output")
local function output_item(id, kind, text, status)
  rows:notify("tool", { id = id, title = id, kind = kind, text = text, status = status })
end
output_item("First", "command", "one\ntwo\n")
output_item("Blank", "command", "\n")
output_item("Tabs", "edit", "@@ -1 +1 @@\n-\told\n+\tnew\n")
output_item("Failed", "edit", "@@ -1 +1 @@\n-removed\n+added\n", "failed")
output_item("Report", "report", "")
rows:feed("<Esc><C-k>gg]iza]iza]iza")
screen = rows:screen()
check(screen:find(" ╰ two", 1, true), "trailing newline")
check(screen:find(" ╰ No output", 1, true), "newline only")
colors = {}
for x, y, s, fg, bg in rows:cells() do
  colors[y] = colors[y] or {}
  colors[y][x] = { fg = fg, bg = bg }
end
local bars = {}
for x, y, s, fg in rows:cells() do
  if s == "▎" then
    check(colors[y][x - 2].fg ~= fg, "muted outer guide")
    bars[#bars + 1] = fg
  end
end
check(#bars >= 3 and bars[1] == bars[#bars], "alert continuation")
check(
  cell("-removed").bg ~= nil
    and cell("-removed").bg ~= cell("+added").bg
    and cell("-removed").bg == cell("old").bg
    and cell("+added").bg == cell("new").bg,
  "failed edit colors"
)
rows:feed("/new<CR>yy")
check(rows:lua([[print(naive.registers.get().text=="+\tnew")]]):find("true"), "patch tab")
assert(#missing == 0, table.concat(missing, ", ") .. "\n" .. screen)
