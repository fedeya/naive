-- Inspect disk usage and clean idle worktrees
--
-- This file has what both halves share. `daemon.lua` looks at the worktrees and
-- cleans them. `client.lua` has the command and its dialogs.
local M = {}

---@class Naive.WorktreeCleanup
---@field command string[] Trusted program and arguments. Runs in the linked checkout.
---@field after_days? integer Omit for manual cleanup only.

local function policy(root, options)
  assert(
    type(root) == "string" and root:sub(1, 1) == "/" and root:sub(-1) ~= "/",
    "Expected an absolute project root without trailing slash"
  )
  for key in pairs(options) do
    assert(key == "command" or key == "after_days", "Unknown cleanup option: " .. tostring(key))
  end
  local argv, days = options.command, options.after_days
  assert(
    type(argv) == "table" and type(argv[1]) == "string" and argv[1]:sub(1, 1) == "/",
    "Use an absolute cleanup executable"
  )
  local count = 0
  for index, arg in pairs(argv) do
    assert(math.type(index) == "integer" and index > 0 and type(arg) == "string", "Expected an argument list")
    count = count + 1
  end
  for i = 1, count do
    assert(argv[i], "Missing cleanup argument")
  end
  assert(days == nil or (math.type(days) == "integer" and days > 0), "Expected a positive number of idle days")
  return { command = { table.unpack(argv) }, after_days = days }
end

-- The projects that can be cleaned, by root.
---@type table<string, Naive.WorktreeCleanup>
M.policies = {}
-- The halves that are on. Each one sets its own.
M.enabled = {}

function M.is_enabled()
  return (naive.role == "daemon" or M.enabled.client == true) and (naive.role == "client" or M.enabled.daemon == true)
end

---@class Naive.WorktreesOptions
---@field cleanup? table<string, Naive.WorktreeCleanup> By absolute project root.

---Validate every project before a half registers anything, so pack can retry a failed setup.
---@param opts? Naive.WorktreesOptions
function M.configure(opts)
  opts = opts or {}
  for key in pairs(opts) do
    assert(key == "cleanup", "Unknown worktrees option: " .. tostring(key))
  end
  local projects = {}
  for root, options in pairs(opts.cleanup or {}) do
    projects[root] = policy(root, options)
  end
  M.policies = projects
end

---Enable inspection. Only projects with an explicit cleanup policy can run a program.
---@param opts? Naive.WorktreesOptions
function M.setup(opts)
  if M.is_enabled() then
    assert(opts == nil, "Worktrees already enabled")
    return
  end
  naive.on_client(function()
    require("naive.worktrees.client").setup(opts)
  end)
  naive.on_daemon(function()
    require("naive.worktrees.daemon").setup(opts)
  end)
end

return M
