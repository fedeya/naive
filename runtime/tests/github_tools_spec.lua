local t = require("test")
local tools = require("naive.tools")
local review_api = require("naive.review.api")
local github_http = require("naive.github.http")

local pr_url = "https://github.com/acme/app/pull/42"

local function harness(links)
  local session = {
    id = 1,
    uuid = "s1",
    root = "/work",
    cwd = "/work",
    project = "app",
    provider = "codex",
    links = links or { [pr_url] = "open" },
  }
  local deferred = {}
  local orig_defer, orig_wait = naive.defer, naive.tools.wait
  naive.defer = function(_, fn)
    deferred[#deferred + 1] = fn
  end
  naive.tools.wait = function(_, fn)
    local queue = deferred
    deferred = {}
    for _, run in ipairs(queue) do
      run()
    end
    return fn()
  end
  return function(name, args)
    return tools.call(session, nil, name, args or {})
  end, function()
    naive.defer, naive.tools.wait = orig_defer, orig_wait
  end
end

local function sample_snapshot()
  return {
    title = "Add annotations",
    state = "OPEN",
    isDraft = false,
    author = { login = "alice" },
    body = "Detailed description",
    headRefName = "feat/mcp",
    baseRefName = "main",
    headRefOid = "abcdef1234567890",
    baseRefOid = "1111111111111111",
    additions = 40,
    deletions = 5,
    changedFiles = 2,
    reviewDecision = "REVIEW_REQUIRED",
    mergeable = "MERGEABLE",
    updatedAt = "2026-12-30T01:00:00Z",
    checkState = "FAILURE",
    comments = {
      { author = { login = "bob" }, body = "Looks good", createdAt = "2026-12-30T01:01:00Z" },
    },
    reviews = {
      {
        author = { login = "carol" },
        body = "Please fix test",
        state = "CHANGES_REQUESTED",
        submittedAt = "2026-12-30T01:02:00Z",
      },
    },
    stack = {
      number = 7,
      baseRefName = "main",
      entries = {
        nodes = {
          {
            position = 1,
            pullRequest = {
              number = 42,
              title = "Add annotations",
              state = "OPEN",
              isDraft = false,
              mergeable = "MERGEABLE",
            },
          },
        },
      },
    },
    statusCheckRollup = {
      {
        name = "cargo test",
        status = "COMPLETED",
        conclusion = "FAILURE",
        detailsUrl = "https://github.com/acme/app/actions/runs/900/job/123456",
        checkSuite = { workflowRun = { workflow = { name = "CI" } } },
      },
      {
        name = "clippy",
        status = "COMPLETED",
        conclusion = "SUCCESS",
        detailsUrl = "https://github.com/acme/app/actions/runs/900/job/123457",
        checkSuite = { workflowRun = { workflow = { name = "CI" } } },
      },
      {
        name = "external-ci",
        status = "COMPLETED",
        conclusion = "FAILURE",
        detailsUrl = "https://ci.example.com/builds/99",
      },
      {
        name = "aborted-job",
        status = "COMPLETED",
        conclusion = "CANCELLED",
        detailsUrl = "https://github.com/acme/app/actions/runs/900/job/123458",
      },
      {
        name = "queued-job",
        status = "QUEUED",
        detailsUrl = "https://github.com/acme/app/actions/runs/900/job/123459",
      },
      {
        context = "deploy-preview",
        state = "PENDING",
        targetUrl = "https://preview.example.com/42",
      },
      {
        context = "legacy-lint",
        state = "FAILURE",
        targetUrl = "https://legacy.example.com/builds/7",
      },
    },
  }
end

t.it("reads a linked PR summary and optional sections via pull_request_read", function()
  local call, restore = harness()
  local orig_read, orig_threads, orig_files = review_api.read, review_api.threads, review_api.files
  review_api.read = function(pr, done)
    t.eq({ "acme/app", "42" }, { pr.repo, pr.number })
    done(sample_snapshot())
  end
  review_api.threads = function(_, done)
    done {
      {
        id = "t1",
        path = "a.lua",
        line = 10,
        isResolved = false,
        isOutdated = false,
        comments = {
          nodes = { { author = { login = "carol" }, body = "Rename this", createdAt = "2026-12-30T01:02:00Z" } },
        },
      },
      {
        id = "t2",
        path = "b.lua",
        line = 20,
        isResolved = true,
        isOutdated = false,
        comments = { nodes = { { author = { login = "bob" }, body = "Done", createdAt = "2026-12-30T01:03:00Z" } } },
      },
    }
  end
  review_api.files = function(_, done)
    done { { filename = "a.lua", status = "modified", additions = 10, deletions = 2 } }
  end

  local ok, err = pcall(function()
    local summary = call("pull_request_read", {})
    t.eq({ "Add annotations", "OPEN", "abcdef1234567890", 1, 2, 1, 3 }, {
      summary.title,
      summary.state,
      summary.head_sha,
      summary.checks.passed,
      summary.checks.pending,
      summary.checks.cancelled,
      #summary.checks.failed,
    })
    t.eq(7, summary.stack.number)
    t.eq(nil, summary.body)
    t.eq(nil, summary.threads)

    local full = call("pull_request_read", { include = { "body", "checks", "comments", "threads", "files" } })
    t.eq("Detailed description", full.body)
    t.eq({ 7, "COMPLETED", "123456", "QUEUED", "IN_PROGRESS", "https://preview.example.com/42" }, {
      #full.check_runs,
      full.check_runs[1].status,
      full.check_runs[1].job_id,
      full.check_runs[5].status,
      full.check_runs[6].status,
      full.check_runs[6].url,
    })
    t.eq({ 2, "comment", "review" }, { #full.comments, full.comments[1].kind, full.comments[2].kind })
    t.eq({ 1, "t1" }, { #full.threads, full.threads[1].id })
    t.eq({ 1, "a.lua" }, { #full.files, full.files[1].path })

    local with_resolved = call("pull_request_read", { include = { "threads" }, include_resolved = true })
    t.eq(2, #with_resolved.threads)

    assert(not pcall(call, "pull_request_read", { include = { "bogus" } }))
    naive.g.github = false
    assert(not pcall(call, "pull_request_read", {}))
    naive.g.github = nil
  end)
  review_api.read, review_api.threads, review_api.files = orig_read, orig_threads, orig_files
  restore()
  assert(ok, err)
end)

t.it("requires url when zero or multiple PRs are linked", function()
  local empty_call, restore_empty = harness {}
  assert(not pcall(empty_call, "pull_request_read", {}))
  restore_empty()

  local multi_call, restore_multi = harness {
    ["https://github.com/acme/app/pull/1"] = "open",
    ["https://github.com/acme/app/pull/2"] = "open",
  }
  assert(not pcall(multi_call, "pull_request_read", {}))
  restore_multi()
end)

t.it("fetches failing and named CI logs and handles external checks", function()
  local call, restore = harness()
  local orig_read, orig_text = review_api.read, github_http.text
  review_api.read = function(_, done)
    done(sample_snapshot())
  end
  local fetched = {}
  github_http.text = function(path, done)
    fetched[#fetched + 1] = path
    done("line 1\nline 2\nline 3\nerror: failed test\n")
  end

  local ok, err = pcall(function()
    local failing_logs = call("ci_logs", { tail_lines = 2 })
    t.eq(3, #failing_logs.checks)
    t.eq(
      { "cargo test", "line 3\nerror: failed test", true },
      { failing_logs.checks[1].name, failing_logs.checks[1].log, failing_logs.checks[1].truncated }
    )
    t.eq({ "external-ci", nil }, { failing_logs.checks[2].name, failing_logs.checks[2].log })
    assert(failing_logs.checks[2].detail:find("Not a GitHub Actions job", 1, true))
    t.eq(
      { "legacy-lint", "https://legacy.example.com/builds/7", nil },
      { failing_logs.checks[3].name, failing_logs.checks[3].url, failing_logs.checks[3].log }
    )
    t.eq({ "repos/acme/app/actions/jobs/123456/logs" }, fetched)

    local named = call("ci_logs", { check = "clip", tail_lines = 10 })
    t.eq({ 1, "clippy", false }, { #named.checks, named.checks[1].name, named.checks[1].truncated })
    t.eq("repos/acme/app/actions/jobs/123457/logs", fetched[2])
  end)
  review_api.read, github_http.text = orig_read, orig_text
  restore()
  assert(ok, err)
end)

t.it("follows signed HTTPS log redirects without forwarding the GitHub token", function()
  local orig_system, orig_request = naive.system, naive.net.request
  local requests = {}
  naive.system = function(_, _, done)
    done { code = 0, stdout = "secret-gh-token\n", stderr = "" }
  end
  naive.net.request = function(url, opts, done)
    requests[#requests + 1] = { url = url, opts = opts }
    if #requests == 1 then
      return done { status = 302, headers = { location = "https://logs.githubusercontent.com/signed?sig=1" }, body = "" }
    end
    done { status = 200, headers = {}, body = "ok log line\n" }
  end
  local body, reason
  local ok, err = pcall(function()
    github_http.text("repos/acme/app/actions/jobs/99/logs", function(text, e)
      body, reason = text, e
    end)
    t.eq({ "ok log line\n", nil, 2 }, { body, reason, #requests })
    t.eq("Bearer secret-gh-token", requests[1].opts.headers.Authorization)
    t.eq(nil, requests[2].opts.headers)

    requests = {}
    naive.net.request = function(_, _, done)
      done { status = 302, headers = { location = "http://insecure.example.com/log" }, body = "" }
    end
    github_http.text("repos/acme/app/actions/jobs/99/logs", function(text, e)
      body, reason = text, e
    end)
    t.eq({ nil, "Refused insecure log redirect" }, { body, reason })
  end)
  naive.system, naive.net.request = orig_system, orig_request
  assert(ok, err)
end)

t.it("stops queued GitHub checks on scope close and keeps manual refresh available", function()
  local session = { id = 1, uuid = "one", ready = true, cwd = "/work", links = {} }
  local sessions <close> = t.stub(naive.sessions, { list = t.session_list({ session }) })
  local timers, callbacks, replies = {}, {}, {}
  local hooks <close> = t.stub(naive, {
    defer = function(_, fn) timers[fn] = true end,
    cancel_timer = function(fn) timers[fn] = nil end,
    system = function(_, _, done) callbacks[#callbacks + 1] = done end,
  })
  local function request()
    naive.bridge.call("github.refresh", "one", function(_, reason) replies[#replies + 1] = reason end)
  end
  request()
  request()
  callbacks[1]({ code = 1, stderr = "offline" })
  local advance = assert(next(timers))
  naive.scope("github", { clear = true }):close()
  assert(not timers[advance])
  advance()
  t.eq(1, #callbacks)
  t.eq({ "offline", "GitHub refresh stopped" }, replies)
  request()
  callbacks[2]({ code = 1, stderr = "retry" })
  t.eq("retry", replies[3])
end)
