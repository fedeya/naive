local app = naive.headless.new { width = 110, height = 28, backend = "history" }
app:open("/work/patch")
app:lua([[
  naive.g.hide_sidebar = true
  local diff = naive.ui.diff
  parsed, longest = 0, 0
  naive.ui.diff = function(text, width, opts)
    if width then
      parsed = parsed + 1
      longest = math.max(longest, #text)
    end
    return diff(text, width, opts)
  end
]])
app:submit("Review the patch")
local function edit(text)
  app:notify("tool", { id = "edit", kind = "edit", title = "Edit  main.go", status = "running", text = text })
  return app:screen()
end
local screen = edit("@@ -0,0 +1,10000 @@\n" .. ("+" .. ("x"):rep(28) .. "\n"):rep(10000))
assert(screen:find("… 9985 more lines", 1, true), screen)
local function counts()
  return app:lua("print(parsed,longest)")
end
local function measure()
  app:notify("append", { text = "reply " })
  app:begin_frame(false)
  app:end_frame()
  local before = counts()
  local times = {}
  for i = 1, 20 do
    app:begin_frame()
    app:notify("append", { text = "x" })
    local _, _, ms = app:end_frame()
    times[i] = ms
  end
  table.sort(times)
  print("300 KB running edit, median reply delta (ms)", times[10], "diff calls and max bytes", before, counts())
  assert(app:screen():find("reply " .. ("x"):rep(20), 1, true), app:screen())
  return before == counts()
end
local single = measure()
app:feed("<Esc><C-k><leader>wv")
app:lua([[naive.windows.resize_cells("right",10)]])
local split = measure()
assert(single and split, "unchanged preview was reparsed")
app:lua("assert(parsed > 0 and longest == 470, longest)")
assert(edit("+" .. ("界"):rep(100000)):find("+界", 1, true))
app:lua("assert(longest < 8192, longest)")
assert(edit("@@ -1 +1 @@\n-old\n+replacement"):find("+replacement", 1, true))
