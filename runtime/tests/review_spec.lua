local t = require("test")
local rows = require("naive.review.rows")
local diff = require("naive.review.diff")
local run_action, run_timers
naive.keymap.set("n", "W", function()
  if run_action then run_action() end
end)
naive.keymap.set("n", "Y", function()
  local ready = run_timers
  run_timers = {}
  for _, done in ipairs(ready) do done() end
end)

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
  diff.index(pr.files)
  local items = rows(pr, 40)
  local ids = {}
  for index, item in ipairs(items) do
    assert(not ids[item.id], "Duplicate row " .. item.id)
    ids[item.id] = index
  end
  local left, right = ids["inline:old"], ids["inline:new"]
  t.eq(61, #items[left - 1].source.text)
  t.eq("diff.removed", items[left - 1].line.background)
  t.eq("diff.added", items[right - 1].line.background)
  t.eq(left + 5, right)
  t.eq(right + 5, ids["inline:context"])
  assert(not ids["thread:stale"] and not ids["inline:stale"])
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
    t.eq("patch:R45:hunk:12,45:src/main.lua", changed:resolve("new"))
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
  assert(comments["thread:stale"] and not comments["inline:new"])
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
    if row.line.prefix then lines[#lines + 1] = row.line.prefix end
    for i, part in ipairs(row.line) do
      if not row.line.indent or i > 2 then lines[#lines + 1] = part.display or part.text end
    end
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
  rendered = rendered:gsub("%s+", " ")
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

t.it("keeps PR opening and latest activity in one logical byline", function()
  local now = os.time()
  local function date(minutes) return os.date("!%Y-%m-%dT%H:%M:%SZ", now - minutes * 60 - 10) end
  local data = {
    title = "Search", headRefName = "feature", baseRefName = "main", headRefOid = "abc",
    additions = 1, deletions = 0, changedFiles = 1, author = { login = "maya" },
    state = "OPEN", createdAt = date(3000), updatedAt = date(8),
  }
  local function read(columns)
    local lines = {}
    for _, row in ipairs(rows({ data = data, tab = "Overview" }, columns)) do
      local line = ""
      for _, part in ipairs(row.line) do line = line .. part.text end
      lines[#lines + 1] = line
    end
    return table.concat(lines, "\n")
  end
  assert(read(70):find("@maya opened 2d ago +Updated 8m ago"))
  t.eq(read(70), read(30))
  data.updatedAt = data.createdAt
  assert(not read(70):find("Updated"))
  data.state, data.closedAt = "CLOSED", date(80)
  assert(read(70):find("Closed 1h ago"))
  data.state, data.mergedAt = "MERGED", date(10)
  assert(read(70):find("Merged 10m ago") and not read(70):find("Closed"))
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
        t.eq(4, cells)
      elseif line.background then
        t.eq("review.code", line.background)
        t.eq("syntax.keyword", line[2].style)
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

t.it("interleaves discussions by latest activity and groups bodies under their headers", function()
  local now = os.time()
  local function date(minutes) return os.date("!%Y-%m-%dT%H:%M:%SZ", now - minutes * 60 - 10) end
  local pr = {
    tab = "Comments", expanded = {}, threads = {
      { id = "t", path = "src/main.lua", comments = { nodes = {
        { id = "root", body = "Question", createdAt = date(80) },
        { id = "reply", body = "Answer", createdAt = date(5) },
      } } },
    },
    data = {
      comments = { { id = "a", body = "Earlier", createdAt = date(12) }, { id = "b", body = "Latest", createdAt = date(1) } },
      reviews = { { id = "r", state = "APPROVED", submittedAt = date(8) } },
    },
  }
  local function read()
    local ids, lines = {}, {}
    for i, row in ipairs(rows(pr, 42)) do
      ids[row.id] = i
      for _, part in ipairs(row.line) do lines[#lines + 1] = part.text end
    end
    return ids, table.concat(lines)
  end
  local ids, body = read()
  assert(body:find("1m ago") and body:find("5m ago") and body:find("1h ago"), body)
  assert(ids["comment:b"] < ids["thread:t"] and ids["thread:t"] < ids["comment:r"])
  assert(ids["comment:r"] < ids["comment:a"] and body:find("Question.*Answer"))
  local items = rows(pr)
  t.eq("comment:b", items[ids["comment:b"]].fold)
  t.eq("comment:b", items[ids["comment:b"] + 1].parent)
  t.eq("thread:t", items[ids["thread:t"]].fold)
  for i = ids["thread:t"] + 1, ids["comment:r"] - 1 do t.eq("thread:t", items[i].parent) end
  assert(not items[ids["comment:r"]].fold)
  pr.threads[1].comments.nodes[3] = { id = "last", body = "Newest reply", createdAt = date(0) }
  ids, body = read()
  assert(ids["thread:t"] < ids["comment:b"] and body:find("Question.*Answer.*Newest reply"))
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

t.it("produces logical tables for recognized bot reports", function()
  local summary, links = compact("vercel[bot]", vercel)
  assert(summary:find("demo | ✓ Ready | Preview | 12-22 21:11Z", 1, true), summary)
  t.eq("https://example.org/preview", links[3].url)
  local review = compact("chatgpt-codex-connector", codex:gsub("\n", "\r\n"))
  assert(review:find("Code | ✓ Completed | abc1234 | Manual request", 1, true), review)
  assert(not compact("alice", vercel, 60))
  assert(not compact("vercel", "Deployment failed\n~~~\nquota exceeded\n~~~", 60))
  assert(not compact("vercel", vercel .. "\n| unexpected |", 60))
end)

t.it("restores deployment URLs on expansion", function()
  local item = { id = "deploy", author = { login = "vercel" }, body = vercel, bodyHTML = "<p>Deployment details</p>" }
  local pr = { tab = "Comments", expanded = {}, threads = {}, data = { comments = { item } } }
  local preview, full = {}, {}
  for _, row in ipairs(rows(pr)) do
    if row.id == "comment:deploy" then t.eq(row.id, row.fold) end
    if row.parent == "comment:deploy" then
      local fields = {}
      for i = 3, #row.line do fields[#fields + 1] = row.line[i].text end
      local target = row.full and full or preview
      target[#target + 1] = table.concat(fields)
    end
  end
  t.eq({ "Project: demo", "Deployment: ✓ Ready", "Actions: Preview", "Updated: 12-22 21:11Z", "Show full comment" }, preview)
  t.eq("Show summary", full[1])
  local expanded = table.concat(full)
  assert(expanded:find("example.org/preview", 1, true) and expanded:find("Deployment details", 1, true))
end)

t.it("shortens the Codex finding header and keeps priority visible", function()
  local finding = [[<!-- codex-code-review-finding:v1 -->
https://github.com/demo/naive/blob/abc1234/path.lua#L1-L4
**<sub><sub>![P1 Badge](https://img.shields.io/badge/P1-orange?style=flat)</sub></sub>  Check**]]
  local preview = compact("chatgpt-codex-connector", finding, 50)
  t.eq("`path.lua:1-4`\n**P1  Check**", preview)
end)

local origin = "https://api.github.com/"
local timeout = "error sending request · operation timed out"

local function sign_in()
  local defer = naive.defer
  naive.defer = function(ms, ...)
    if ms ~= 60000 then return defer(ms, ...) end
  end
  naive.system = function(argv, _, done)
    if not done then return end
    t.eq({ "gh", "auth", "token", "--hostname", "github.com" }, argv)
    done({ code = 0, stdout = "test-token\n" })
  end
end

t.it("keeps file pages on the API host and discards partial results on failure", function()
  local api = require("naive.review.api")
  sign_in()
  local page, result, fail = 0
  naive.net.request = function(url, opts, done)
    page = page + 1
    t.eq(origin .. "repos/demo/app/pulls/1/files?per_page=100&page=" .. page, url)
    t.eq("GET", opts.method)
    t.eq(false, opts.redirect)
    t.eq("Bearer test-token", opts.headers.Authorization)
    if page == 1 then
      done({ status = 200, headers = { link = '<https://example.org/>; rel="next"' }, body = '[{"filename":"a"}]' })
    elseif fail then
      done({ status = 403, body = '{"message":"Access denied"}' })
    else
      done({ status = 200, headers = {}, body = '[{"filename":"b"}]' })
    end
  end
  local function read(files, err) result = files or err end
  local pr = { repo = "demo/app", number = 1 }
  api.files(pr, read)
  t.eq({ { filename = "a" }, { filename = "b" } }, result)
  fail, page = true, 0
  api.files(pr, read)
  t.eq("Access denied", result)
end)

t.it("shares credentials for reads, refreshes rejected tokens and checks the account before a write", function()
  local api = require("naive.review.api")
  local pr = { repo = "demo/app", number = 1 }
  local tokens, calls, expire = 0, {}
  naive.defer = function(ms, run)
    t.eq(60000, ms)
    expire = run
  end
  naive.system = function(_, _, done)
    tokens = tokens + 1
    done({ code = 0, stdout = "token" .. tokens .. "\n" })
  end
  naive.net.request = function(_, opts, done)
    calls[#calls + 1] = opts.headers.Authorization
    if #calls == 2 or opts.method == "POST" then return done({ status = 401, body = '{"message":"Expired"}' }) end
    done({ status = 200, body = "[]", headers = {} })
  end
  local function files(items, err) assert(items, err) end
  api.files(pr, files)
  api.files(pr, files)
  expire()
  api.files(pr, files)
  api.write(pr, "comments", { body = "Hello" }, function(err) t.eq("Expired", err) end)
  t.eq({ "Bearer token1", "Bearer token1", "Bearer token2", "Bearer token3", "Bearer token4" }, calls)
end)

t.it("stops before HTTP if gh cannot supply a credential", function()
  naive.system = function(_, _, done) done({ code = 1, stdout = "sensitive", stderr = "sensitive" }) end
  naive.net.request = function() error("Unexpected HTTP request") end
  local failure
  require("naive.review.api").files({ repo = "demo/app", number = 1 }, function(_, err) failure = err end)
  t.eq("Sign in to GitHub with gh auth login", failure)
end)

t.it("retries the same GitHub query once after a transport timeout", function()
  local api = require("naive.review.api")
  local retry, request, result
  naive.defer = function(ms, run)
    assert(ms > 0 and not retry)
    retry = run
  end
  sign_in()
  naive.net.request = function(url, opts, done)
    t.eq(origin .. "graphql", url)
    t.eq("POST", opts.method)
    t.eq("application/json", opts.headers["Content-Type"])
    if not request then
      request = opts.body
      return done({ error = timeout })
    end
    t.eq(request, opts.body)
    done({ status = 200, headers = {}, body = '{"data":{"repository":{"pullRequest":{"headRefOid":"abc"}}}}' })
  end
  api.activity({ repo = "demo/app", number = 1 }, function(pull, err)
    assert(not result and not err, err)
    result = pull.headRefOid
  end)
  assert(retry and not result)
  retry()
  t.eq("abc", result)
end)

t.it("bounds REST retries and never repeats writes or certificate failures", function()
  local api = require("naive.review.api")
  local pr = { repo = "demo/app", number = 1 }
  local calls, message, errors = 0, timeout, {}
  naive.defer = function(_, run)
    t.eq(1, calls)
    run()
  end
  sign_in()
  naive.net.request = function(_, _, done)
    calls = calls + 1
    done({ error = message })
  end
  local function failed(err) errors[#errors + 1] = err end
  local function files(_, err) failed(err) end
  api.files(pr, files)
  t.eq(2, calls)
  api.reply("thread", "Hello", failed)
  api.write(pr, "comments", { body = "Hello" }, failed)
  message = "tls: failed to verify certificate"
  api.files(pr, files)
  t.eq(5, calls)
  t.eq({ timeout, timeout, timeout, message }, errors)
end)

t.it("requires a successful rollup and a passing check before merging", function()
  local checks = require("naive.review.checks")
  local function result(state, ...)
    return checks.collect({ checkState = state, statusCheckRollup = { ... } })
  end
  local pass = { conclusion = "SUCCESS" }
  local skip = { conclusion = "SKIPPED" }
  assert(not result("SUCCESS").passed)
  assert(not result("SUCCESS", skip).passed)
  assert(not result("PENDING", pass).passed)
  assert(not result("SUCCESS", pass, { status = "IN_PROGRESS" }).passed)
  assert(result("FAILURE", pass).failed)
  assert(result("SUCCESS", pass, { state = "ERROR" }).failed)
  assert(result("SUCCESS", pass, skip, { state = "SUCCESS" }).passed)
end)

t.it("rejects an incomplete or mixed revision instead of publishing a partial overview", function()
  local api = require("naive.review.api")
  local second, wrong_tip = "b", false
  sign_in()
  naive.net.request = function(_, opts, done)
    local vars = naive.json.decode(opts.body).variables
    local pull = { state = "OPEN", headRefOid = vars.reviews and second or "a", changedFiles = 0 }
    if not vars.reviews then
      pull.comments = { nodes = {}, pageInfo = { hasNextPage = false } }
      pull.reviews = { nodes = {}, pageInfo = { hasNextPage = true, endCursor = "next" } }
      pull.commits = { nodes = { { commit = {
        oid = "old", statusCheckRollup = wrong_tip and { state = "SUCCESS" } or naive.json.null,
      } } } }
    else
      assert(vars.reviews == "next" and not vars.withComments and not vars.withChecks)
    end
    done({ status = 200, headers = {}, body = naive.json.encode({ data = { repository = { pullRequest = pull } } }) })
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
  wrong_tip = true
  t.eq("PR changed · refresh", read())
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
    "https://github.com/user-attachments/assets/123\nurl = bad",
    "https://github.com/user-attachments/assets/123",
  } } }
  gallery.load(item)
  gallery.load(item)
  t.eq(1, calls)
  t.eq(1, #gallery.insert({ item }, 54))
end)

t.it("fetches and decodes GitHub SVG assets in pull requests", function(app)
  local svg = '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="12"><rect width="24" height="12" fill="#336699"/></svg>'
  local changed = 0
  run_timers = {}
  local prev_defer = naive.defer
  naive.defer = function(_, done) run_timers[#run_timers + 1] = done end
  local gallery = require("naive.review.images").new(function(key)
    if key then changed = changed + 1 end
  end)
  naive.net.request = function(url, opts, done)
    t.eq("https://raw.githubusercontent.com/demo/app/main/logo.svg", url)
    t.eq("GET", opts.method)
    done({ status = 200, headers = {}, body = svg })
  end
  local item = {
    id = "svg-row",
    line = {
      images = { "https://raw.githubusercontent.com/demo/app/main/logo.svg" },
      image_alts = { "Logo" },
    },
  }
  run_action = function() gallery.load(item) end
  app:feed("W")
  local deadline = os.clock() + 5
  while #run_timers > 0 and os.clock() < deadline do
    app:feed("Y")
  end
  naive.defer = prev_defer
  local inserted = gallery.insert({ item }, 54)
  t.eq(1, changed)
  t.eq(2, #inserted)
  t.eq("Logo", inserted[2].media.alt)
  t.eq(48, inserted[2].media.width_px)
  t.eq(24, inserted[2].media.height_px)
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
    if item.open_image and not item.fit then
      count = count + 1
      local line = item.line
      if count == 1 then assert(line[#line].text:find("caption")) end
      local image = items[index + 1]
      t.eq(count == 1 and "First screenshot with a long caption" or "Image", image.media.alt)
      assert(image.fit(32)[1].pixels)
      image.open_image()
      t.eq(count, opened)
    end
  end
  t.eq(2, count)
end)

t.it("keeps each table preview under its own heading even when the captions wrap differently", function()
  local gallery = require("naive.review.images").new(function() end)
  local opened
  require("naive.images").show = function(_, index) opened = index end
  naive.image.decode = function() return { columns = 2, rows = 1, width = 2, height = 1, rgba = "/wAA/wAA//8=" } end
  naive.defer = function(_, run) run() end
  naive.net.request = function(_, _, done) done({ status = 200, headers = {}, body = "test" }) end
  local pr = { gallery = gallery, tab = "Overview", data = {
    title = "Comparison", headRefName = "feature", baseRefName = "main", headRefOid = "abc",
    additions = 1, deletions = 0, changedFiles = 1,
    bodyHTML = [[<table><thead><tr><th>Before</th><th>After</th></tr></thead>
      <tr><td><a href="x"><img src="https://github.com/user-attachments/assets/a" alt="Expanded"></a></td>
      <td><img src="https://user-images.githubusercontent.com/1/b.png" alt="Only show the unfinished tasks"></td></tr></table>
      <table><tr><td><img src="https://example.org/logo" alt="Badge"></td></tr></table>]],
  } }
  for _, item in ipairs(rows(pr, 64)) do
    if item.line.images then gallery.load(item) end
  end
  local items = rows(pr)
  local count = 0
  for i, item in ipairs(items) do
    if item.fit then
      count = count + 1
      t.eq(count == 1 and "Expanded" or "Only show the unfinished tasks", item.media.alt)
      local caption = items[i - 1]
      local label = count == 1 and "Before" or "After"
      assert(caption.line[2].text == label, caption.line[2].text)
      caption.open_image()
      t.eq(count, opened)
      opened = nil
      for _, width in ipairs({ 64, 50, 36, 5 }) do
        local strips, offset = item.fit(width)
        assert(#strips > 0 and strips[1].width + offset <= width)
      end
      item.open_image()
      t.eq(count, opened)
    end
  end
  t.eq(2, count)
end)

local order = require("naive.review.order")

t.it("limits the diff in a question without splitting characters", function()
  local pr = { data = { title = "Test", body = "Why", changedFiles = 3 }, files = {
    { filename = "a.lua", patch = string.rep("ñ", order.patch_bytes) .. "\n+x" },
    { filename = "b.png" }, { filename = "c.lua", patch = "+one" },
  } }
  local input, partial = order.input(pr)
  local patch = input.files[1].patch
  assert(partial and #patch <= order.patch_bytes and #patch > order.patch_bytes - 4 and utf8.len(patch))
  assert(input.files[2].path == "b.png" and not input.files[2].patch)
  assert(input.files[3].patch == "+one" and input.files[3].id == 3 and input.description == "Why")
  pr.files[1].patch, pr.data.body = "+short", naive.json.null
  input, partial = order.input(pr)
  assert(not partial and not input.description)
  pr.data.changedFiles = 4
  t.eq(true, select(2, order.input(pr)))
end)

t.it("shows every file exactly once whatever the agent answers", function()
  local pr = { files = { {}, {}, {}, {} } }
  local steps = order.parse(pr, { steps = {
    { title = "First\n\27[31m step", files = { 3, 3, 99, "junk", 1.5 } }, "junk", { title = " ", files = { 1 } },
    { title = "Second", files = { 3, 2.0 } }, { title = "Empty", files = { 3 } },
  } })
  t.eq(3, #steps)
  t.eq("First [31m step", steps[1].title)
  t.eq("3", table.concat(steps[1].files, ","))
  t.eq("2", table.concat(steps[2].files, ","))
  t.eq(order.other, steps[3].title)
  t.eq("1,4", table.concat(steps[3].files, ","))
  t.eq(nil, order.parse(pr, { steps = {} }))
  t.eq(nil, order.parse(pr, {}))
end)

t.it("moves by step and by hunk in the order on screen", function()
  local pr = { level = 2, expanded = {}, files = {} }
  for i, name in ipairs({ "a", "b", "c" }) do
    pr.files[i] = { filename = name, patch = "@@ -1,0 +1 @@\n+x\n@@ -9,0 +9 @@\n+y" }
  end
  diff.index(pr.files)
  pr.guide = { steps = { { title = "One", files = { 3, 1 } }, { title = "Two", files = { 2 } } } }
  local function hunk(file, n) return pr.files[file].hunks[n] end
  local function at(file, n) return { file = file, hunk = n and hunk(file, n).key } end
  t.eq(hunk(3, 1).key, diff.jump(pr, nil, 1))
  t.eq(hunk(1, 1).key, diff.jump(pr, at(3, 2), 1))
  t.eq(hunk(3, 2).key, diff.jump(pr, at(1, 1), -1))
  t.eq(hunk(1, 2).key, diff.jump(pr, at(2), -1))
  t.eq(hunk(3, 1).key, diff.jump(pr, at(2, 2), 1))
  pr.expanded["step:2"] = false
  t.eq(hunk(2, 1).key, diff.jump(pr, at(1, 2), 1))
  t.eq(true, pr.expanded["step:2"])
  t.eq("step:1", order.jump(pr, nil, 1))
  t.eq("step:2", order.jump(pr, nil, -1))
  t.eq("step:1", order.jump(pr, at(1, 1), -1))
  t.eq("step:2", order.jump(pr, at(1, 1), 1))
  t.eq("step:2", order.jump(pr, { step = 1, file = 3 }, -1))
  t.eq("step:1", order.jump(pr, { step = 2, file = 2 }, 1))
  pr.patch_order = true
  t.eq(hunk(2, 1).key, diff.jump(pr, at(1, 2), 1))
end)

local act = {}
for key, name in pairs({ P = "open", T = "answer", Q = "refresh", Z = "find", L = "later" }) do
  naive.keymap.set("n", key, function() act[name]() end)
end

t.it("asks for a reading order once, switches back to the patch and drops it with the revision", function(app)
  local head, answers, asked = "a", {}, 0
  local files = {}
  for i, name in ipairs({ "one.lua", "two.lua", "three.lua" }) do
    files[i] = { filename = name, additions = 1, deletions = 0, patch = "@@ -1,0 +1 @@\n+local x = " .. i }
  end
  local function connection(nodes) return { pageInfo = { hasNextPage = false }, nodes = nodes } end
  naive.agent.defaults.agent = "test"
  local stopped = 0
  local function waiting()
    asked = asked + 1
    return naive.task.wait(function(done)
      answers[#answers + 1] = done
      return function() stopped = stopped + 1 end
    end)
  end
  naive.agent.providers.test = waiting
  sign_in()
  naive.net.request = function(url, opts, done)
    local reply = files
    if url == origin .. "graphql" then
      local threads = naive.json.decode(opts.body).query:find("reviewThreads", 1, true)
      local empty = naive.json.decode("[]")
      reply = { data = { repository = { pullRequest = threads
        and { headRefOid = head, reviewThreads = connection(empty) }
        or { title = "Test", state = "OPEN", isDraft = false, headRefOid = head, baseRefOid = "b",
          headRefName = "test", baseRefName = "main", additions = 3, deletions = 0, changedFiles = 3,
          comments = connection(empty), reviews = connection(empty), commits = { nodes = empty } } } } }
    end
    if done then done({ status = 200, headers = {}, body = naive.json.encode(reply) }) end
  end
  app:open("/work/demo")
  local review = require("naive.review")
  local answer, model
  act.open = function() review.open("https://github.com/demo/app/pull/1") end
  act.answer = function() table.remove(answers)(answer) end
  act.refresh = function() model.refresh() end
  app:feed("P")
  app:panes(120, 40)
  local view
  act.find = function()
    for _, win in ipairs(naive.windows.list()) do
      if win.state and win.state.model then view, model = win.state, win.state.model end
    end
  end
  app:feed("Z")
  local function content()
    app:panes(120, 40)
    local lines = {}
    for i, row in ipairs(view.document.rows) do
      lines[i] = ""
      for _, part in ipairs(row.line) do lines[i] = lines[i] .. part.text end
    end
    return table.concat(lines, "\n")
  end
  app:feed("Q")
  app:panes(120, 40)
  app:feed("gd")
  assert(content():find("two.lua", 1, true), content())
  local function status()
    for _, pane in ipairs(app:panes(120, 40)) do
      local text = ""
      for _, part in ipairs(pane.spans or {}) do text = text .. part.text end
      if text:find("Asking", 1, true) or text:find("Reading order ·", 1, true) then return text end
    end
  end
  local function expect(...)
    local text, from = content(), 1
    for _, value in ipairs({ ... }) do
      local _, last = text:find(value, from, true)
      from = assert(last, value .. "\n" .. text)
    end
  end
  app:feed("]k")
  app:feed("gk")
  app:feed("ff")
  t.eq(0, asked)
  app:feed("gK")
  assert(status():find("Asking test for a reading order… 0s · gK cancels", 1, true), status())
  expect("one.lua", "two.lua", "three.lua")
  app:feed("gK")
  assert(stopped == 1 and not status() and not model.guide)
  app:feed("gK")
  t.eq(2, asked)
  answer = { steps = { { title = "Hold the lock", files = { 2 } }, { title = "Use it", files = { 3 } } } }
  app:feed("T")
  assert(not status())
  expect("▾ 1  Hold the lock", "two.lua", "▾ 2  Use it", "three.lua", "▾ 3  Other files", "one.lua")
  app:feed("]k")
  app:panes(120, 40)
  app:feed("\t")
  app:panes(120, 40)
  assert(view.navigation[view.document.buffer].folds["step:1"])
  app:feed("gK")
  expect("one.lua", "two.lua", "three.lua")
  assert(not content():find("Hold the lock", 1, true), content())
  app:feed("gK")
  expect("▾ 1  Hold the lock")
  assert(view.navigation[view.document.buffer].folds["step:1"])
  t.eq(2, asked)
  head = "c"
  app:feed("Q")
  expect("one.lua", "two.lua", "three.lua")
  assert(not content():find("Hold the lock", 1, true), content())
  app:feed("gK")
  t.eq(3, asked)
  head = "d"
  app:feed("Q")
  assert(stopped == 2 and not status() and not model.guide)
  naive.agent.providers.test = function() return nil, "Not signed in" end
  app:feed("gK")
  assert(status():find("Reading order · Not signed in", 1, true), status())
  assert(app:notice():find("Not signed in", 1, true))
  naive.agent.providers.test = function() return { steps = {} } end
  app:feed("gK")
  assert(status():find("test gave no usable order", 1, true), status())
  naive.agent.providers.test = function() return answer end
  app:feed("gK")
  assert(not status())
  expect("▾ 1  Hold the lock", "two.lua")
  head = "e"
  app:feed("Q")
  app:panes(120, 40)
  naive.agent.providers.test = waiting
  local defer = naive.defer
  local later = {}
  naive.defer = function(ms, run, ...) if ms == 0 then later[#later + 1] = run else defer(ms, run, ...) end end
  act.later = function() for _, run in ipairs(later) do run() end end
  app:feed("gK")
  app:feed("q")
  app:panes(120, 40)
  app:feed("L")
  t.eq(3, stopped)
end)

t.it("walks a stack through its branches, from the base up to the pull requests that depend on it", function()
  local api = require("naive.review.api")
  local function pull(number, head, base, extra)
    local item = { number = number, title = "PR " .. number, headRefName = head, baseRefName = base }
    for key, value in pairs(extra or {}) do item[key] = value end
    return item
  end
  local open = {
    pull(3, "one", "main"), pull(4, "two", "one", { mergeable = "CONFLICTING" }), pull(10, "four", "three"),
    pull(2, "two", "main", { isCrossRepository = true }), pull(11, "four", "four", { isCrossRepository = true }),
    pull(12, "main", "release"), pull(5, "unrelated", "main"),
  }
  local requests = {}
  sign_in()
  naive.net.request = function(_, opts, done)
    local vars = naive.json.decode(opts.body).variables
    requests[#requests + 1] = (vars.down and vars.below or "-") .. " " .. (vars.up and vars.above or "-")
    local below, above = {}, {}
    for _, item in ipairs(open) do
      if vars.down and item.headRefName == vars.below then below[#below + 1] = item end
      if vars.up and item.baseRefName == vars.above then table.insert(above, 1, item) end
    end
    done({ status = 200, headers = {}, body = naive.json.encode({ data = { repository = {
      defaultBranchRef = { name = "main" }, below = { nodes = below }, above = { nodes = above },
    } } }) })
  end
  local function read(data)
    local result
    api.stack({ repo = "demo/app", number = "9", data = data }, function(stack, err) result = stack or err end)
    local numbers = {}
    for _, entry in ipairs(result.entries) do
      numbers[#numbers + 1] = (entry.current and "*" or "") .. entry.number
    end
    return table.concat(numbers, " "), result
  end
  local order, stack = read({ title = "PR 9", headRefName = "three", baseRefName = "two", mergeable = "MERGEABLE" })
  t.eq("3 4 *9 10 11", order)
  t.eq("main", stack.base)
  t.eq("CONFLICTING", stack.entries[2].mergeable)
  t.eq({ "two three", "one four" }, requests)

  requests = {}
  t.eq("*9", read({ headRefName = "solo", baseRefName = "main" }))
  t.eq({ "main solo" }, requests)
  t.eq("*9", read({ headRefName = "main", baseRefName = "release" }))
  t.eq("*9", read({ headRefName = "one", baseRefName = "main", isCrossRepository = true }))

  open = {}
  for number = 10, 40 do open[#open + 1] = pull(number, "b" .. number, "three") end
  order, stack = read({ headRefName = "three", baseRefName = "main" })
  t.eq(12, #stack.entries)
  assert(stack.more and order:find("^%*9 10 11 "), order)
end)

t.it("shows conflicts with the base and opens the other pull requests of a stack", function()
  local pr = { repo = "demo/app", number = "3", tab = "Overview", data = {
    title = "Example", headRefName = "three", baseRefName = "two", headRefOid = "abc", state = "OPEN",
    additions = 1, deletions = 0, changedFiles = 1, body = "Text",
  } }
  local function read()
    local lines, found = {}, {}
    for _, item in ipairs(rows(pr, 44)) do
      local line = ""
      for _, part in ipairs(item.line) do line = line .. part.text end
      lines[#lines + 1] = line:gsub("%s+$", "")
      found[item.id] = item
    end
    return table.concat(lines, "\n"), found
  end
  assert(not read():find("onflicts"))
  pr.data.mergeable = "UNKNOWN"
  assert(read():find("◷ Checking conflicts with two", 1, true))
  pr.data.mergeable = "MERGEABLE"
  assert(read():find("✓ No conflicts with two", 1, true) and not read():find("Stack"))
  pr.data.mergeable = "CONFLICTING"
  pr.stack = { base = "main", entries = {
    { number = 1, title = "First\nstep with a title too long for the panel", isDraft = true },
    { number = 2, title = "Second", mergeable = "CONFLICTING" },
    { number = 3, title = "Example", current = true }, { number = 4, title = naive.json.null },
  } }
  local screen, found = read()
  assert(screen:find(" Example\n\n @ghost\n three → two", 1, true), screen)
  assert(screen:find("✗ Conflicts with two", 1, true), screen)
  assert(screen:find("PR chain on main%s+3 of 4\n"), screen)
  assert(screen:find("   #1 First step with a title too long for the panel%s+Draft\n"), screen)
  assert(screen:find("   #2 Second%s+✗ Conflicts\n ● #3 Example\n   #4\n"), screen)
  t.eq("https://github.com/demo/app/pull/2", found["stack:2"].url)
  assert(not found["stack:3"].url)
  pr.stack.more = true
  assert(read():find("3 of 4+", 1, true) and read():find("More on GitHub"))
  pr.data.state, pr.stack = "MERGED", nil
  assert(not read():find("onflicts"))
end)

t.it("groups jobs by workflow run and measures overlapping jobs in wall time", function()
  local checks = require("naive.review.checks")
  local function job(id, name, start, finish)
    local run = { id = id, runNumber = id, workflow = { name = "Build" } }
    local status, conclusion = finish and "COMPLETED" or "IN_PROGRESS", finish and "SUCCESS" or nil
    return {
      name = name, status = status, conclusion = conclusion, startedAt = start, completedAt = finish,
      detailsUrl = "https://github.com/demo/app/actions/runs/1/job/42",
      checkSuite = { status = status, conclusion = conclusion, workflowRun = run },
    }
  end
  local start = "2026-01-01T10:00:00Z"
  local data = { statusCheckRollup = {
    job(1, "Mac", start, "2026-01-01T10:01:15Z"),
    job(2, "Linux", start), { context = "Preview", state = "SUCCESS" },
    job(1, "Windows", "2026-01-01T10:00:45Z", "2026-01-01T10:01:30Z"),
  } }
  local pr = { tab = "Checks", data = data, checks = checks.collect(data), expanded = {} }
  local open = rows(pr)
  t.eq(7, #open)
  t.eq("run:1", open[2].fold)
  t.eq("run:2", open[5].fold)
  assert(pr.checks.pending and open[2].line[#open[2].line].text:find("1m 30s"))
  t.eq("run:1", open[3].parent)
  t.eq(data.statusCheckRollup[1].detailsUrl, open[3].url)
  assert(open[4].line[#open[4].line].text:find("45s"))
end)

t.it("reads commit pages for one revision and opens a commit patch without touching the PR diff", function()
  local api = require("naive.review.api")
  local pr = { tab = "Commits", repo = "demo/app", number = "1", data = { headRefOid = "bbb", baseRefOid = "main" } }
  local base = "main"
  sign_in()
  naive.net.request = function(url, opts, done)
    local reply
    if url == origin .. "graphql" then
      local next_page = naive.json.decode(opts.body).variables.after == "more"
      local commit = { oid = next_page and "bbb" or "aaa", messageHeadline = "Fix", author = { name = "Jo" } }
      reply = { data = { repository = { pullRequest = {
        headRefOid = "bbb", baseRefOid = next_page and base or "main",
        commits = { nodes = { { commit = commit } }, pageInfo = { hasNextPage = not next_page, endCursor = "more" } },
      } } } }
    else
      t.eq(origin .. "repos/demo/app/commits/aaa?per_page=100&page=1", url)
      reply = { sha = "aaa", files = {
        { filename = "a.lua", additions = 1, deletions = 0, patch = "@@ -0,0 +1 @@\n+return 42" },
      } }
    end
    done({ status = 200, headers = {}, body = naive.json.encode(reply) })
  end
  api.commits(pr, function(items) pr.commits = items end)
  t.eq(2, #pr.commits)
  t.eq("aaa", rows(pr, 48)[2].commit)
  pr.commit = "aaa"
  api.patch(pr, pr.commit, function(files) pr.patches = { aaa = { files = files } } end)
  local expanded = rows(pr, 48)
  t.eq("diff.added", expanded[6].line.background)
  t.eq("bbb", expanded[7].commit)
  base = "changed"
  api.commits(pr, function(items, err)
    assert(not items and err:find("PR changed"))
  end)
end)

t.it("merges only a confirmed native prefix and refuses shifted dependencies", function()
  local api = require("naive.review.api")
  local function member(i)
    return { position = i, pullRequest = { number = i, state = "OPEN", headRefOid = "abc" .. i } }
  end
  local stack = { number = 10, size = 3, baseRefName = "main", entries = { nodes = { member(3), member(1), member(2) } } }
  local pr = { repo = "demo/app", number = "3", data = { stack = stack } }
  local payload = { method = "squash", count = 2 }
  api.stack(pr, function(value) payload.stack = value end)
  assert(payload.stack.entries[3].current)
  t.eq(1, payload.stack.entries[1].number)
  local writes, result, poll = 0
  naive.defer = function(ms, callback)
    t.eq(2000, ms)
    poll = callback
  end
  local live = naive.json.decode(naive.json.encode(stack))
  sign_in()
  naive.net.request = function(url, opts, done)
    local reply
    if url == origin .. "graphql" then
      t.eq(2, naive.json.decode(opts.body).variables.number)
      reply = { data = { repository = { pullRequest = { stack = live } } } }
    elseif url == origin .. "repos/demo/app/pulls/2/merge-async/abcd" then
      reply = { status = "enqueued" }
    else
      writes = writes + 1
      t.eq(origin .. "repos/demo/app/pulls/2/merge-async", url)
      t.eq("PUT", opts.method)
      t.eq({ sha = "abc2", merge_method = "squash" }, naive.json.decode(opts.body))
      reply = { status = "pending", details = { uuid = "abcd" } }
    end
    done({ status = 200, headers = {}, body = naive.json.encode(reply) })
  end
  local function finish(err, status) result = err or status end
  api.merge_stack(pr, payload, finish)
  t.eq(nil, result)
  poll()
  t.eq("Stack added to merge queue", result)
  live.entries.nodes[2].pullRequest.headRefOid = "changed"
  api.merge_stack(pr, payload, finish)
  assert(result:find("Stack changed"))
  live = naive.json.null
  api.merge_stack(pr, payload, finish)
  assert(result:find("Stack changed"))
  t.eq(1, writes)
end)

t.it("renders PR diffs with word-diff backgrounds, diff.file/diff.hunk bars and aligned gutters", function()
  local rows = require("naive.review.rows")
  local pr = {
    tab = "Diff",
    data = { additions = 1, deletions = 1, changedFiles = 1 },
    files = {
      {
        filename = "src/auth.lua",
        additions = 1,
        deletions = 1,
        patch = "@@ -10,3 +10,3 @@ local function verify(token)\n   if not token then\n-    return false\n+    return nil, 'missing'\n   end",
      },
    },
    threads = {},
  }
  diff.index(pr.files)
  local items = rows(pr)
  local saw_file, saw_hunk, saw_word_bg, saw_gutter_bar = false, false, false, false
  for _, item in ipairs(items) do
    if item.id == "file:src/auth.lua" then
      t.eq("diff.file", item.line.background)
      saw_file = true
    elseif item.id == "hunk:10,10:src/auth.lua" then
      t.eq("diff.hunk", item.line.background)
      saw_hunk = true
    elseif item.id == "patch:R11:hunk:10,10:src/auth.lua" then
      if item.line.prefix_spans and item.line.prefix_spans[2] and item.line.prefix_spans[2].text == "▎ " then
        saw_gutter_bar = true
      end
      for _, part in ipairs(item.line) do
        if part.style == "syntax.string" and part.background == "diff.added.word" then
          saw_word_bg = true
        end
      end
    end
  end
  assert(saw_file, "expected diff.file background on PR file header")
  assert(saw_hunk, "expected diff.hunk background on PR hunk header")
  assert(saw_gutter_bar, "expected continuous aligned ▎ gutter bar on PR diff line")
  assert(saw_word_bg, "expected syntax.string preserved over diff.added.word in PR diff")

  pr.effective_layout, pr.doc_width = "split", 100
  local split_items = rows(pr)
  local saw_split_syntax = false
  for _, item in ipairs(split_items) do
    if item.split_row and item.line.new_line == 11 then
      for _, part in ipairs(item.line) do
        if part.style == "syntax.string" and part.background == "diff.added.word" then
          saw_split_syntax = true
        end
      end
    end
  end
  assert(saw_split_syntax, "expected PR review side-by-side mode to preserve syntax foreground over word-diff background")
end)

t.it("ticks pending Checks only on display, refreshes on return and cancels on disposal", function(app)
  app:open("/work/demo")
  local timers, queue, reads = {}, {}, 0
  local stub <close> = t.stub(naive, {
    defer = function(ms, run)
      if ms == 0 then table.insert(queue, run) else timers[run] = ms end
    end,
    cancel_timer = function(run) timers[run] = nil end,
  })
  local model
  local remote <close> = t.stub(require("naive.review.api"), {
    read = function(pr, done)
      model = pr
      reads = reads + 1
      done({ title = "Demo", state = "OPEN", headRefName = "topic", baseRefName = "main",
        headRefOid = "a", baseRefOid = "b", changedFiles = 0, additions = 0, deletions = 0,
        statusCheckRollup = { { id = "test", status = "IN_PROGRESS" } } })
    end,
    stack = function(_, done) done({}) end,
    threads = function(_, done) done({}) end,
  })
  act.later = function()
    while #queue > 0 do table.remove(queue, 1)() end
  end
  local function frame()
    app:panes(120, 30)
    app:feed("L")
  end
  local function timer(ms)
    for run, delay in pairs(timers) do if delay == ms then return run end end
  end
  local function advance(ms)
    local run = assert(timer(ms), "missing timer " .. ms)
    timers[run] = nil
    act.answer = run
    app:feed("T")
  end
  act.open = function() require("naive.review").open("https://github.com/demo/app/pull/1") end
  app:feed("P")
  frame()
  t.eq(1, reads)
  frame()
  app:feed("gs")
  frame()
  local before = model.clock:get()
  advance(1000)
  t.eq(before + 1, model.clock:get())
  naive._route("workspace.focus", { attached = false, focused = false })
  app:feed("L")
  assert(model.visible:get() and not timer(1000), "detached Review clock still running")
  naive._route("workspace.focus", { attached = true, focused = false })
  app:feed("L")
  advance(1000)
  t.eq(before + 2, model.clock:get())
  app:feed("gb")
  frame()
  assert(not timer(1000))
  app:feed("gs")
  frame()
  assert(timer(1000))
  app:open("/work/another")
  frame()
  assert(not model.visible:get() and not timer(1000))
  advance(20000)
  t.eq(1, reads)
  act.find = function() naive.sessions.focus(model.session) end
  app:feed("Z")
  frame()
  t.eq(2, reads)
  assert(timer(1000))
  app:feed("q")
  frame()
  assert(model.scope.closed and not timer(1000) and not timer(20000))
end)

t.it("renders plugin Overview sections, fetches needed files, jumps to Diff files and cancels stale async loads", function(app)
  app:open("/work/demo")
  local review = require("naive.review")
  local ui = require("naive.ui")
  local timers, queue, files_calls, head = {}, {}, 0, "rev1"
  local stub <close> = t.stub(naive, {
    defer = function(ms, run)
      if ms == 0 then table.insert(queue, run) else timers[run] = ms end
    end,
    cancel_timer = function(run) timers[run] = nil end,
  })
  local model
  local pr_files = {
    {
      filename = "crates/naive-store/migrations/021_demo.sql",
      additions = 3,
      deletions = 0,
      patch = "@@ -0,0 +1,3 @@\n+CREATE TABLE demo (id INTEGER);",
    },
  }
  local remote <close> = t.stub(require("naive.review.api"), {
    read = function(pr, done)
      model = pr
      done({
        title = "Add demo table",
        state = "OPEN",
        headRefName = "feat/demo",
        baseRefName = "main",
        headRefOid = head,
        baseRefOid = "base0",
        changedFiles = 1,
        additions = 3,
        deletions = 0,
        body = "PR description body.",
      })
    end,
    stack = function(_, done) done({}) end,
    threads = function(_, done) done({}) end,
    files = function(_, done)
      files_calls = files_calls + 1
      done(pr_files)
    end,
  })
  act.later = function()
    while #queue > 0 do table.remove(queue, 1)() end
  end
  local function frame()
    app:panes(120, 30)
    app:feed("L")
  end

  local skipped_calls, async_canceled, pending_resume = 0, 0, nil
  local cleanup <close> = setmetatable({}, {
    __close = function()
      review.register_section("skip-other", nil)
      review.register_section("radar", nil)
      review.register_section("notes", nil)
      review.register_section("broken", nil)
      review.register_section("slow", nil)
    end,
  })

  review.register_section("skip-other", {
    order = 5,
    needs = { "commits" },
    match = function(ctx) return ctx.repo == "other/repo" end,
    load = function()
      skipped_calls = skipped_calls + 1
      return "should not run"
    end,
  })

  review.register_section("radar", {
    title = "Architecture signals",
    order = 10,
    needs = { "files" },
    match = function(ctx) return ctx.repo == "demo/app" end,
    load = function(ctx)
      local out = {}
      for _, f in ipairs(ctx.files or {}) do
        out[#out + 1] = { ui.span("SQL  ", "warning", true), ui.span(f.filename, "text"), file = f.filename }
      end
      return { status = #out .. " signal", status_style = "warning", lines = out }
    end,
  })

  local note_version = 1
  review.register_section("notes", {
    title = "API notes",
    order = 20,
    load = function(ctx)
      return { markdown = "Revision `" .. ctx.head .. "` v" .. note_version }
    end,
  })

  review.register_section("broken", {
    title = "Broken section",
    order = 30,
    load = function() error("boom") end,
  })

  review.register_section("slow", {
    title = "Slow section",
    order = 40,
    load = function(ctx)
      ctx.scope:defer(function() async_canceled = async_canceled + 1 end)
      local result = naive.task.wait(function(done)
        pending_resume = done
      end)
      return { markdown = "Slow result " .. tostring(result) }
    end,
  })

  act.open = function() review.open("https://github.com/demo/app/pull/7") end
  app:feed("P")
  frame()

  t.eq(0, skipped_calls)
  t.eq(1, files_calls)

  local doc = model.documents.Overview
  assert(doc, "expected Overview document")
  local radar_line = doc.targets["section:radar:line:1"]
  assert(radar_line, "expected radar line row")
  t.eq("crates/naive-store/migrations/021_demo.sql", radar_line.file_path)
  assert(doc.targets["section:notes"], "expected notes section")
  assert(doc.targets["section:broken"], "expected isolated error section")
  t.eq(true, doc.targets["section:broken"].folded)
  assert(not doc.targets["section:slow"], "pending async section should stay hidden before completion")

  local stale_resume = pending_resume
  assert(stale_resume, "expected slow async task to be suspended")

  note_version = 2
  review.invalidate_section("notes")
  frame()
  local updated = false
  for _, row in ipairs(model.documents.Overview.rows) do
    for _, part in ipairs(row.line) do
      if part.text:find("v2", 1, true) then updated = true end
    end
  end
  assert(updated, "expected invalidate_section to refresh notes section")

  head = "rev2"
  app:feed("R")
  frame()
  t.eq(1, async_canceled)
  stale_resume("stale")
  frame()
  assert(not model.documents.Overview.targets["section:slow"], "stale async resume must not populate new revision")

  local active_resume = pending_resume
  assert(active_resume and active_resume ~= stale_resume)
  active_resume("fresh")
  frame()
  assert(model.documents.Overview.targets["section:slow"], "current async resume should populate section")

  local view
  for _, candidate in pairs(naive.resources.states(model.resource)) do
    if candidate.model then view = candidate break end
  end
  assert(view, "expected active review view")
  local reached = false
  for _ = 1, 30 do
    local state = naive.ui.document_state(view.id)
    if state and state.cursor and state.cursor.item == "section:radar:line:1" then
      reached = true
      break
    end
    app:feed("j")
    frame()
  end
  assert(reached, "expected cursor to reach section:radar:line:1")
  app:feed("\r")
  frame()
  t.eq("Diff", view.tab)
  t.eq("file:crates/naive-store/migrations/021_demo.sql", view.navigation[model.buffers.Diff].item)

  app:feed("gb")
  frame()
  review.register_section("radar", nil)
  frame()
  assert(not model.documents.Overview.targets["section:radar"], "unregistered section must disappear")

  app:feed("q")
  frame()
  assert(model.scope.closed)
end)
