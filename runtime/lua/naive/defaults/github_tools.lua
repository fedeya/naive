local github_api = require("naive.github.api")
local github_http = require("naive.github.http")
local review_api = require("naive.review.api")

local pr_pattern = github_api.pull_url
local failing = {
  FAILURE = true,
  ERROR = true,
  TIMED_OUT = true,
  STARTUP_FAILURE = true,
  ACTION_REQUIRED = true,
}
local skipped = { SKIPPED = true, NEUTRAL = true, STALE = true }
local sections = { body = true, checks = true, threads = true, comments = true, files = true }

local function step(deadline, work, after)
  local result
  naive.defer(0, function()
    work(function(...)
      result = table.pack(...)
    end)
  end, true)
  local function check()
    if result then
      return after(table.unpack(result, 1, result.n))
    end
    if os.time() >= deadline then
      return after(nil, "GitHub took too long to answer")
    end
    return naive.tools.wait(50, check)
  end
  return check()
end

local function clip(text, limit)
  if type(text) ~= "string" then
    return "", false
  end
  if #text <= limit then
    return text, false
  end
  local cut = utf8.offset(text, 0, limit + 1) or limit + 1
  return text:sub(1, cut - 1) .. "\n[… truncated …]", true
end

local function clip_tail(text, max_lines, max_bytes)
  local normalized = text:gsub("\r\n", "\n"):gsub("\r", "\n")
  local lines = {}
  for line in (normalized .. "\n"):gmatch("(.-)\n") do
    lines[#lines + 1] = line
  end
  if #lines > 0 and lines[#lines] == "" then
    lines[#lines] = nil
  end
  local truncated = #lines > max_lines
  local start = math.max(1, #lines - max_lines + 1)
  local out = table.concat(lines, "\n", start, #lines)
  if #out > max_bytes then
    truncated = true
    local from = #out - max_bytes + 1
    while from <= #out and out:byte(from) >= 0x80 and out:byte(from) < 0xc0 do
      from = from + 1
    end
    out = "[… truncated …]\n" .. out:sub(from)
  end
  return out, truncated
end

local function resolve_pr(ctx, url)
  if url ~= nil then
    assert(type(url) == "string" and #url <= 512, "Expected https://github.com/owner/repo/pull/number")
    local repo, number = url:match(pr_pattern)
    assert(repo and number, "Expected https://github.com/owner/repo/pull/number")
    return { url = url, repo = repo, number = number }
  end
  local active, any = {}, {}
  for link_url, state in pairs(ctx.links or {}) do
    local repo, number = link_url:match(pr_pattern)
    if repo and state ~= "unlinked" then
      local entry = { url = link_url, repo = repo, number = number }
      any[#any + 1] = entry
      if state == "open" or state == "linked" then
        active[#active + 1] = entry
      end
    end
  end
  if #active == 1 then
    return active[1]
  end
  if #active > 1 then
    error("Multiple open pull requests are linked to this session; pass url", 0)
  end
  if #any == 1 then
    return any[1]
  end
  if #any > 1 then
    error("Multiple pull requests are linked to this session; pass url", 0)
  end
  error("Pass url, or link a single pull request to this session", 0)
end

local function job_id_of(url)
  if type(url) ~= "string" then
    return nil
  end
  return url:match("/actions/runs/%d+/job/(%d+)") or url:match("/job/(%d+)")
end

local function normalize_check(node)
  if type(node) ~= "table" then
    return nil
  end
  local name = node.name or node.context
  if type(name) ~= "string" or name == "" then
    return nil
  end
  local conclusion = type(node.conclusion) == "string" and node.conclusion
    or type(node.state) == "string" and node.state
    or nil
  local status
  if type(node.status) == "string" and node.status ~= "" then
    status = node.status
  elseif conclusion == nil or conclusion == "PENDING" or conclusion == "EXPECTED" then
    status = "IN_PROGRESS"
  else
    status = "COMPLETED"
  end
  local workflow = type(node.checkSuite) == "table"
      and type(node.checkSuite.workflowRun) == "table"
      and type(node.checkSuite.workflowRun.workflow) == "table"
      and node.checkSuite.workflowRun.workflow.name
    or nil
  local url = type(node.detailsUrl) == "string" and node.detailsUrl ~= "" and node.detailsUrl
    or type(node.targetUrl) == "string" and node.targetUrl ~= "" and node.targetUrl
    or nil
  return {
    name = name,
    status = status,
    conclusion = conclusion,
    url = url,
    workflow = type(workflow) == "string" and workflow ~= "" and workflow or nil,
    job_id = job_id_of(url),
  }
end

local function summarize_checks(rollup, state)
  local passed, pending, skip_count, cancel_count = 0, 0, 0, 0
  local failed, runs = naive.json.decode("[]"), naive.json.decode("[]")
  for _, node in ipairs(rollup or {}) do
    local item = normalize_check(node)
    if item then
      runs[#runs + 1] = item
      local c = item.conclusion
      if failing[c] then
        failed[#failed + 1] = item.name
      elseif c == "SUCCESS" then
        passed = passed + 1
      elseif c == "CANCELLED" then
        cancel_count = cancel_count + 1
      elseif skipped[c] then
        skip_count = skip_count + 1
      elseif item.status ~= "COMPLETED" then
        pending = pending + 1
      end
    end
  end
  return {
    state = state,
    passed = passed,
    pending = pending,
    skipped = skip_count > 0 and skip_count or nil,
    cancelled = cancel_count > 0 and cancel_count or nil,
    failed = failed,
  },
    runs
end

local function collect_comments(snapshot)
  local all = {}
  for _, item in ipairs(snapshot.comments or {}) do
    if type(item) == "table" and type(item.body) == "string" then
      all[#all + 1] = {
        kind = "comment",
        author = type(item.author) == "table" and item.author.login or nil,
        body = item.body,
        created_at = type(item.createdAt) == "string" and item.createdAt or "",
      }
    end
  end
  for _, item in ipairs(snapshot.reviews or {}) do
    if type(item) == "table" then
      local body = type(item.body) == "string" and item.body or ""
      if body:find("%S") or (item.state and item.state ~= "COMMENTED") then
        all[#all + 1] = {
          kind = "review",
          state = item.state,
          author = type(item.author) == "table" and item.author.login or nil,
          body = body,
          created_at = type(item.submittedAt) == "string" and item.submittedAt or "",
        }
      end
    end
  end
  table.sort(all, function(a, b)
    return a.created_at < b.created_at
  end)
  local limit = 30
  local truncated = #all > limit
  local rows = naive.json.decode("[]")
  for i = math.max(1, #all - limit + 1), #all do
    local item = all[i]
    local body, cut = clip(item.body, 3000)
    truncated = truncated or cut
    rows[#rows + 1] = {
      kind = item.kind,
      state = item.state,
      author = item.author,
      body = body,
      created_at = item.created_at,
    }
  end
  return rows, truncated
end

local function format_stack(stack)
  if type(stack) ~= "table" or type(stack.entries) ~= "table" or type(stack.entries.nodes) ~= "table" then
    return nil
  end
  local entries = naive.json.decode("[]")
  for _, node in ipairs(stack.entries.nodes) do
    local item = type(node) == "table" and node.pullRequest
    if type(item) == "table" and type(item.number) == "number" then
      entries[#entries + 1] = {
        position = node.position,
        number = item.number,
        title = item.title,
        state = item.state,
        is_draft = item.isDraft,
        mergeable = item.mergeable,
      }
    end
  end
  table.sort(entries, function(a, b)
    return (a.position or 0) < (b.position or 0)
  end)
  return { number = stack.number, base = stack.baseRefName, entries = entries }
end

local read_props = {
  url = {
    type = "string",
    description = "Full https://github.com/owner/repo/pull/number URL. Defaults to this session's single linked pull request.",
  },
  include = {
    type = "array",
    items = { type = "string", enum = { "body", "checks", "threads", "comments", "files" } },
    description = "Extra sections to include: body, checks, threads, comments, files.",
  },
  include_resolved = {
    type = "boolean",
    description = "Include resolved review threads when include contains threads. Defaults to false.",
  },
}

naive.tools.register("pull_request_read", {
  description = "Read a GitHub pull request's state, head SHA, mergeability, review decision and check counts, with optional body, checks, review threads, comments or files.",
  annotations = {
    title = "Read pull request",
    read_only = true,
    destructive = false,
    idempotent = true,
    open_world = true,
  },
  input_schema = { type = "object", properties = read_props, additionalProperties = false },
  run = function(ctx, args)
    assert(naive.g.github ~= false, "The user has disabled GitHub checks")
    for key in pairs(args) do
      assert(read_props[key], "Unknown argument: " .. key)
    end
    assert(args.include_resolved == nil or type(args.include_resolved) == "boolean", "Invalid include_resolved")
    local wanted = {}
    if args.include ~= nil then
      assert(type(args.include) == "table", "Invalid include")
      for _, name in ipairs(args.include) do
        assert(type(name) == "string" and sections[name], "Unknown include section: " .. tostring(name))
        wanted[name] = true
      end
    end
    local pr = resolve_pr(ctx, args.url)
    local deadline = os.time() + 40
    return step(deadline, function(done)
      review_api.read(pr, done)
    end, function(snapshot, err)
      assert(snapshot, err or "Could not read pull request")
      local checks_summary, check_runs = summarize_checks(snapshot.statusCheckRollup, snapshot.checkState)
      local out = {
        url = pr.url,
        repo = pr.repo,
        number = tonumber(pr.number),
        title = snapshot.title,
        state = snapshot.state,
        is_draft = snapshot.isDraft,
        author = type(snapshot.author) == "table" and snapshot.author.login or nil,
        head_branch = snapshot.headRefName,
        base_branch = snapshot.baseRefName,
        head_sha = snapshot.headRefOid,
        base_sha = snapshot.baseRefOid,
        mergeable = snapshot.mergeable,
        review_decision = snapshot.reviewDecision,
        additions = snapshot.additions,
        deletions = snapshot.deletions,
        changed_files = snapshot.changedFiles,
        updated_at = snapshot.updatedAt,
        checks = checks_summary,
        stack = format_stack(snapshot.stack),
      }
      if wanted.body then
        local body, cut = clip(snapshot.body or "", 16000)
        out.body = body
        if cut then
          out.body_truncated = true
        end
      end
      if wanted.checks then
        out.check_runs = check_runs
      end
      if wanted.comments then
        local list, cut = collect_comments(snapshot)
        out.comments = list
        if cut then
          out.comments_truncated = true
        end
      end

      local function fetch_files()
        if not wanted.files then
          return out
        end
        return step(deadline, function(done)
          review_api.files(pr, done)
        end, function(files, ferr)
          assert(files, ferr or "Could not list pull request files")
          local rows = naive.json.decode("[]")
          local limit = 200
          for i = 1, math.min(#files, limit) do
            local f = files[i]
            rows[#rows + 1] = {
              path = f.filename,
              status = f.status,
              additions = f.additions,
              deletions = f.deletions,
            }
          end
          out.files = rows
          if #files > limit then
            out.files_truncated = true
          end
          return out
        end)
      end

      if not wanted.threads then
        return fetch_files()
      end
      return step(deadline, function(done)
        review_api.threads({ repo = pr.repo, number = pr.number, data = snapshot }, done)
      end, function(list, terr)
        assert(list, terr or "Could not read review threads")
        local rows = naive.json.decode("[]")
        local limit, truncated = 40, false
        for _, thread in ipairs(list) do
          if args.include_resolved or not thread.isResolved then
            if #rows >= limit then
              truncated = true
              break
            end
            local replies = naive.json.decode("[]")
            for _, c in ipairs(type(thread.comments) == "table" and thread.comments.nodes or {}) do
              local body, cut = clip(c.body or "", 2000)
              truncated = truncated or cut
              replies[#replies + 1] = {
                author = type(c.author) == "table" and c.author.login or nil,
                body = body,
                created_at = c.createdAt,
              }
            end
            rows[#rows + 1] = {
              id = thread.id,
              path = thread.path,
              line = thread.line or thread.originalLine,
              is_resolved = thread.isResolved,
              is_outdated = thread.isOutdated,
              comments = replies,
            }
          end
        end
        out.threads = rows
        if truncated then
          out.threads_truncated = true
        end
        return fetch_files()
      end)
    end)
  end,
})

local logs_props = {
  url = read_props.url,
  check = { type = "string", description = "Check name (exact or substring). Defaults to all failing checks." },
  tail_lines = {
    type = "integer",
    minimum = 1,
    maximum = 1000,
    description = "Lines from the end of each log. Defaults to 200.",
  },
}

naive.tools.register("ci_logs", {
  description = "Read the tail of failing GitHub Actions check logs for a pull request, or of one named check.",
  annotations = { title = "Read CI logs", read_only = true, destructive = false, idempotent = true, open_world = true },
  input_schema = { type = "object", properties = logs_props, additionalProperties = false },
  run = function(ctx, args)
    assert(naive.g.github ~= false, "The user has disabled GitHub checks")
    for key in pairs(args) do
      assert(logs_props[key], "Unknown argument: " .. key)
    end
    assert(args.check == nil or (type(args.check) == "string" and args.check:find("%S") ~= nil), "Invalid check")
    local tail_lines = args.tail_lines or 200
    assert(math.type(tail_lines) == "integer" and tail_lines >= 1 and tail_lines <= 1000, "Invalid tail_lines")
    local pr = resolve_pr(ctx, args.url)
    local deadline = os.time() + 40
    return step(deadline, function(done)
      review_api.read(pr, done)
    end, function(snapshot, err)
      assert(snapshot, err or "Could not read pull request")
      local _, runs = summarize_checks(snapshot.statusCheckRollup, snapshot.checkState)
      local matched = {}
      if args.check then
        local needle = naive.str.lower(args.check)
        for _, item in ipairs(runs) do
          if naive.str.lower(item.name) == needle then
            matched[#matched + 1] = item
          end
        end
        if #matched == 0 then
          for _, item in ipairs(runs) do
            if naive.str.lower(item.name):find(needle, 1, true) then
              matched[#matched + 1] = item
            end
          end
        end
      else
        for _, item in ipairs(runs) do
          if failing[item.conclusion] then
            matched[#matched + 1] = item
          end
        end
      end
      local max_checks = 5
      local selected_count = math.min(#matched, max_checks)
      local omitted = #matched - selected_count
      local results = naive.json.decode("[]")
      local budget = selected_count > 0 and (24000 // selected_count) or 24000

      local function fetch(i)
        if i > selected_count then
          return {
            url = pr.url,
            repo = pr.repo,
            number = tonumber(pr.number),
            head_sha = snapshot.headRefOid,
            checks = results,
            omitted = omitted > 0 and omitted or nil,
          }
        end
        local item = matched[i]
        if not item.job_id then
          results[#results + 1] = {
            name = item.name,
            status = item.status,
            conclusion = item.conclusion,
            url = item.url,
            detail = item.url and "Not a GitHub Actions job; open url for logs."
              or "Not a GitHub Actions job; no log URL available.",
          }
          return fetch(i + 1)
        end
        local path = "repos/" .. pr.repo .. "/actions/jobs/" .. item.job_id .. "/logs"
        return step(deadline, function(done)
          github_http.text(path, done)
        end, function(body, lerr)
          if not body then
            results[#results + 1] = {
              name = item.name,
              status = item.status,
              conclusion = item.conclusion,
              url = item.url,
              detail = lerr or "Could not fetch job logs",
            }
          else
            local tailed, truncated = clip_tail(body, tail_lines, budget)
            results[#results + 1] = {
              name = item.name,
              status = item.status,
              conclusion = item.conclusion,
              url = item.url,
              log = tailed,
              truncated = truncated,
            }
          end
          return fetch(i + 1)
        end)
      end
      return fetch(1)
    end)
  end,
})
