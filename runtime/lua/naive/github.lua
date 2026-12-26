-- Discover PRs only for separate checkouts. Sessions in the project itself
-- can share a branch even when they are working on unrelated tasks.
local waits = require("naive.waits.pull_request")
local M = {}
local group = naive.group("github", { clear = true })
local pr = "^https://github%.com/([%w_.-]+/[%w_.-]+)/pull/(%d+)$"

local function repository(remote)
  local url = remote:lower():gsub("/$", ""):gsub("%.git$", "")
  local path = url:match("^https://github%.com/(.+)$")
    or url:match("^git@github%.com:(.+)$")
    or url:match("^ssh://git@github%.com/(.+)$")
  return path and path:match("^[%w_.-]+/[%w_.-]+$")
end

-- Open PRs that GitHub cannot merge into their base, by lowercase URL. The
-- link keeps its `open` state. After a restart the next check fills this again.
local conflicts = {}

---@param session Naive.Session
function M.pull_requests(session)
  local entries = {}
  for url, state in pairs(session.links) do
    local _, number = url:match(pr)
    if number and state ~= "unlinked" then
      local conflicting = state == "open" and conflicts[url:lower()] or nil
      entries[#entries + 1] = {
        url = url, number = number, state = state,
        label = "#" .. number .. " " .. (conflicting and "conflicts" or state), conflicting = conflicting,
      }
    end
  end
  table.sort(entries, function(a, b)
    if a.label == b.label then return a.url < b.url end
    return a.label < b.label
  end)
  return entries
end

function M.label(session)
  local labels = {}
  for i, entry in ipairs(M.pull_requests(session)) do labels[i] = entry.label end
  return table.concat(labels, " · ")
end

-- Linked PRs that can still change.
local function tracked(session)
  local urls = {}
  for url, state in pairs(session.links) do
    if (state == "open" or state == "linked") and url:match(pr) then urls[#urls + 1] = url end
  end
  table.sort(urls)
  return urls
end

local function tracking(session) return #tracked(session) > 0 end

local function conflicting(session)
  for _, url in ipairs(tracked(session)) do
    if conflicts[url:lower()] then return true end
  end
  return false
end

-- A PR with conflicts waits for you. Any other open one waits for somebody else.
local organize = require("naive.sessions")
organize.add_section({
  name = "Conflicts", mark = require("naive.conversation").icons.needs_input, match = conflicting,
}, "Working")
organize.add_section({ name = "In review", folded = true, match = tracking }, "Idle")

local function dedicated(session)
  return not session.parent and session.cwd ~= session.root
end

local function eligible(session, manual)
  return session.ready and session.stage == nil
    and (manual or dedicated(session) or tracking(session))
end

-- Ignore already completed work on a reused branch. Only a transition
-- from an observed open PR can settle a session, even after a restart.
---@param states table<string, string> By URL, as GitHub names them.
---@param listed table<string, boolean> URLs of the current branch, which can be new to the session.
---@param merges table<string, string> By URL, whether GitHub can merge it into its base.
local function apply(session, states, listed, manual, merges)
  local merged, changed = {}, false
  for url, state in pairs(states) do
    local before = conflicts[url:lower()]
    -- GitHub answers UNKNOWN while it works this out. Keep the last answer.
    if state ~= "OPEN" then conflicts[url:lower()] = nil
    elseif merges[url] == "CONFLICTING" then conflicts[url:lower()] = true
    elseif merges[url] == "MERGEABLE" then conflicts[url:lower()] = nil end
    if before ~= conflicts[url:lower()] then changed = true end
    local old = session.links[url]
    local known = old == "open" or old == "linked"
    local discover = listed[url] and (manual or dedicated(session) and old ~= "unlinked")
    local terminal = state == "MERGED" or state == "CLOSED"
    -- During a turn confirm new links, but defer settlement until it ends.
    if state == "OPEN" and (discover or known) or terminal and known and not session.busy then
      state = state:lower()
      if old ~= state then
        changed = true
        naive.sessions.set_link(session.id, url, state)
        session.links[url] = state
        if state == "merged" and old == "open" then table.insert(merged, url) end
      end
    end
  end
  if #merged > 0 then naive.emit("github.merged", { session = session, urls = merged }) end
  return changed
end

-- PRs of this branch and repository, under the spelling the session already uses.
local function branch_states(session, repo, branch, output)
  local states, listed, merges = {}, {}, {}
  for line in output:gmatch("[^\r\n]+") do
    local head, url, state, merge = line:match("^([^\t]+)\t([^\t]+)\t(%u+)\t?(%u*)$")
    local owner = url and url:match(pr)
    if head == branch and owner and owner:lower() == repo then
      for key in pairs(session.links) do
        if key:lower() == url:lower() then url = key break end
      end
      states[url], listed[url], merges[url] = state, true, merge
    end
  end
  return states, listed, merges
end

-- Re-read the session after I/O. The user may have sent another prompt,
-- changed stages or deleted the session while GitHub was responding.
local function current(snapshot, manual)
  local s = naive.sessions.list({ id = snapshot.id, writable = true })[1]
  if s and s.cwd == snapshot.cwd and eligible(s, manual)
    and s.updated_at == snapshot.updated_at and (not s.busy or snapshot.busy) then return s end
end

naive.group("auto_settle", { clear = true }):on("github.merged", function(event)
  if naive.g.auto_settle == false then return end
  local live = current(event.session, true)
  if not live or live.busy or live.has_draft or tracking(live) then return end
  -- A prompt that waited for the merge still has work to do here.
  for _, url in ipairs(event.urls) do
    if waits.awaits(live, url) then return end
  end
  for _, url in ipairs(event.urls) do
    if live.links[url] == "merged" then return naive.sessions.set_stage(live.id, "settled") end
  end
end, { desc = "Settle after the last open PR merges" })

local function check(session, manual, done)
  local changed = false
  local function run(argv, next, fail)
    naive.system(argv, {
      cwd = session.cwd, timeout = 15000, env = { GH_PROMPT_DISABLED = "1" },
    }, function(result)
      if result.error or result.code ~= 0 then
        (fail or done)(result.error or result.stderr:match("[^\r\n]+") or "PR lookup failed")
      else
        next((result.stdout:gsub("[\r\n]+$", "")))
      end
      if not changed and not manual then naive.ui.skip_redraw() end
    end)
  end
  local branch_command = { "git", "branch", "--show-current" }
  run({ "git", "remote", "get-url", "origin" }, function(remote)
    local repo = repository(remote)
    if not repo then return done("Expected a github.com origin") end
    run(branch_command, function(branch)
      if branch == "" then return done("No current branch") end
      run({
        "gh", "pr", "list", "--repo", "github.com/" .. repo, "--head=" .. branch,
        "--state", "all", "--limit", "50", "--json", "url,state,headRefName,isCrossRepository,mergeable",
        "--jq", ".[] | select(.isCrossRepository == false) | [.headRefName, .url, .state, .mergeable] | @tsv",
      }, function(output)
        local linked = current(session, manual)
        if not linked then return done("Session or branch changed") end
        local states, listed, merges = branch_states(linked, repo, branch, output)
        local problem
        local function finish()
          run(branch_command, function(now)
            local live = current(session, manual)
            if not live or now ~= branch then return done("Session or branch changed") end
            changed = apply(live, states, listed, manual, merges)
            done(problem, live)
          end)
        end
        -- A session can also link PRs from other branches and repositories.
        local others = {}
        for _, url in ipairs(tracked(linked)) do
          if not states[url] then others[#others + 1] = url end
        end
        local function view(i)
          local url = others[i]
          if not url then return finish() end
          run({
            "gh", "pr", "view", url, "--json", "state,mergeable", "--jq", "[.state, .mergeable] | @tsv",
          }, function(line)
            states[url], merges[url] = line:match("^(%u+)\t?(%u*)$")
            view(i + 1)
          end, function(reason)
            problem = problem or reason
            view(i + 1)
          end)
        end
        view(1)
      end)
    end)
  end)
end

-- One lookup at a time, even when several agents finish together.
local queue, failures, running = {}, {}, false
local next_scan = os.time() + 1
local next_check = next_scan
local function scan()
  naive.ui.skip_redraw()
  if naive.g.github ~= false then naive.emit("github.scan") end
end

-- A merge often follows a turn. Keep idle worktrees and failed lookups
-- on the normal discovery schedule.
local function recent(s, now)
  return not failures[s.id] and now - s.updated_at // 1000000 < 5 * 60
end

local function advance()
  local job = table.remove(queue, 1)
  if job then
    running = true
    local function resume()
      naive.ui.skip_redraw()
      advance()
    end
    -- Check ownership only when a queued scan reaches this session. Yield
    -- between stale entries so one scan cannot monopolize the input loop.
    if job.scan and not current(job.session) then return naive.defer(0, resume, true) end
    return check(job.session, job.manual, function(err, live)
      local id = job.session.id
      failures[id] = err and (failures[id] or 0) + 1 or nil
      -- Apply the writes before checking which links still need a watcher.
      naive.defer(0, resume, true)
      if not job.manual then return end
      if err then return naive.notify(err) end
      local label = M.label(live)
      naive.notify(label ~= "" and label or "No open pull requests for this branch")
    end)
  end
  running = false
  if naive.g.github == false then return end
  local now = os.time()
  local watch, fast = false, false
  for _, s in ipairs(naive.sessions.list({ link_prefix = "https://github.com/" })) do
    -- A removed worktree or expired login must not keep the daemon up forever.
    local quick = not s.busy and recent(s, now)
    if (quick or not watch) and eligible(s) and tracking(s) and (failures[s.id] or 0) < 3
      and naive.sessions.list({ id = s.id, writable = true })[1] then
      watch = true
      if quick then fast = true break end
    end
  end
  -- A manual check or turn completion can change whether the server should
  -- stay up. Keep the deadline for the rest of the workspace.
  next_check = fast and math.min(next_check, now + 15) or next_scan
  local delay = math.max(0, math.min(120, next_check - now))
  naive.defer(delay * 1000, scan, watch)
end

group:on("github.scan", function()
  naive.ui.skip_redraw()
  if naive.g.github == false then return end
  local now = os.time()
  local discover = next_check == next_scan or now >= next_scan
  if discover then next_scan = now + 120 end
  next_check = next_scan
  -- Filter idle worktrees in memory before probing locks on disk.
  local opts = not discover and { link_prefix = "https://github.com/" } or nil
  for _, s in ipairs(naive.sessions.list(opts)) do
    local due = discover and s.saved or (discover or recent(s, now)) and tracking(s)
    if due and eligible(s) and not s.busy then
      queue[#queue + 1] = { session = s, scan = true }
    end
  end
  if not running then advance() end
end, { desc = "Check tracked pull requests" })

local function refresh(id)
  local manual = id == nil
  local s = naive.sessions.list({ id = id or naive.windows.session(), writable = true })[1]
  if s and eligible(s, manual) and (not s.busy or not manual and tracking(s)) then
    table.insert(queue, 1, { session = s, manual = manual })
    if not running then advance() end
  elseif manual then
    naive.notify(s and s.busy and "Wait for the current turn to finish" or "Open an active, writable session first")
  end
end

-- Agent links are visible immediately. Only GitHub can promote a link
-- to open, which is required before a merge can settle the session.
local function link_url(ctx, args)
  assert(type(args.url) == "string" and args.url:match(pr) and #args.url <= 512,
    "Expected https://github.com/owner/repo/pull/number")
  for key in pairs(args) do assert(key == "url", "Only url is accepted") end
  for url in pairs(ctx.links) do
    if url:lower() == args.url:lower() then return url end
  end
  return args.url
end

function M.link(ctx, args)
  local url = link_url(ctx, args)
  local state = ctx.links[url]
  if not state or state == "unlinked" then
    state = "linked"
    naive.sessions.set_link(ctx.session, url, state)
    if naive.g.github ~= false then naive.emit("github.link", { session_id = ctx.session, url = url }) end
  end
  return { url = url, state = state }
end

function M.unlink(ctx, args)
  local url = link_url(ctx, args)
  -- Remember explicit exclusions so discovery cannot immediately undo them.
  if ctx.links[url] and ctx.links[url] ~= "unlinked" then
    naive.sessions.set_link(ctx.session, url, "unlinked")
  end
  return { url = url, unlinked = true }
end

function M.refresh() refresh(nil) end

-- Viewing a link alone never associates that pull request with the session.
function M.refresh_link(id, url)
  if naive.g.github == false then return end
  local session = naive.sessions.list({ id = id })[1]
  if session and (session.links[url] == "open" or session.links[url] == "linked") then return refresh(id) end
end

group:on("github.link", function(event)
  if naive.g.github ~= false then refresh(event.session_id) end
end, { desc = "Verify linked pull request" })

group:on("session.finish", function(event)
  if naive.g.github ~= false then refresh(event.session.id) end
end, { desc = "Refresh pull requests" })
naive.defer(1000, scan)
return M
