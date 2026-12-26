-- Where new sessions run. Replace `create` from init.lua.

---@class Naive.Checkout
---@field cwd string Where the agent runs.
---@field project? string Absolute path that groups the session. Defaults to the chosen project.

---A function that calls `done` once with a checkout, or with nil and a reason.
---The session is already open. It shows the last step passed to `report`.
---@alias Naive.CheckoutSource fun(path: string, done: fun(checkout?: Naive.Checkout, reason?: string), report: fun(step: string), session?: Naive.Session)

---@class Naive.WorktreeOptions
---@field base? string Revision where the branch starts. With remote, the name of a branch there.
---@field remote? string Fetch from this remote first and start at its version. Uses the default branch without base.
---@field env? table<string, string> Added to the inherited environment.
---@field timeout? integer Milliseconds. Ten minutes by default.

local M = {}

local function random_id() return ("%08x"):format(math.random(0, 0xffffffff)) end

local accents = {
  ["á"] = "a", ["é"] = "e", ["í"] = "i", ["ó"] = "o", ["ú"] = "u", ["ü"] = "u", ["ñ"] = "n",
  ["Á"] = "a", ["É"] = "e", ["Í"] = "i", ["Ó"] = "o", ["Ú"] = "u", ["Ü"] = "u", ["Ñ"] = "n",
}

local function slug(title)
  local text = title:gsub(utf8.charpattern, accents):lower():gsub("[^a-z0-9]+", "-"):gsub("^-", ""):sub(1, 48):gsub("-$", "")
  if text ~= "" then return text end
end

-- Check local and known remote branches without contacting a remote.
local function available(cwd, name)
  local refs = naive.system({
    "git", "for-each-ref", "--count=1", "--format=%(refname)",
    "refs/heads/" .. name, "refs/remotes/*/" .. name,
  }, { cwd = cwd, timeout = 10000 })
  if refs.error or refs.code ~= 0 then return end
  return refs.stdout ~= "" and name .. "-" .. random_id():sub(1, 4) or name
end

---@param session? Naive.Session
---@param root? string
---@param suggestion? string
---@return string branch
local function default_branch(session, root, suggestion)
  local name = session and session.title and slug(session.title)
  if type(suggestion) == "string" and #suggestion <= 48 and slug(suggestion) == suggestion then
    name = suggestion
  end
  if name then return available(root or session.cwd, "naive/" .. name) or "naive/" .. random_id() end
  return "naive/" .. random_id()
end

M.branch = default_branch

---Work in the project itself. Its sessions share their files.
---@type Naive.CheckoutSource
function M.directory(path, done) done({ cwd = path }) end

---Tools explain a failure in the line they mark as an error.
---@param result Naive.ProcessResult
---@param stderr? string[] Lines received while it ran.
---@return string
local function failure(result, stderr)
  if result.error then return result.error end
  local last
  local text = stderr and #stderr > 0 and table.concat(stderr, "\n") or result.stderr
  for line in text:gsub("\27%[[%d;]*m", ""):gmatch("[^\r\n]+") do
    local message = line:match("^✗%s*(.+)") or line:match("^fatal: (.+)") or line:match("^error: (.+)")
    if message then return message end
    last = line
  end
  return last or ("exit code %s"):format(result.code or "unknown")
end

---The latest step in what a tool prints, without symbols, colors or paths.
---Indented lines are details of the previous one.
---@param lines string[]
---@return string?
local function latest_step(lines)
  for i = #lines, 1, -1 do
    local line = lines[i]:gsub("\27%[[%d;]*m", "")
    if line:match("^%S") then
      return (line:gsub("^[\128-\255]+%s+", ""):gsub(" @ .*$", ""))
    end
  end
end

---@param list string Output of `git worktree list --porcelain`.
---@param branch string
---@return string?
local function find(list, branch)
  local path
  for line in list:gmatch("[^\r\n]+") do
    path = line:match("^worktree (.+)") or path
    if line == "branch refs/heads/" .. branch then return path end
  end
end

---Find where the new branch starts. A project without the remote uses its
---local revisions. Never fall back to them when the remote cannot be reached.
---@param root string
---@param opts Naive.WorktreeOptions
---@param report fun(step: string)
---@return string? base, string? reason
local function resolve_base(root, opts, report)
  local remote = opts.remote
  if not remote then return opts.base end
  -- Nobody can answer a password prompt here.
  local env = { GIT_TERMINAL_PROMPT = "0" }
  for name, value in pairs(opts.env or {}) do env[name] = value end
  local function git(args)
    local result = naive.system({ "git", table.unpack(args) }, { cwd = root, env = env, timeout = 60000 })
    if result.error or result.code ~= 0 then return nil, failure(result) end
    return result.stdout
  end

  local remotes, reason = git({ "remote" })
  if not remotes then return nil, reason end
  if not ("\n" .. remotes):find("\n" .. remote .. "\n", 1, true) then return opts.base end
  local name = opts.base
  if not name then
    report("Looking for the default branch of " .. remote)
    -- Ask the remote, because the local copy of its HEAD can be old or missing.
    local refs, err = git({ "ls-remote", "--symref", "--", remote, "HEAD" })
    if not refs then return nil, err end
    name = refs:match("^ref: refs/heads/([^\t\n]+)\tHEAD")
    if not name then return nil, remote .. " has no default branch · set base" end
  end
  report("Fetching " .. remote .. "/" .. name)
  -- Leave FETCH_HEAD alone, because a pull in the project may be using it.
  local _, err = git({
    "fetch", "--no-tags", "--no-write-fetch-head", "--", remote,
    ("+refs/heads/%s:refs/remotes/%s/%s"):format(name, remote, name),
  })
  if err then return nil, err end
  return remote .. "/" .. name
end

local function source(command, opts, recover)
  opts = opts or {}
  return function(path, done, report, session)
    -- HEAD:./ exists only if Git tracks this directory. An untracked one can
    -- sit inside an unrelated repository.
    report("Checking repository")
    local repository = naive.system({
      "git", "rev-parse", "--path-format=absolute",
      "--show-prefix", "--show-toplevel", "--git-common-dir", "HEAD:./",
    }, { cwd = path, timeout = 10000 })
    if repository.error then return done(nil, repository.error) end
    if repository.code ~= 0 then return M.directory(path, done) end
    local prefix, root, common = repository.stdout:match("^([^\n]*)\n([^\n]*)\n([^\n]*)\n")
    -- From another worktree, the project is still the main one.
    root = common:match("^(.+)/%.git$") or root
    local inside = prefix ~= "" and "/" .. prefix:gsub("/$", "") or ""

    -- A custom naming rule needs no model request before checkout.
    local naming
    if M.branch == default_branch and session and session.queued and not session.title then
      naming = require("naive.titles").prepare(session)
    end
    local base, reason = resolve_base(root, opts, report)
    if reason then return done(nil, reason) end
    local branch = M.branch(session, root, naming and naming(report))
    local function create(argv)
      report("Creating worktree " .. branch)
      ---@type string[]
      local stderr = {}
      local created = naive.system(argv, {
        cwd = root, env = opts.env, timeout = opts.timeout or 600000,
        on_stderr = function(lines)
          table.move(lines, 1, #lines, #stderr + 1, stderr)
          local step = latest_step(lines)
          if step then report(step) end
        end,
      })
      -- Ask Git for the path, so the program can choose it and print anything.
      local list = naive.system({ "git", "worktree", "list", "--porcelain" }, {
        cwd = root, timeout = 10000,
      })
      local worktree = find(list.stdout, branch)
      if created.code ~= 0 or created.error then
        local why = failure(created, stderr)
        if worktree then return nil, ("%s · kept %s"):format(why, worktree) end
        return nil, why, list.code == 0 and not list.error
      end
      return worktree
    end

    local argv = command(root, branch, base)
    local worktree, why, absent = create(argv)
    if absent and recover then
      local retry, problem = recover(why, argv, root, opts, report, session)
      if not retry then return done(nil, problem) end
      worktree, why = create(retry)
    end
    if why then return done(nil, why) end
    if not worktree then return done(nil, "No worktree for " .. branch) end
    done({ cwd = worktree .. inside, project = root .. inside })
  end
end

---Use any program that creates a Git worktree for a new branch. Directories
---without a commit to start from are used as they are.
---@param command fun(root: string, branch: string, base?: string): string[] Runs in root.
---@param opts? Naive.WorktreeOptions
---@return Naive.CheckoutSource
function M.worktree(command, opts)
  return source(command, opts)
end

---Use Git alone. Worktrees start at the commit checked out in the project,
---unless opts say otherwise.
---@param opts? Naive.WorktreeOptions|{directory?: string} An absolute directory for the worktrees.
---@return Naive.CheckoutSource
function M.git(opts)
  opts = opts or {}
  return M.worktree(function(root, branch, base)
    local directory = opts.directory or require("naive.paths").data() .. "/worktrees"
    local path = ("%s/%s/%s"):format(directory, root:match("([^/]+)$"), (branch:gsub("/", "-")))
    return { "git", "worktree", "add", "--no-track", "-b", branch, "--", path, base or "HEAD" }
  end, opts)
end

---Use https://worktrunk.dev with its own paths and hooks. Worktrees start at
---the local default branch, unless opts say otherwise.
---@param opts? Naive.WorktreeOptions
---@return Naive.CheckoutSource
function M.worktrunk(opts)
  return source(function(_, branch, base)
    local command = { "wt", "switch", "--create", branch, "--no-cd" }
    if base then
      command[#command + 1] = "--base"
      command[#command + 1] = base
    end
    return command
  end, opts, function(reason, ...)
    if not reason:match("^Cannot prompt for approvals? in non%-interactive environment") then return nil, reason end
    return require("naive.worktrunk").review(...)
  end)
end

---@type Naive.CheckoutSource
M.create = M.directory

---@type fun(id: Naive.SessionId, terminal: boolean)?
M.on_create = nil
---@type fun(id: Naive.SessionId)?
M.on_submit = naive.sessions.prepare

-- Setup can need input before a backend turn exists. Keep the continuation
-- with its session and ignore callbacks from an earlier attempt.
local approvals = {}

---@class Naive.CheckoutApproval: Naive.RequestSpec
---@field session Naive.SessionId
---@field description string
---@field open fun(index?: integer)

---@param session? Naive.Session
---@return Naive.CheckoutApproval?
function M.pending(session)
  return session and session.status == "preparing" and approvals[session.id] or nil
end

---Pause a checkout for an inline choice. The detail view can be closed and reopened.
---@param session Naive.Session
---@param title string
---@param actions Naive.RequestAction[]
---@param review fun(answer: fun(index: integer))
---@return string
function M.approval(session, title, actions, review)
  local id = session.id
  return naive.task.wait(function(done)
    local item = { id = "checkout", kind = "approval", session = id, title = title, description = "", actions = actions }
    local function clear()
      if approvals[id] == item then approvals[id] = nil end
    end
    local function answer(index)
      if approvals[id] ~= item or not actions[index] then return end
      clear()
      done(actions[index].id)
    end
    function item.open(index)
      if approvals[id] ~= item then return end
      if index then return answer(index) end
      review(answer)
    end
    approvals[id] = item
    return clear
  end)
end

---A program needs its working directory before the first prompt.
---@param id Naive.SessionId
---@param terminal boolean
function M.created(id, terminal)
  if M.on_create then return M.on_create(id, terminal) end
  if terminal then naive.sessions.prepare(id) end
end

---The host calls this once it has reserved the session for setup. A listener
---can replace the source for one session.
---@param id Naive.SessionId
---@param path string
function M.prepare(id, path)
  approvals[id] = nil
  local session
  for _, item in ipairs(naive.sessions.list()) do
    if item.id == id then session = item end
  end
  local event = naive.dispatch("session.before_prepare", { session = session, source = M.create })
  event.source(path, function(checkout, reason)
    if checkout then return naive.sessions.place(id, checkout) end
    naive.sessions.fail(id, reason or "unknown error")
  end, function(step) naive.sessions.report(id, step) end, session)
end

---Stop waiting and use the project itself for the active session.
function M.here()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active and not session.ready then
      approvals[session.id] = nil
      return naive.sessions.place(session.id, { cwd = session.root })
    end
  end
  naive.notify("This session already has a directory")
end

return M
