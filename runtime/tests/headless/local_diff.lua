local app = naive.headless.new { width = 151, height = 32 }
app:open("/work/demo")
app:lua([[
  local patch_v1 = table.concat({
    "diff --git a/src/auth.lua b/src/auth.lua",
    "index 1111111..2222222 100644",
    "--- a/src/auth.lua",
    "+++ b/src/auth.lua",
    "@@ -10,4 +10,5 @@ local function verify(token)",
    "   if not token then",
    "-    return false",
    "+    return nil, 'missing'",
    "+  end",
    "   return check(token)",
    "@@ -24,2 +25,3 @@ local function refresh(session)",
    "   session.exp = os.time() + 3600",
    "+  return session",
    " end",
    "diff --git a/src/cache.lua b/src/cache.lua",
    "index 3333333..4444444 100644",
    "--- a/src/cache.lua",
    "+++ b/src/cache.lua",
    "@@ -1,2 +1,3 @@",
    " local cache = {}",
    "+cache.ttl = 60",
    " return cache",
  }, "\n") .. "\n"

  local patch_v2 = table.concat({
    "diff --git a/src/auth.lua b/src/auth.lua",
    "index 1111111..5555555 100644",
    "--- a/src/auth.lua",
    "+++ b/src/auth.lua",
    "@@ -10,4 +10,5 @@ local function verify(token)",
    "   if not token then",
    "-    return false",
    "+    return nil, 'missing'",
    "+  end",
    "   return check(token)",
  }, "\n") .. "\n"

  _G.diff_calls = {}
  _G.applied_patches = {}
  _G.staged_patches = {}
  _G.unstaged_patches = {}
  _G.added_files = {}
  _G.editor_calls = {}
  _G.current_patch = patch_v1
  _G.staged_patch = ""
  _G.untracked_files = { "src/brand_new.lua" }
  _G.untracked_patches = {
    ["src/brand_new.lua"] = table.concat({
      "diff --git a/dev/null b/src/brand_new.lua",
      "new file mode 100644",
      "--- /dev/null",
      "+++ b/src/brand_new.lua",
      "@@ -0,0 +1,2 @@",
      "+local M = {}",
      "+return M",
    }, "\n") .. "\n",
  }

  local function has_arg(cmd, flag)
    for _, v in ipairs(cmd) do
      if v == flag then return true end
    end
    return false
  end

  naive.host.system = function(command, opts, done)
    _G.diff_calls[#_G.diff_calls + 1] = { command = command, opts = opts }
    local result = { code = 0, stdout = "", stderr = "" }
    if command[1] == "git" and command[2] == "rev-parse" then
      result.stdout = "/work/demo\n"
    elseif command[1] == "git" and command[2] == "symbolic-ref" then
      result.stdout = "origin/main\n"
    elseif command[1] == "git" and command[2] == "add" then
      _G.added_files[#_G.added_files + 1] = command[#command]
    elseif command[1] == "git" and command[2] == "apply" then
      if has_arg(command, "--cached") and has_arg(command, "-R") then
        _G.unstaged_patches[#_G.unstaged_patches + 1] = opts and opts.stdin or ""
      elseif has_arg(command, "--cached") then
        _G.staged_patches[#_G.staged_patches + 1] = opts and opts.stdin or ""
      else
        _G.applied_patches[#_G.applied_patches + 1] = opts and opts.stdin or ""
      end
    elseif command[1] == "git" and has_arg(command, "ls-files") then
      result.stdout = table.concat(_G.untracked_files, "\n") .. (#_G.untracked_files > 0 and "\n" or "")
    elseif command[1] == "git" and has_arg(command, "--no-index") then
      local path = command[#command]
      result.code = 1
      result.stdout = _G.untracked_patches[path] or ""
    elseif command[1] == "git" and has_arg(command, "--cached") then
      result.stdout = _G.staged_patch
    elseif command[1] == "git" then
      result.stdout = _G.current_patch
    end
    if done then
      naive.defer(0, function() done(result) end)
      return
    end
    return result
  end

  require("naive.editor").open = function(path, position, on)
    _G.editor_calls[#_G.editor_calls + 1] = { path = path, line = position and position.line, on = on }
    return true
  end
]])

local function contains(text)
  local screen = app:screen()
  assert(screen:find(text, 1, true), ("expected %q in:\n%s"):format(text, screen))
end

app:feed("<Esc>gd")
app:wait(40)
app:lua([[
  local tree = naive.tabs.tree()
  local group = assert(tree:group("context"))
  local split = tree:parent(group.key)
  assert(split.direction == "right" and split.children[2] == group)
  assert(tree:parent(naive.windows.current().group) == group)
]])
contains("Diff")
contains("unstaged")
contains("3 files")

app:feed("<C-w>z")
app:wait(20)
contains("▾ src")
local function find_in_screen(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then
      return utf8.len(line:sub(1, at - 1)), y
    end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end
local cx, cy = find_in_screen("cache.lua")
app:click(cx, cy)
app:wait(20)
app:lua([[
  local view = require("naive.diff").current()
  local st = naive.ui.document_state(view.id)
  assert(st.cursor.item == "file:src/cache.lua", tostring(st.cursor.item))
]])
app:feed("gg<C-w>z")
app:wait(20)

app:feed("]hjjza")
app:wait(20)
contains("return check(token)")
app:feed("gg")
app:wait(20)
contains("src/auth.lua")
contains("src/cache.lua")
contains("src/brand_new.lua")
contains("untracked")
contains("local function verify(token)")
assert(not app:screen():find("@@ -10,4 +10,5 @@", 1, true), "expected humanized hunk divider without raw @@")

app:feed("]h")
app:wait(20)
local hunk_yank_before = app:inspect().clipboard
app:feed("yih")
app:wait(20)
local yanked = app:inspect().clipboard
assert(yanked ~= hunk_yank_before and yanked:find("@@ -10,4 +10,5 @@", 1, true), tostring(yanked))

app:feed("jjj")
app:wait(20)
app:feed("c")
app:wait(20)
app:type("Use a structured error")
app:feed("<CR>")
app:wait(40)
contains("1 comment")
contains("You commented")
contains("Use a structured error")
contains("╭")
contains("╰")

app:feed("<Tab>")
app:wait(20)
contains("You commented · Use a structured error")
app:feed("<Tab>")
app:wait(20)
contains("├")

app:feed("e")
app:wait(20)
app:type(" here")
app:feed("<CR>")
app:wait(40)
contains("Use a structured error here")

app:feed("]f")
app:wait(20)
app:feed("]h")
app:wait(20)
app:feed("jjVjc")
app:wait(20)
app:type("Make TTL configurable")
app:feed("<CR>")
app:wait(40)
contains("2 comments")
contains("Make TTL configurable")

app:feed("gf")
app:wait(20)
app:lua([[
  assert(#_G.editor_calls == 1, "expected gf to open editor")
  assert(_G.editor_calls[1].path == "/work/demo/src/cache.lua", tostring(_G.editor_calls[1].path))
  assert(_G.editor_calls[1].line == 2, tostring(_G.editor_calls[1].line))
]])

app:feed("S")
app:wait(40)
app:lua([[
  local draft = naive.sessions.draft(1)
  assert(draft:find("Review feedback on local diff (unstaged):", 1, true), draft)
  assert(draft:find("src/auth.lua:11", 1, true), draft)
  assert(draft:find("Use a structured error here", 1, true), draft)
  assert(draft:find("src/cache.lua:2-3", 1, true), draft)
  assert(draft:find("Make TTL configurable", 1, true), draft)
  local turns = naive.sessions.turns(1, { last = 1 }) or {}
  assert(#turns == 0, "S must compose locally without auto-submitting")
]])

app:feed("Q")
app:wait(20)
contains("Quickfix is unavailable")

app:feed("<C-w>z")
app:wait(40)
contains("Files (3)")
app:feed("s")
app:wait(40)
local split_screen = app:screen()
assert(split_screen:find("return false", 1, true) and split_screen:find("return nil, 'missing'", 1, true), split_screen)
app:lua([[
  assert(require("naive.diff").current().layout == "split", "expected split layout")
]])
app:feed("s<C-w>z")
app:wait(40)

app:feed("m")
app:wait(40)
contains("1/3 reviewed")

app:feed("f")
app:wait(20)
contains("Changed files")
app:feed("<CR>")
app:wait(20)

app:feed("U")
app:wait(40)
app:lua([[
  assert(require("naive.diff").current().model.context == 12, "expected expanded context 12")
]])
app:feed("u")
app:wait(40)
app:lua([[
  assert(require("naive.diff").current().model.context == 3, "expected shrunk context 3")
]])

app:lua([[
  _G.untracked_files = {}
  _G.current_patch = table.concat({
    "diff --git a/src/auth.lua b/src/auth.lua",
    "index 1111111..5555555 100644",
    "--- a/src/auth.lua",
    "+++ b/src/auth.lua",
    "@@ -10,4 +10,5 @@ local function verify(token)",
    "   if not token then",
    "-    return false",
    "+    return nil, err_missing()",
    "+  end",
    "   return check(token)",
  }, "\n") .. "\n"
  naive.sessions.events.finished:emit { session = naive.sessions.list({ active = true })[1], outcome = "completed" }
]])
app:wait(60)
contains("Outdated comments")
contains("outdated")
contains("updated")

app:feed("]c")
app:wait(20)
app:feed("R")
app:wait(40)
contains("✓ Resolved")

app:feed("]c")
app:wait(20)
app:feed("d")
app:wait(40)

app:feed("]h")
app:wait(20)
app:feed("a")
app:wait(40)
app:lua([[
  assert(#_G.staged_patches == 1, "expected git apply --cached call")
  assert(_G.staged_patches[1]:find("--- a/src/auth.lua", 1, true), _G.staged_patches[1])
]])

app:feed("]h")
app:wait(20)
app:feed("x")
app:wait(20)
app:feed("<CR>")
app:wait(40)
app:lua([[
  assert(#_G.applied_patches == 1, "expected git apply -R call")
  assert(_G.applied_patches[1]:find("--- a/src/auth.lua", 1, true), _G.applied_patches[1])
  assert(_G.applied_patches[1]:find("@@ -10,4 +10,5 @@", 1, true), _G.applied_patches[1])
]])

app:feed("q")
app:wait(20)

app:feed("gd")
app:wait(40)
contains("✓ Resolved")

app:lua([[
  _G.staged_patch = table.concat({
    "diff --git a/src/auth.lua b/src/auth.lua",
    "index 1111111..5555555 100644",
    "--- a/src/auth.lua",
    "+++ b/src/auth.lua",
    "@@ -10,4 +10,5 @@ local function verify(token)",
    "   if not token then",
    "-    return false",
    "+    return nil, err_missing()",
    "+  end",
    "   return check(token)",
  }, "\n") .. "\n"
]])
app:feed("t")
app:wait(20)
app:feed("<Down><CR>")
app:wait(40)
app:lua([[
  assert(require("naive.diff").current().model.base == "--staged", "expected staged scope after t -> Down -> CR")
]])
app:feed("]h")
app:wait(20)
app:feed("a")
app:wait(40)
app:lua([[
  assert(#_G.unstaged_patches == 1, "expected git apply --cached -R call")
]])

app:feed("q")
app:wait(20)

app:lua([[ _G.current_patch = "" ]])
app:feed(":diff main<CR>")
app:wait(40)
contains("No changes since main.")
app:lua([[
  local last_diff
  for _, call in ipairs(_G.diff_calls) do
    if call.command[1] == "git" and call.command[4] == "diff" then
      last_diff = call
    end
  end
  assert(last_diff, "expected git diff invocation")
  assert(last_diff.command[#last_diff.command - 1] == "main", "expected :diff main to pass main ref")
  assert(last_diff.command[#last_diff.command - 2] == "--end-of-options")
  assert(last_diff.command[#last_diff.command - 3] == "--merge-base")
]])

app:feed("q")
app:lua([[
  tree = naive.tabs.tree()
  wins = naive.windows
  local goal = naive.resources.get_or_create {
    uri = "epic://demo",
    render = function() return naive.ui.text("Goal details") end,
  }
  naive.pack.add("naive.epic")
  wins.open(goal)
  function check_context(uri)
    local group = assert(tree:group("context"))
    local win = wins.current()
    assert(win.uri == uri, win.uri)
    assert(tree:parent(win.group) == group, "expected a direct context tab")
    assert(#group.children == 2, "expected just the Goal and one diff")
  end
]])
app:feed(":diff<CR>")
app:wait(40)
app:lua([[check_context("diff://unstaged")]])
app:feed("gt")
contains("Goal details")
app:lua([[
  check_context("epic://demo")
  assert(not require("naive.diff").current())
]])
app:feed("gT")
app:lua([[check_context("diff://unstaged")]])
app:feed("gt:diff<CR>")
app:lua([[check_context("diff://unstaged")]])
app:feed("gt:diff --staged<CR>")
app:wait(40)
app:lua([[check_context("diff://staged")]])
app:feed(":diff main<CR>")
app:wait(40)
app:lua([[
  check_context("diff://base/main")
  require("naive.diff").open("main", { tab = true })
]])
app:lua([[
  assert(tree:parent(wins.current().group) == tree.root and #tree.root.children == 2)
  require("naive.diff").open(nil, { split = "down" })
]])
app:lua([[
  local parent = tree:parent(wins.current().group)
  assert(parent.kind == "split" and parent.direction == "down")
]])

app:lua([[require("naive.diff").open(nil, { split = "right" })]])
app:lua([[
  local parent = tree:parent(wins.current().group)
  assert(parent.kind == "split" and parent.direction == "right")
]])

local plain = naive.headless.new()
plain:open("/work/demo")
plain:lua([[naive.display.remove_context()]])
plain:feed("<Esc>gd")
plain:lua([[
  local tree = naive.tabs.tree()
  local win = naive.windows.current()
  assert(win.uri == "diff://unstaged" and not tree:group("context"))
  assert(tree:parent(win.group).kind == "split")
]])

local routed = naive.headless.new()
routed:open("/work/routed")
routed:lua([[
  naive.display.register(function(request)
    if request.uri:match("^diff://") or request.uri == "review://notes" then
      return { group = "review", direction = "right" }
    end
  end)
  naive.windows.open(naive.resources.get_or_create {
    uri = "review://notes", render = function() return naive.ui.text("Review notes") end,
  })
]])
routed:feed("<Esc>:diff<CR>")
routed:lua([[original = naive.windows.current().id]])
routed:feed("gt:diff --staged<CR>")
routed:lua([[
  local win = naive.windows.current()
  assert(win.id == original and win.uri == "diff://staged" and win.tab_group == "review")
  assert(#naive.tabs.tree():group("review").children == 2)
]])
