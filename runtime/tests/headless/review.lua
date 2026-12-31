local app = naive.headless.new { width = 151, height = 36 }
app:open("/work/review")
app:lua('naive.sessions.set_draft(1, "keep this draft")')
app:lua([[
  local api = require("naive.review.api")
  naive.notify = function(value) notice = value end
  local highlight = naive.syntax.highlight
  highlights = 0
  naive.syntax.highlight = function(...)
    highlights = highlights + 1
    return highlight(...)
  end
  local path = "a\nb.lua"
  head = "aaa"
  local started = os.date("!%Y-%m-%dT%H:%M:%SZ", os.time() - 10)
  api.read = function(_, done)
    done({ title = title or "Title\r\nreview", headRefName = "feature", baseRefName = "main", headRefOid = head,
      baseRefOid = "b", state = "OPEN", additions = 2, deletions = 1, changedFiles = 2,
      author = {login = "jo\nanna"},
      statusCheckRollup = { { id = "build", name = "Build\rtest", status = "IN_PROGRESS",
        startedAt = started } } })
  end
  api.stack = function(_, done) done({}) end
  local function files()
    return {
      { filename = path, additions = 1, deletions = 1,
        patch = replacement or "@@ -1,2 +1,2 @@\n-old\rfoo\n+new\n ctx" },
      { filename = "two.lua", additions = 1, deletions = 0,
        patch = "@@ -0,0 +1 @@\r\n+second\27\0" },
    }
  end
  api.files = function(_, done) done(files()) end
  api.commits = function(_, done) done({ { oid = head, messageHeadline = "Change\rsubject" } }) end
  api.patch = function(_, oid, done)
    assert(oid == head)
    local patch = files()
    patch[1].filename = "title"
    done(patch)
  end
  api.threads = function(_, done) delayed = done end
  function threads(line)
    local done = assert(delayed)
    delayed = nil
    done({{ id = "thread", path = path, viewerCanReply = true, line = line, diffSide = "RIGHT",
      comments = { nodes = { { id = "a", body = "A question", author = { login = "sam\rtest" } } } } }})
  end
  api.reply = function() error("unexpected reply") end
  api.write = function() error("unexpected write") end
  naive.agent.ask = function()
    return naive.task.wait(function(done) answer = done end)
  end
  naive.buffers.after_setup(function(buffer)
    naive.keymap.set("n", "X", function(ctx) at = ctx.cursor.item end, { buffer = buffer })
  end)
  require("naive.review").open("https://github.com/demo/demo/pull/1")
]])
local function contains(text)
  assert(app:screen():find(text, 1, true), app:screen())
end

local function yank(keys, expected)
  app:feed(keys)
  app:wait(20)
  local value = app:inspect().clipboard
  assert(value == expected, ("%q vs %q\n%s"):format(value, expected, app:screen()))
end

app:feed("Rgd")
app:lua("view = naive.windows.current().state; threads(1)")
contains("a b.lua")
contains("old\u{fffd}foo")
contains("second\u{fffd}\u{fffd}")
app:feed("gb")
contains("review")
app:feed("gdz4")
contains("old�foo")
contains("second��")
local first = "@@ -1,2 +1,2 @@\n-old\rfoo\n+new\n ctx"
local second = "@@ -0,0 +1 @@\r\n+second\27\0"
yank("3jyih", first)
yank("gg3jVGy", first:sub(first:find("\n") + 1) .. "\n" .. second)
yank("ggVGy", first .. "\n" .. second)
yank("gg4jj<Tab>ggVGy", first .. "\n" .. second)
yank("gg4j0viwy", "new")

app:lua("doc = view.document; revision = doc.buffer.revision; hits = highlights")
local function poll()
  app:lua("view.model.refresh()")
  app:lua("threads(1)")
  app:lua("assert(doc == view.document and revision == doc.buffer.revision and hits == highlights)")
end
app:feed("gg]")
poll()
app:feed("cX")
app:lua('assert(at == "hunk:1,1:a\\nb.lua", at)')
app:lua('title = "Unrelated title update"')
app:feed("jjg")
poll()
app:feed("cX")
app:lua('assert(at == "thread:thread", at)')
contains("A question")
contains("− old")
contains("+ new")
app:feed("jj<CR>X")
app:lua('assert(at == "patch:R1:hunk:1,1:a\\nb.lua", at)')
app:feed("gc<Tab>")
assert(not app:screen():find("A question") and not app:screen():find("+ new", 1, true), app:screen())
app:feed("za")
contains("+ new")

app:feed("rrecover me")
app:lua("view.model.refresh(); threads(2)")
app:feed("<CR>")
app:lua([[
  assert(notice:find("Reply saved", 1, true), notice)
  assert(naive.sessions.draft(1) == "keep this draft")
]])
assert(app:inspect().clipboard == "new")
app:feed(":review<CR>Recover reply<CR>")
app:wait(30)
contains("recover me")
app:feed("<Esc>gdX")
app:lua([[
  assert(at == "patch:R2:hunk:1,1:a\nb.lua", at)
  assert(doc.buffer.revision > revision and hits == highlights)
]])
app:feed("z4gK3jVj")
app:lua('answer({ steps = { { title = "Other", files = {2} }, { title = "First", files = {1} } } })')
contains("Other")
app:lua('assert(view.document.buffer.key == "Reading" and naive.ui.cursor().anchor)')
yank("y", "-old\rfoo\n+new")
app:feed("ghj<CR>")
app:lua('assert(view.document.targets["commit:aaa:title"] and view.document.targets["commit:aaa:file:title"])')
app:feed("jjj<Tab>")
assert(not app:screen():find("old�foo", 1, true))
app:feed("<CR>")
contains("old�foo")
app:feed("za")
assert(not app:screen():find("old�foo", 1, true))
app:feed("<CR>")
contains("old�foo")
yank("jjjyih", first)

app:feed("gsVj")
local before = app:screen()
app:lua("revision = view.document.buffer.revision")
app:wait(1100)
assert(before ~= app:screen(), before)
app:lua("assert(view.document.buffer.revision == revision and naive.ui.cursor().anchor)")
yank("y", "  CI results  ◷ 1 pending\n  ◷ Build test  in progress")

app:feed("gdgK")
app:lua("assert(naive.ui.cursor().anchor)")
app:feed("<Esc>z4gg3jV")
app:lua([[
  local selection
  assert(naive.ui.document_action(naive.ui.cursor().list,function(c) selection=c.reader end))
  assert(selection:copy() == "-old\rfoo", tostring(selection:copy()))
  hits = highlights
  head = "bbb"
  replacement = "@@ -1,2 +1,2 @@\n-old\1foo\n+new\n ctx"
  view.model.refresh()
  assert(not selection:copy())
]])
app:lua("threads(2)")
app:lua("assert(highlights == hits + 3 and not naive.ui.cursor().anchor)")
yank("z43jyy", "-old\1foo")

app:feed("q")
app:wait(20)
contains("keep this draft")
app:lua([[
  local api = require("naive.review.api")
  api.read = function(_, done)
    done({ title = "Screenshots", headRefName = "feature", baseRefName = "main", headRefOid = "test",
      baseRefOid = "main", state = "OPEN", additions = 0, deletions = 0, changedFiles = 0,
      bodyHTML = '<table><thead><tr><th>Before</th><th>After</th></tr></thead><tr>'
        .. '<td><img src="https://user-images.githubusercontent.com/1/a.png" alt="First screenshot with a very long caption that must remain visible"></td>'
        .. '<td><img src="https://user-images.githubusercontent.com/1/b.png" alt="Second screenshot with a different caption that must stay readable"></td>'
        .. '</tr></table><p><img src="https://user-images.githubusercontent.com/1/c.png" alt="Full width"></p>' })
  end
  api.threads = function(_, done) done({}) end
  naive.net.request = function(_, _, done) done({ status = 200, body = "test" }) end
  naive.image.decode = function()
    return { width = 1600, height = 300, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
  end
  local fit = naive.ui.image_rows
  widths = {}
  naive.ui.image_rows = function(source, width, rows, cell)
    local lines = fit(source, width, rows, cell)
    widths[width] = lines[1].width
    return lines
  end
  require("naive.images").show = function(_, n) opened = n end
  require("naive.review").open("https://github.com/demo/demo/pull/2")
]])
app:feed("R")
app:wait(50)
contains("Before: First screenshot")
contains("remain visible")
contains("After: Second screenshot")
contains("stay readable")
contains("Full width")
app:lua([[
  assert(widths[59] == 59)
  first = naive.windows.current()
  shared = first.state.document
  version = shared.buffer.revision
]])
app:feed("G<CR>X")
yank("yy", "Full width")
yank("ggyy", "Screenshots")
yank("Gvy", "Full width")
app:feed("kX")
app:lua('assert(not at:match("^image:"))')
app:feed("jX")
app:lua([[
  assert(opened == 3 and at:match("^image:"), at)
  original = at
  local doc = require("naive.review.document")
  local row = shared.targets[at]
  local sample, cells = naive.ui.image_rows, {}
  naive.ui.image_rows = function(source, width, rows, cell)
    cells[#cells+1] = cell and cell.width.."x"..cell.height or "text"
    return sample(source, width, rows, cell)
  end
  local text = row.fit(51)
  local cell = {width=9, height=18}
  local first_fit = row.fit(51,cell)
  cell.width = 10
  row.fit(51,cell)
  cell.height = 24
  row.fit(51,cell)
  assert(row.fit(51,{width=9,height=18}) == first_fit and row.fit(51) == text)
  assert(table.concat(cells,",") == "text,9x18,10x18,10x24")
  naive.ui.image_rows = sample
  local state = first.state
  local fresh = { tab = "Overview", documents = {}, data = {}, gallery = state.gallery }
  for k, v in pairs(state.data) do fresh.data[k] = v end
  fresh.data.title = "Updated title"
  assert(doc.current(fresh, shared, row))
  fresh.data.bodyHTML = fresh.data.bodyHTML:gsub("c.png", "d.png")
  assert(not doc.current(fresh, shared, row))
  naive.windows.split("right")
]])
app:resize(211, 40)
app:feed("X")
app:lua([[
  assert(naive.windows.current().state.document == shared and at == "Overview")
  assert(widths[44] and widths[44] == 44)
  naive.windows.focus(first.id)
]])
app:feed("X")
app:lua("assert(at == original and shared.buffer.revision == version)")
app:resize(151, 36)
app:feed("<CR>X")
app:lua("assert(at == original and opened == 3 and shared.buffer.revision == version)")

do
  local activity = naive.headless.new { width = 120, height = 32 }
  activity:lua("naive.g.hide_sidebar = true")
  activity:open("/work/activity")
  activity:lua([[
    local api = require("naive.review.api")
    local now = os.time()
    local function date(minutes) return os.date("!%Y-%m-%dT%H:%M:%SZ", now - minutes * 60 - 10) end
    api.read = function(_, done)
      done({ title = "Activity", headRefName = "topic", baseRefName = "main", headRefOid = "abc",
        baseRefOid = "def", state = "OPEN", additions = 1, deletions = 0, changedFiles = 1,
        author = { login = "maya" }, createdAt = date(3000), updatedAt = date(8),
        comments = { { id = "a", body = "Earlier", createdAt = date(12) }, { id = "b", body = "Latest", createdAt = date(1) } },
        reviews = { { id = "r", state = "APPROVED", submittedAt = date(8) } } })
    end
    api.stack = function(_, done) done({}) end
    api.files = function(_, done) done({}) end
    api.threads = function(_, done)
      done({ { id = "t", path = "src/main.lua", comments = { nodes = {
        { id = "root", body = "Question", createdAt = date(80) },
        { id = "reply", author = { login = "maya" }, body = "Answer", createdAt = date(5) },
      } } } })
    end
    require("naive.review").open("https://github.com/example/demo/pull/38")
  ]])
  activity:feed("R")
  activity:resize(30, 32)
  assert(activity:screen():find("│ Activity", 1, true), activity:screen())
  activity:feed("<C-w>z")
  assert(activity:screen():gsub("%s+", " "):find("@maya opened 2d ago Updated 8m ago"), activity:screen())
  activity:resize(120, 32)
  activity:feed("<C-w>z")
  activity:feed("gcgg")
  assert(activity:screen():find("Newest first.*Latest.*Question.*Answer.*Approved.*Earlier"), activity:screen())
  assert(activity:screen():find("╭─▾ @ghost  1m ago", 1, true), activity:screen())
  assert(activity:screen():find("├─ @ghost  1h ago.*Question.*╰──.*↳╭── @maya  5m ago.*Answer.*╰──"), activity:screen())
  assert(not activity:screen():find("@ghost  Comment", 1, true), activity:screen())
  activity:feed("jjyy")
  activity:wait(20)
  assert(activity:inspect().clipboard == "Latest", activity:screen())
  activity:feed("<Tab>jza")
  local folded = activity:screen()
  assert(not folded:find("Latest") and not folded:find("Question") and not folded:find("Answer"), folded)
  assert(not folded:find("├") and not folded:find("↳"), folded)
  assert(folded:find("Last reply 5m ago") and folded:find("Earlier"), folded)
  activity:feed("<C-w>z")
  activity:resize(40, 14)
  local narrow = activity:screen()
  assert(narrow:find("src/main.lua  Open", 1, true) and not narrow:find("Last reply"), narrow)
  activity:feed("za")
  assert(activity:screen():find("Question.*╰──.*↳╭── @maya.*Answer"), activity:screen())
end

do
  local bot = naive.headless.new { width = 120, height = 32 }
  bot:open("/work/reports")
  bot:lua([==[
local vercel = [=[| Project | Deployment | Actions | Updated |
| :--- | :----- | :------ | :------ |
| <a href="https://example.org"><sup><img src="icon" alt="" /></sup></a> [demo](https://example.org) | ![Ready](https://example.org/image) [Ready](https://example.org/status) | [Preview](https://example.org/preview) | <relative-time datetime="2026-12-22T21:11:56.919Z">Dec 22</relative-time> |]=]
local codex = [=[<!-- codex-pull-request-review-summary -->
<details><summary>Summary</summary>

| Review | Status | Commit | Review trigger |
| --- | --- | --- | --- |
| 📝 **Code Review** | ✅ **Completed** <relative-time datetime="2026-12-22T21:11:56Z">Dec 22</relative-time> | `abc1234` | Manual request |
</details>]=]
local api = require("naive.review.api")
api.read = function(_,done)
  done({ title = "Refresh dashboard builds", headRefName = "feature", baseRefName = "main", headRefOid = "abc1234",
    baseRefOid = "abc", state = "OPEN", additions = 1, deletions = 0, changedFiles = 1,
    comments = {
      { id = "deploy", author = {login = "vercel"}, body = vercel, bodyHTML = "<p>Deployment details</p>", createdAt = "2026-12-22T21:11:56Z" },
      { id = "checks", author = {login = "chatgpt-codex-connector"}, body = codex, bodyHTML = "<p>Review details</p>", createdAt = "2026-12-22T21:12:56Z" },
    } })
end
api.stack = function(_,done) done({}) end
api.files = function(_,done) done({}) end
api.threads = function(_,done) done({}) end

require("naive.links").open = function(url) opened = url end
naive.buffers.after_setup(function(buffer)
  naive.keymap.set("n", "X", function(ctx) at = ctx.cursor.item end, {buffer = buffer})
end)
require("naive.review").open("https://github.com/example/demo/pull/37")
]==])
  local function folded()
    local screen = bot:screen()
    assert(screen:find("Project: demo", 1, true) and screen:find("Status: ✓ Completed", 1, true), screen)
    assert(not screen:find("| ---", 1, true) and not screen:find("Deployment details"), screen)
  end
  bot:feed("Rgcjj")
  folded()
  local function click_control(label)
    local y, target = 0
    for line in (bot:screen() .. "\n"):gmatch("(.-)\n") do
      if line:find(label, 1, true) then
        target = y
      end
      y = y + 1
    end
    bot:click(84, assert(target))
  end
  click_control("Show full comment")
  assert(bot:screen():find("Deployment details"), bot:screen())
  click_control("Show summary")
  folded()
  bot:resize(40, 30)
  folded()
  bot:feed("G4gkXV3gj")
  bot:lua([[
  assert(at == "comment:deploy:summary:1", at)
  first = naive.windows.current()
  snapshot = first.state.document
  first.state.model.refresh()
]])
  bot:resize(151, 44)
  bot:lua("naive.windows.split('right')")
  bot:feed("gcG<CR>")
  bot:lua("assert(naive.windows.current().state.document == snapshot)")
  local split = bot:screen()
  assert(select(2, split:gsub("Project: demo", "")) == 1, split)
  assert(select(2, split:gsub("Deployment details", "")) == 1, split)
  bot:feed("5gj<CR>yy")
  bot:lua('assert(opened == "https://example.org/preview", tostring(opened))')
  bot:wait(20)
  assert(bot:inspect().clipboard == "Preview  https://example.org/preview", bot:inspect().clipboard)
  bot:feed("<Tab>X")
  bot:lua('assert(at == "comment:deploy"); naive.windows.focus(first.id)')
  bot:feed("y")
  bot:wait(20)
  assert(
    bot:inspect().clipboard == "Project: demo\nDeployment: ✓ Ready\nActions: Preview\nUpdated: 12-22 21:11Z",
    bot:inspect().clipboard
  )
  bot:feed("zaX")
  bot:lua('assert(at == "comment:deploy")')
  assert(not bot:screen():find("Project: demo", 1, true) and not bot:screen():find("Deployment details"))
  bot:feed("za")
  folded()
  bot:feed("G<CR>")
  assert(bot:screen():find("Deployment details"), bot:screen())
  bot:feed("j<CR>")
  folded()
end

do
  local app = naive.headless.new { width = 120, height = 32 }
  app:open("/work/recovery")
  app:lua('naive.sessions.set_draft(1, "private session draft")')
  app:lua([[
  local api = require("naive.review.api")
  local review = require("naive.review")
  local drafts = require("naive.review.drafts")
  function menu()
    local items = {}
    drafts.menu(naive.windows.current().state, items)
    return items
  end
  function open(n, repo)
    review.open("https://github.com/" .. (repo or "demo/demo") .. "/pull/" .. (n or 3))
  end
  naive.notify = function(text)
    assert(not text:find("secret"), "notice exposed text")
    notice = text
  end
  head, line, allowed, prID = "aaa", 1, true, "node-3"
  holdRead = true
  api.read = function(_, done)
    function read(err)
      if err then return done(nil, err) end
      done({ id = prID, title = "Recovery", headRefName = "feature", baseRefName = "main", headRefOid = head,
        baseRefOid = "b", state = "OPEN", additions = 0, deletions = 0, changedFiles = 0 })
    end
    if not holdRead then read() end
  end
  api.files = function(_, done) done({}) end
  api.stack = function(_, done) done({}) end
  api.threads = function(_, done)
    function threads(err)
      if err then return done(nil, err) end
      done({{ id = "original", path = "a.lua", line = line, diffSide = "RIGHT",
        viewerCanReply = allowed, comments = {nodes = {{id = "a", body = "Original"}}}},
        { id = "other", path = "a.lua", line = 1, diffSide = "RIGHT",
        viewerCanReply = true, comments = {nodes = {{id = "b", body = "Other"}}}} })
    end
    if not holdThreads then threads() end
  end
  write, reply = api.write, api.reply
  sends = 0
  api.reply = function(id, body, done)
    assert(id == "original")
    sends, sent, finish = sends + 1, body, done
  end
  api.write = function(_, action, payload, done)
    assert(action == "comments" and not payload.thread)
    sends, sent, finish = sends + 1, payload.body, done
  end
  open()
]])
  local function has(text)
    assert(app:screen():find(text, 1, true), app:screen())
  end
  local function recover(kind)
    app:feed(":review<CR>Recover " .. kind .. "<CR>")
    app:wait(30)
  end
  local function reopen()
    app:lua("open()")
    app:feed("Rgcj")
    has("Original")
  end
  app:feed("Rgd")
  has("Loading pull request")
  app:lua('read("Synthetic failure")')
  has("Could not load pull request")
  assert(not app:screen():find("Loading pull request"))
  app:lua("holdRead = false")
  app:feed("R")
  has("Files (0)")
  app:feed("gcjrsecret reply<CR>q")
  app:lua('assert(sends == 1); finish("secret reply"); finish("duplicate callback")')
  reopen()
  app:lua('assert(#menu() == 1 and notice:find("Reply saved"))')
  recover("reply")
  has("secret reply")
  app:feed("s")
  has("Enter sends")
  has("secret reply")
  app:lua("assert(sends == 1)")
  app:feed("<CR>")
  app:lua('assert(sends == 2 and sent == "secret reply" and #menu() == 0)')
  app:feed("q")
  reopen()
  app:lua('finish("secret reply"); assert(#menu() == 1)')
  recover("reply")
  app:feed("s<CR>")
  app:lua('assert(sends == 3); finish(); finish("late"); assert(#menu() == 0)')
  app:wait(30)

  app:lua("holdThreads = true")
  app:feed("Rrsecret pending<CR>")
  app:lua([[
  assert(sends == 3)
  threads()
  threads()
  assert(sends == 3)
]])
  app:wait(30)
  app:lua('assert(sends == 4 and sent == "secret pending"); finish()')
  app:wait(30)
  app:feed("rsecret moved<CR>")
  app:lua("line = 2; threads()")
  app:wait(30)
  app:lua("assert(sends == 4 and #menu() == 1)")
  recover("reply")
  app:feed("s")
  app:lua('assert(sends == 4 and notice:find("unavailable"))')
  recover("reply")
  app:feed("y")
  assert(app:inspect().clipboard == "secret moved")
  app:lua("holdThreads = false; line = 1; allowed = false")
  app:feed("R")
  recover("reply")
  app:feed("s")
  app:lua('assert(sends == 4 and notice:find("unavailable")); allowed = true')
  app:feed("R")
  recover("reply")
  app:feed("s")
  app:lua('head = "bbb"; naive.windows.current().state.model.refresh()')
  app:feed("<CR>")
  app:lua("assert(sends == 4 and #menu() == 1)")

  app:feed("csecret comment")
  app:lua("holdRead = true; naive.windows.current().state.model.refresh()")
  app:feed("<CR>")
  app:lua("assert(sends == 4 and #menu() == 2); holdRead = false; read()")
  recover("comment")
  has("secret comment")
  app:feed("s<CR>q")
  app:lua('assert(sends == 5 and sent == "secret comment"); finish("secret comment")')
  app:lua("open(4)")
  app:feed("R")
  app:lua("assert(#menu() == 0)")
  app:feed("q")
  app:lua('open(3, "other/repo")')
  app:feed("R")
  app:lua("assert(#menu() == 0)")
  app:feed("q")
  app:lua('open(3, "Demo/DEMO")')
  app:feed("Rgcj")
  app:lua("assert(#menu() == 2); stale = menu()[1][2]")
  recover("reply")
  app:feed("e<C-u><CR>")
  app:lua('assert(#menu() == 1); stale(); assert(menu()[1][1]:find("comment"))')
  recover("comment")
  has("secret comment")
  app:lua('prID = "replacement"; naive.windows.current().state.model.refresh()')
  app:feed("s")
  app:lua('assert(sends == 5 and notice:find("unavailable")); prID = "node-3"')
  app:feed("R")
  recover("comment")
  app:feed("s<CR>")
  app:lua([[
  assert(sends == 6 and sent == "secret comment")
  finish()
  assert(#menu() == 0 and naive.sessions.draft(1) == "private session draft")
]])
  assert(app:inspect().clipboard == "secret moved")
  app:wait(30)
  app:lua("holdThreads = true")
  app:feed("Rrsecret cancelled<CR>q")
  app:lua("threads(); assert(sends == 6); holdThreads = false")
  app:wait(30)
  reopen()
  app:lua("assert(#menu() == 1)")
  recover("reply")
  has("secret cancelled")
  app:feed("e<C-u><CR>")

  app:lua("holdThreads = true")
  app:feed("Rrsecret closing<CR>")
  app:lua("naive.windows.close(); old = threads; old(); old(); holdThreads = false")
  app:wait(30)
  reopen()
  app:lua("old(); assert(sends == 6 and #menu() == 1)")
  recover("reply")
  has("secret closing")
  app:feed("e<C-u><CR>")

  app:lua('sibling = naive.windows.current().id; naive.windows.split("down")')
  app:lua("holdThreads = true")
  app:feed("Rgcjrsecret split<CR>")
  app:lua("naive.windows.close(); threads(); threads()")
  app:wait(30)
  app:lua([[
  assert(naive.windows.current().id == sibling)
  assert(sends == 6 and #menu() == 1 and not naive.windows.current().state.writing)
  naive.windows.split("down")
]])
  app:feed("Rgcj")
  recover("reply")
  app:feed("s<CR>")
  app:lua("naive.windows.close(sibling); old(); threads(); threads(); assert(sends == 6)")
  app:wait(30)
  app:lua([[
  assert(sends == 7 and sent == "secret split")
  holdThreads = false
  threads()
  finish()
  finish("secret duplicate")
  assert(#menu() == 0 and not naive.windows.current().state.writing)
]])
  app:wait(30)

  app:lua([[
  local api = require("naive.review.api")
  api.write, api.reply = write, reply
  auth, requests = 0, 0
  naive.system = function(argv, _, done)
    assert(argv[1] == "gh" and argv[2] == "auth" and argv[3] == "token")
    auth = auth + 1
    done({code = online and 0 or 1, stdout = "secret-token", stderr = "secret error"})
  end
  naive.net.request = function(_, opts, done)
    requests = requests + 1
    done({status = 500, body = naive.json.encode({message = "Sign in to GitHub with gh auth login " .. opts.body})})
  end
]])
  for _, key in ipairs { "c", "r" } do
    app:feed(key .. "secret offline<CR>")
    app:wait(30)
    app:lua('assert(requests == 0 and notice:find("Sign in to GitHub with gh auth login", 1, true), notice)')
  end
  app:lua("assert(auth == 2 and #menu() == 2); online = true")
  for _, key in ipairs { "c", "r" } do
    app:feed(key .. "secret body<CR>")
    app:wait(30)
    app:lua('assert(notice:find("Delivery unconfirmed · check GitHub", 1, true), notice)')
  end
  app:lua("assert(auth == 4 and requests == 2 and #menu() == 4)")
end

do
  local preview = naive.headless.new { width = 120, height = 32, cell = { 9, 18 } }
  preview:open("/work/discard")
  preview:lua([[
    local api = require("naive.review.api")
    local url = "https://user-images.githubusercontent.com/1/preview.png"
    api.read = function(_, done)
      done({ title = "Preview", state = "OPEN", headRefName = "topic", baseRefName = "main",
        headRefOid = "a", baseRefOid = "b", additions = 0, deletions = 0, changedFiles = 0,
        bodyHTML = '<p><img src="' .. url .. '" alt="Caption"></p>' })
    end
    api.stack = function(_, done) done({}) end
    api.threads = function(_, done) done({}) end
    gets = 0
    naive.net.request = function(target, opts, done)
      assert(target == url and opts.method == "GET")
      gets = gets + 1
      done({ status = 200, body = "preview" })
    end
    naive.image.decode = function(body)
      assert(body == "preview")
      return { width = 2, height = 1, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
    end
    require("naive.images").show = function(_, n) opened = n end
    local doc = require("naive.review.document")
    local mount = doc.mount
    doc.mount = function(pr)
      local node = mount(pr)
      local decorate = node.decorate
      node.decorate = function(pos, ...)
        if pr.document.targets[pos.item].line.images and not publish then
          if discarded then return end
          decorate(pos, ...)
          discarded = true
          error("discard-after-caption")
        end
        return decorate(pos, ...)
      end
      return node
    end
    require("naive.review").open("https://github.com/demo/demo/pull/4")
  ]])
  local ok, err = pcall(function()
    preview:feed("R")
    preview:wait(50)
  end)
  assert(not ok and tostring(err):find("discard-after-caption", 1, true), tostring(err))
  preview:lua('naive.notify("Resume")')
  preview:wait(50)
  preview:lua("assert(discarded and gets == 0, gets); publish = true")
  preview:feed("R")
  preview:wait(50)
  preview:feed("G<CR>")
  preview:lua("assert(gets == 1 and opened == 1, gets)")
end

do
  local preview = naive.headless.new { width = 120, height = 24, cell = { 9, 18 } }
  preview:open("/work/hidden")
  preview:lua([[
    local api = require("naive.review.api")
    local url = "https://user-images.githubusercontent.com/1/hidden.png"
    api.read = function(_, done)
      done({ title = "Visible title", state = "OPEN", headRefName = "topic", baseRefName = "main",
        headRefOid = "a", baseRefOid = "b", additions = 0, deletions = 0, changedFiles = 0,
        bodyHTML = ("<p>Details</p>"):rep(60) .. '<p><img src="' .. url .. '" alt="Hidden"></p>' })
    end
    api.stack = function(_, done) done({}) end
    api.threads = function(_, done) done({}) end
    gets = 0
    naive.net.request = function(target, _, done)
      assert(target == url)
      gets = gets + 1
      done({ status = 404 })
    end
    require("naive.review").open("https://github.com/demo/demo/pull/5")
  ]])
  preview:wait(50)
  assert(preview:screen():find("Visible title", 1, true), preview:screen())
  preview:lua("assert(gets == 0, gets)")
  preview:feed("G")
  preview:wait(50)
  preview:lua("assert(gets == 1, gets)")
end

do
  local fences = naive.headless.new { width = 151, height = 36 }
  fences:open("/work/fences")
  fences:lua([[
    local api = require("naive.review.api")
    api.read = function(pr, done)
      model = pr
      done({ title = "Fences", state = "OPEN", headRefName = "topic", baseRefName = "main",
        headRefOid = "a", baseRefOid = "b", additions = 0, deletions = 0, changedFiles = 0,
        bodyHTML = '<pre lang="latecard">alpha</pre>' })
    end
    api.stack = function(_, done) done({}) end
    api.threads = function(_, done) done({}) end
    require("naive.review").open("https://github.com/demo/demo/pull/5")
  ]])
  fences:wait(50)
  assert(fences:screen():find("alpha", 1, true), fences:screen())
  fences:lua([[
    local initial = model.documents.Overview
    naive.markdown.register("latecard", function(text) return { lines = { "Rendered " .. text } } end)
    assert(model.documents.Overview ~= initial)
  ]])
  fences:wait(50)
  assert(fences:screen():find("Rendered alpha", 1, true), fences:screen())
  fences:feed("q")
  fences:wait(50)
  fences:lua([[
    assert(model.scope.closed)
    local last = assert(model.documents.Overview)
    naive.markdown.register("latecard")
    assert(model.documents.Overview == last)
  ]])
end
