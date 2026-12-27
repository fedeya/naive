local worktrees = require("naive.worktrees")
local M = {}

---Ask the daemon while a notice says that it takes time.
---@param method string
---@param args table
---@param target {host?: string}
---@return any result
---@return string? reason
local function measured(method, args, target)
  local progress = naive.notify("Measuring worktrees", { kind = "loading" })
  local result, reason = naive.bridge.call(method, args, nil, target)
  if progress then
    progress:close()
  end
  if result and result.problem then
    naive.notify(result.problem)
  end
  return result, reason
end

local function command(arg)
  if arg and arg ~= "" and arg ~= "size" then
    return naive.notify("Use :worktrees or :worktrees size")
  end
  local active = naive.sessions.list({ active = true })[1]
  local root = active and active.root
  if not root then
    return naive.notify("Open a project first")
  end
  local sizes = arg == "size"
  local target = { host = active.host }
  local request, listed, reason = { root = root, sizes = sizes }, nil, nil
  if sizes then
    listed, reason = measured("worktrees.list", request, target)
  else
    listed, reason = naive.bridge.call("worktrees.list", request, nil, target)
  end
  if not listed then
    return naive.notify(reason)
  end
  local policy = listed.policy
  local row = naive.ui.select(listed.rows, {
    header = "Worktrees",
    prompt = require("naive.projects").on(root, active.host),
    expanded = true,
    empty = "No linked worktrees",
    action = "inspect",
    search_detail = true,
    format_item = function(item)
      local detail = item.size and item.size .. " · " .. item.state or item.state
      return item.branch or item.path:match("[^/]+$"), detail
    end,
    preview = function(item)
      local action = not item.days and "Protected"
        or not policy and "Cleanup not configured"
        or policy.after_days and ("Auto cleanup after %d idle days"):format(policy.after_days)
        or "Manual cleanup"
      return item.path
        .. "\n\n"
        .. item.state
        .. "\n"
        .. action
        .. (item.size and "\n\nDisk usage · " .. item.size or "\n\nEnter to measure disk usage")
    end,
  })
  if not row then
    return
  end
  if not row.size then
    local inspected, why = measured("worktrees.inspect", { root = root, snapshot = row.snapshot }, target)
    if not inspected then
      return naive.notify(why)
    end
    row = inspected.row
  end
  local choices = { "Close" }
  if row.days and policy then
    choices[2] = "Run cleanup"
  end
  local choice = naive.ui.select(choices, {
    preset = "select",
    header = row.size or "Size unavailable",
    prompt = row.path,
    action = "choose",
    format_item = function(item)
      if item == choices[2] then
        return "Run cleanup · " .. table.concat(policy.command, " ")
      end
      return "Close · " .. row.state
    end,
  })
  if choice == "Run cleanup" then
    local ok, why = naive.bridge.call("worktrees.clean", { root = root, snapshot = row.snapshot }, nil, target)
    naive.notify(ok and "Cleanup completed" or why, { kind = ok and "success" or "error" })
  end
end

---@param opts? Naive.WorktreesOptions
function M.setup(opts)
  if worktrees.enabled.client then
    return
  end
  worktrees.configure(opts)
  naive.commands.add("worktrees", command, { desc = "Inspect linked worktrees [size]", args = "optional" })
  worktrees.enabled.client = true
end

return M
