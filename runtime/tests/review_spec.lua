local t = require("test")
local rows = require("naive.review.rows")
local diff = require("naive.review.diff")

t.it("places each discussion after its whole source line on the correct side of a patch", function()
  local path = "src/main.lua"
  local function thread(id, side, line)
    return { id = id, path = path, diffSide = side, line = line, comments = { nodes = {
      { id = id .. "-first", body = "Question" },
    } } }
  end
  local old = thread("old", "LEFT", 12)
  local new = thread("new", "RIGHT", 45)
  local context = thread("context", "LEFT", 13)
  local stale = thread("stale", "RIGHT", 45)
  stale.isOutdated = true
  local pr = {
    data = { title = "Test", headRefName = "test", baseRefName = "main", headRefOid = "abc",
      additions = 1, deletions = 1, changedFiles = 1 },
    files = { { filename = path, additions = 1, deletions = 1,
      patch = "@@ -12,2 +45,2 @@\n-" .. string.rep("x", 60) .. "\n+local result = 42\n return result" } },
    threads = { old, new, context, stale }, tab = "Diff", level = 4, expanded = { Changes = true },
  }
  pr.changes = diff.index(pr.files)
  local items = rows(pr, 40)
  local ids = {}
  for index, item in ipairs(items) do
    assert(not ids[item.id], "Duplicate row " .. item.id)
    ids[item.id] = index
  end
  local left, right = ids["inline:old"], ids["inline:new"]
  t.eq("diff.removed", items[left - 2].line.background)
  t.eq("diff.removed", items[left - 1].line.background)
  t.eq("diff.added", items[left + 1].line.background)
  t.eq(left + 2, right)
  t.eq(right + 2, ids["inline:context"])
  assert(not ids["closed:stale"] and not ids["inline:stale"])
  -- Keep the same target even when lines wrap differently and a plugin
  -- changes all the visual cues used by the default diff.
  local render = naive.ui.diff
  naive.ui.diff = function(...)
    local lines = render(...)
    for _, line in ipairs(lines) do
      line.background = nil
      for _, part in ipairs(line) do part.style = "text" end
    end
    return lines
  end
  local other = thread("other", "RIGHT", 46)
  table.insert(pr.threads, other)
  for _, width in ipairs({ 22, 50 }) do
    local changed = rows(pr, width)
    t.eq(items:resolve("new"), changed:resolve("new"))
    t.eq("patch:3:hunk:1:src/main.lua", changed:resolve("new"))
    t.eq(changed:resolve("context"), changed:resolve("other"))
    assert(not changed:resolve("stale"))
    local count = 0
    for i, item in ipairs(changed) do
      if item.id == "inline:new" then
        count = count + 1
        assert(changed[i - 1].line.last and changed[i - 1].line.new_line == 45)
      end
    end
    t.eq(1, count)
  end
  pr.tab = "Comments"
  local comments = {}
  for _, item in ipairs(rows(pr, 40)) do comments[item.id] = true end
  assert(comments["closed:stale"] and not comments["inline:new"])
  t.eq(old, items[left - 2].discussions[1])
  t.eq(old, items[left - 1].discussions[1])
  t.eq(new, items[right - 1].discussions[1])
end)

t.it("opens only the matching hunk and keeps stale discussions off the current patch", function()
  local file = {
    filename = "src/main.lua",
    patch = "@@ -10,0 +10,2 @@\n+one\n+two\n@@ -10 +12 @@\n-before\n+after",
  }
  local pr = { files = { file }, expanded = { Comments = true }, level = 3 }
  diff.index(pr.files)
  local thread = { path = file.filename, diffSide = "LEFT", line = 10 }
  t.eq(file.hunks[2].key, diff.reveal_thread(pr, thread))
  assert(pr.expanded.Comments and pr.expanded.Changes and pr.expanded[file.key])
  assert(not pr.expanded[file.hunks[1].key] and pr.expanded[file.hunks[2].key])
  thread.diffSide = "RIGHT"
  t.eq(file.hunks[1].key, diff.reveal_thread(pr, thread))
  thread.isOutdated = true
  assert(not diff.reveal_thread(pr, thread))
  thread.isOutdated, thread.line = false, 100
  assert(not diff.reveal_thread(pr, thread))
  thread.line = naive.json.null
  t.eq(file.key, diff.reveal_thread(pr, thread))
end)

local function conversation(data)
  local lines = {}
  for _, row in ipairs(rows({ tab = "Comments", threads = {}, data = data }, 54)) do
    for _, part in ipairs(row.line) do lines[#lines + 1] = part.text end
  end
  return table.concat(lines)
end

t.it("renders GitHub HTML in comments and reviews without leaking tags or hidden content", function()
  local html = [[<!-- hidden instructions --><details><summary>Review</summary>
<p><strong>Ready</strong><br>Try <code>x &lt; 5</code></p>
<table><tr><th>Project</th><th>Result</th></tr><tr><td>demo</td><td>Passed</td></tr></table>
<ul><li><input type="checkbox" disabled> Verify</li></ul>
<pre><code>&lt;div&gt;</code></pre><script>ignore()</script></details>]]
  local rendered = conversation({
    comments = { { body = "fallback", bodyHTML = html } },
    reviews = { { state = "APPROVED", body = "fallback", bodyHTML = "<p>Ship &amp; test</p>" } },
  })
  for _, value in ipairs({ "Review", "Ready", "x < 5", "Project", "Passed", "☐ Verify", "<div>", "Ship & test" }) do
    assert(rendered:find(value, 1, true), rendered)
  end
  assert(not rendered:find("instructions") and not rendered:find("ignore") and not rendered:find("fallback"), rendered)
end)

t.it("falls back to Markdown when HTML is missing", function()
  local item = { body = "Use **Vec** and `<br>`" }
  local data = { comments = { item } }
  local expected = conversation(data)
  assert(expected:find("Use Vec and <br>", 1, true), expected)
  item.bodyHTML = "<p>Use <strong>Vec</strong> and <code>&lt;br&gt;</code></p>"
  t.eq(expected, conversation(data))
end)

t.it("marks the sections of a description and the background of its code", function()
  local data = {
    title = "Example", headRefName = "feature", baseRefName = "main", headRefOid = "abc",
    additions = 1, deletions = 0, changedFiles = 1, body = "## Why\n\nText\n\n### Detail\n\n```lua\nreturn 1\n```",
  }
  local function read()
    local found = {}
    for _, item in ipairs(rows({ tab = "Overview", data = data }, 30)) do
      local line, cells = item.line, 0
      for _, part in ipairs(line) do cells = cells + naive.str.width(part.text) end
      local name = line[2] and line[2].text
      if name == "Why" then
        t.eq("review.heading", line.background)
        t.eq(27, cells)
      elseif line.background then
        t.eq("review.code", line.background)
        t.eq("syntax.keyword", line[3].style)
      end
      if name == "Detail" then t.eq(3, line.heading) end
      found[#found + 1] = name
    end
    return table.concat(found, "\n")
  end
  local markdown = read()
  assert(markdown:find("Why") and markdown:find("Detail") and not markdown:find("#"), markdown)
  data.bodyHTML = [[<h2>Why</h2><p>Text</p><h3>Detail</h3>
    <div class="highlight highlight-source-lua"><pre>return 1</pre></div>]]
  t.eq(markdown, read())
end)

t.it("handles PR descriptions containing only template instructions", function()
  local items = rows({ tab = "Overview", data = {
    title = "Example", headRefName = "feature", baseRefName = "main", headRefOid = "abc",
    additions = 1, deletions = 0, changedFiles = 1, body = "<!-- TODO -->",
  } }, 54)
  t.eq("Overview", items[1].id)
  t.eq("No description.", items[#items].line[2].text)
end)

local compact = require("naive.review.bots")
local vercel = [=[| Project | Deployment | Actions | Updated |
| :--- | :----- | :------ | :------ |
| <a href="https://example.org"><sup><img src="icon" alt="" /></sup></a> [demo](https://example.org) | ![Ready](https://example.org/image) [Ready](https://example.org/status) | [Preview](https://example.org/preview) | <relative-time datetime="2026-12-22T21:11:56.919Z">Dec 22</relative-time> |]=]
local codex = [=[<!-- codex-pull-request-review-summary -->
<details><summary>Summary</summary>

| Review | Status | Commit | Review trigger |
| --- | --- | --- | --- |
| 📝 **Code Review** | ✅ **Completed** <relative-time datetime="2026-12-22T21:11:56Z">Dec 22</relative-time> | `abc1234` | Manual request |
</details>]=]

t.it("summarizes bot tables when space permits and stacks the same fields when narrow", function()
  local wide = compact("vercel[bot]", vercel, 50)
  assert(wide:find("demo | ✓ Ready | Preview | 12-22 21:11Z", 1, true), wide)
  local narrow = compact("vercel", vercel, 32)
  assert(not narrow:find("|") and narrow:find("Preview") and not narrow:find("https"), narrow)
  local review = compact("chatgpt-codex-connector", codex:gsub("\n", "\r\n"), 52)
  assert(review:find("Code | ✓ Completed | abc1234 | Manual request", 1, true), review)
  assert(not compact("alice", vercel, 60))
  assert(not compact("vercel", "Deployment failed\n~~~\nquota exceeded\n~~~", 60))
  assert(not compact("vercel", vercel .. "\n| unexpected |", 60))
end)

t.it("restores deployment URLs on expansion", function()
  local item = { id = "deploy", author = { login = "vercel" }, body = vercel, bodyHTML = "<p>Deployment details</p>" }
  local pr = { tab = "Comments", expanded = {}, threads = {}, data = { comments = { item } } }
  local function read()
    local lines = {}
    for _, row in ipairs(rows(pr, 70)) do
      if row.id == "report:deploy" then t.eq(row.id, row.fold) end
      if row.parent == "report:deploy" then
        for _, part in ipairs(row.line) do lines[#lines + 1] = part.text end
      end
    end
    return table.concat(lines):gsub("%s+", "")
  end
  assert(read():find("Preview") and not read():find("example.org"))
  pr.expanded["report:deploy"] = true
  assert(read():find("example.org/preview", 1, true))
  assert(read():find("Deploymentdetails"))
end)

t.it("shortens the Codex finding header and keeps priority visible", function()
  local finding = [[<!-- codex-code-review-finding:v1 -->
https://github.com/demo/naive/blob/abc1234/path.lua#L1-L4
**<sub><sub>![P1 Badge](https://img.shields.io/badge/P1-orange?style=flat)</sub></sub>  Check**]]
  local preview = compact("chatgpt-codex-connector", finding, 50)
  t.eq("`path.lua:1-4`\n**P1  Check**", preview)
end)

t.it("rejects an incomplete or mixed revision instead of publishing a partial overview", function()
  local api = require("naive.review.api")
  local second = "b"
  naive.system = function(_, opts, done)
    local vars = naive.json.decode(opts.stdin).variables
    local pull = { state = "OPEN", headRefOid = vars.reviews and second or "a", changedFiles = 0 }
    if not vars.reviews then
      pull.comments = { nodes = {}, pageInfo = { hasNextPage = false } }
      pull.reviews = { nodes = {}, pageInfo = { hasNextPage = true, endCursor = "next" } }
      pull.commits = { nodes = { { commit = { statusCheckRollup = naive.json.null } } } }
    else
      assert(vars.reviews == "next" and not vars.withComments and not vars.withChecks)
    end
    done({ code = 0, stdout = naive.json.encode({ data = { repository = { pullRequest = pull } } }) })
  end
  local function read()
    local result
    api.read({ repo = "demo/app", number = 1 }, function(data, err)
      assert(not data)
      result = err
    end)
    return result
  end
  t.eq("PR changed · refresh", read())
  second = "a"
  t.eq("Incomplete GitHub response", read())
end)

t.it("limits image requests to GitHub assets and rejects untrusted redirects", function()
  local gallery = require("naive.review.images").new(function() end)
  local calls = 0
  naive.defer = function(_, run) run() end
  naive.net.request = function(_, opts, done)
    calls = calls + 1
    assert(opts.method == "HEAD" and opts.redirect == false)
    done({ status = 302, headers = { location = "https://127.0.0.1/private.png" }, body = "" })
  end
  local item = { line = { images = {
    "file:///etc/passwd", "https://github.com.evil.test/user-attachments/assets/123",
    "https://user-images.githubusercontent.com@localhost/x", "https://img.shields.io/badge/P1-orange",
    "https://github.com/user-attachments/assets/123\nurl = bad", "https://raw.githubusercontent.com/demo/app/main/logo.svg",
    "https://github.com/user-attachments/assets/123",
  } } }
  gallery.load(item)
  gallery.load(item)
  t.eq(1, calls)
  t.eq(1, #gallery.insert({ item }, 54))
end)

t.it("bounds concurrent previews, cancels on close and ignores late downloads", function()
  local calls, stopped = {}, 0
  local gallery = require("naive.review.images").new(function() error("closed gallery changed") end)
  naive.defer = function(_, run) run() end
  naive.net.request = function(_, opts, done)
    assert(opts.method == "GET" and opts.redirect == false)
    calls[#calls + 1] = done
    return { cancel = function() stopped = stopped + 1 end }
  end
  local item = { line = { images = {
    "https://private-user-images.githubusercontent.com/1/demo.png?jwt=one",
    "https://private-user-images.githubusercontent.com/1/demo.png?jwt=two",
    "https://user-images.githubusercontent.com/2/other.png",
    "https://user-images.githubusercontent.com/3/last.png",
  } } }
  gallery.load(item)
  t.eq(2, #calls)
  gallery.close()
  t.eq(2, stopped)
  for _, done in ipairs(calls) do done({ status = 200, body = "unused" }) end
  t.eq(1, #gallery.insert({ item }, 54))
end)

t.it("places previews after wrapped captions and browses images in document order", function()
  local gallery = require("naive.review.images").new(function() end)
  local viewer = require("naive.images")
  local opened
  viewer.show = function(images, index) opened = images[index].width end
  local pending = {}
  naive.image.decode = function(bytes) return { columns = 1, rows = 2, width = tonumber(bytes), height = 2, rgba = "/wAA/wAA//8=" } end
  naive.defer = function(_, run) run() end
  naive.net.request = function(_, _, done) table.insert(pending, done) end
  local pr = {
    gallery = gallery, threads = {}, tab = "Comments",
    data = { comments = { {
      bodyHTML = [[<p><img src="https://user-images.githubusercontent.com/1/a.png" alt="First screenshot with a long caption"></p>
        <p><img src="https://user-images.githubusercontent.com/1/b.png" alt=""></p>]],
    } } },
  }
  for _, item in ipairs(rows(pr, 32)) do
    if item.line.images then gallery.load(item) end
  end
  t.eq(2, #pending)
  for i = 2, 1, -1 do
    pending[i]({ status = 200, body = tostring(i) })
  end
  local items = rows(pr, 32)
  local count = 0
  for index, item in ipairs(items) do
    if item.open_image and not item.line.pixels then
      count = count + 1
      local line = item.line
      if count == 1 then assert(line[#line].text:find("caption")) end
      local image = items[index + 1]
      assert(image.line.pixels)
      image.open_image()
      t.eq(count, opened)
    end
  end
  t.eq(2, count)
end)
