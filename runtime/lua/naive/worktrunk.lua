-- Worktrunk asks for permission before creating a worktree. Its approval
-- store covers all project commands, including ones unrelated to switch.
local M = {}
local manual = "Run wt config approvals add in a terminal to review project commands"

local function pending(output)
  local ok, data = pcall(naive.json.decode, output)
  if not ok or type(data) ~= "table" or data.state ~= "approval_required" or type(data.commands) ~= "table" then
    return
  end
  local commands = {}
  for _, item in ipairs(data.commands) do
    if
      type(item) ~= "table"
      or type(item.approved) ~= "boolean"
      or type(item.phase) ~= "string"
      or type(item.template) ~= "string"
      or (item.name ~= nil and type(item.name) ~= "string")
    then
      return
    end
    if not item.approved then
      commands[#commands + 1] = item
    end
  end
  if #commands > 0 then
    return commands
  end
end

local function phase(item)
  return item.phase .. (item.name and " · " .. item.name or "")
end

local actions = {
  { id = "cancel", label = "Cancel" },
  { id = "skip", label = "Skip hooks" },
  { id = "remember", label = "Approve and remember" },
}

local function choose(session, root, commands)
  local summary = #commands == 1 and phase(commands[1]) or #commands .. " commands"
  local lines, shown = { "Worktrunk · " .. root .. " · " .. summary }, {}
  for i, item in ipairs(commands) do
    lines[#lines + 1] = item.template
    shown[i] = { title = phase(item), template = item.template }
  end
  return require("naive.checkouts").approval(session, table.concat(lines, "\n"), actions, {
    view = "worktrunk", data = { root = root, commands = shown },
  })
end

local function preparing(session)
  local current = naive.sessions.list({ id = session.id })[1]
  return current and current.status == "preparing"
end

function M.review(argv, root, opts, report, session)
  local list = { "wt", "config", "approvals", "list", "--format=json" }
  local options = { cwd = root, env = opts.env, timeout = 10000 }
  local result = naive.system(list, options)
  local commands = not result.error and result.code == 0 and pending(result.stdout)
  if not commands or not session or session.ready then
    return nil, manual
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  report("Review Worktrunk commands")
  local choice = choose(session, root, commands)
  if choice ~= "remember" and choice ~= "skip" then
    return nil, "Worktree creation canceled"
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  if choice == "skip" then
    argv[#argv + 1] = "--no-hooks"
    return argv
  end

  -- Feed both operations the same file bytes. An edit between verification
  -- and saving cannot give approval to a command the user never saw.
  report("Checking Worktrunk commands")
  local env = {}
  for key, value in pairs(opts.env or {}) do
    env[key] = value
  end
  local path = env.WORKTRUNK_PROJECT_CONFIG_PATH or os.getenv("WORKTRUNK_PROJECT_CONFIG_PATH") or ".config/wt.toml"
  if path:sub(1, 1) ~= "/" then
    path = root .. "/" .. path
  end
  local file = naive.system({ "cat", path }, { cwd = root, binary = true, timeout = 10000 })
  if file.error or file.code ~= 0 or file.stdout == "" then
    return nil, manual
  end
  env.WORKTRUNK_PROJECT_CONFIG_PATH = "/dev/stdin"
  local snapshot = { cwd = root, env = env, stdin = file.stdout, timeout = 10000 }
  local check = naive.system(list, snapshot)
  if check.error or check.code ~= 0 then
    return nil, manual
  end
  if check.stdout ~= result.stdout then
    return nil, "Worktrunk commands changed · retry to review them"
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  local saved = naive.system({ "wt", "config", "approvals", "add", "--yes" }, snapshot)
  if saved.error or saved.code ~= 0 then
    return nil, "Could not save approvals · " .. manual
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  return argv
end

return M
