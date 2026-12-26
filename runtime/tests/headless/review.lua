-- Real input, independent GitHub snapshots and delayed completions.
local app = naive.headless.new { width = 120, height = 36 }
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
  api.patch = function(_, oid, done) assert(oid == head); done(files()) end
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
  naive.keymap.after_setup(function(buffer)
    naive.keymap.set("n", "X", function(ctx) at = ctx.cursor.item end, { buffer = buffer })
  end)
  require("naive.review").open("https://github.com/demo/demo/pull/1")
]])
local function contains(text)
  assert(app:screen():find(text, 1, true), app:screen())
end

local function yank(keys, expected)
  app:feed(keys)
  local value = app:inspect().clipboard
  assert(value == expected, ("%q vs %q\n%s"):format(value, expected, app:screen()))
end

app:feed("Rgd")
app:lua("view = naive.windows.current().state; threads(1)")
contains("a b.lua")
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

-- Neither half of a no-op poll may invalidate a pending mapping.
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

-- A moved thread invalidates the reply, but preserves the typed text.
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
-- Changing order during a selection preserves a contiguous range by ID.
app:feed("z4gK3jVj")
app:lua('answer({ steps = { { title = "Other", files = {2} }, { title = "First", files = {1} } } })')
contains("Other")
app:lua('assert(view.document.buffer.key == "Reading" and naive.ui.cursor().anchor)')
yank("y", "-old\rfoo\n+new")
app:feed("ghj<CR>jjj<Tab>")
assert(not app:screen():find("old�foo", 1, true))
app:feed("<CR>")
contains("old�foo")
app:feed("za")
assert(not app:screen():find("old�foo", 1, true))
app:feed("<CR>")
contains("old�foo")
yank("jjjyih", first)

-- Running time is a display suffix and never part of the selected source.
app:feed("gsVj")
local before = app:screen()
app:lua("revision = view.document.buffer.revision")
app:wait(1100)
assert(before ~= app:screen(), before)
app:lua("assert(view.document.buffer.revision == revision and naive.ui.cursor().anchor)")
yank("y", "  CI results  ◷ 1 pending\n  ◷ Build test  in progress")

-- Refreshing the head only re-highlights the changed hunk. A stale
-- structured copy cannot silently read replacement bytes.
app:feed("gdgK")
app:lua("assert(naive.ui.cursor().anchor)")
app:feed("<Esc>z4gg3jV")
app:lua([[
  local selection = naive.ui.selection()
  assert(selection.text(selection.items) == "-old\rfoo", tostring(selection.text(selection.items)))
  hits = highlights
  head = "bbb"
  replacement = "@@ -1,2 +1,2 @@\n-old\1foo\n+new\n ctx"
  view.model.refresh()
  assert(not selection.text(selection.items))
]])
app:lua("threads(2)")
app:lua("assert(highlights == hits + 4 and not naive.ui.cursor().anchor)")
yank("z43jyy", "-old\1foo")

-- The same comparison fits both readers, including its full captions.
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
  naive.ui.image_rows = function(source, width, rows)
    local lines = fit(source, width, rows)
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
app:lua([[
  assert(opened == 3 and at:match("^image:"), at)
  original = at
  local doc = require("naive.review.document")
  local row = shared.targets[at]
  local state = first.state
  -- Revalidate a presented image against an unrelated title change. A
  -- different URL under the same caption cannot reuse that target.
  local fresh = { tab = "Overview", documents = {}, data = {}, gallery = state.gallery }
  for k, v in pairs(state.data) do fresh.data[k] = v end
  fresh.data.title = "Updated title"
  assert(doc.current(fresh, shared, row))
  fresh.data.bodyHTML = fresh.data.bodyHTML:gsub("c.png", "d.png")
  assert(not doc.current(fresh, shared, row))
  naive.windows.split("right")
]])
app:resize(180, 40)
app:feed("X")
app:lua([[
  assert(naive.windows.current().state.document == shared and at == "Overview")
  assert(widths[44] and widths[44] == 44)
  naive.windows.focus(first.id)
]])
app:feed("X")
app:lua("assert(at == original and shared.buffer.revision == version)")
app:resize(120, 36)
app:feed("<CR>X")
app:lua("assert(at == original and opened == 3 and shared.buffer.revision == version)")
