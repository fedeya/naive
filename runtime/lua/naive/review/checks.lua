local span = require("naive.ui").span
local timestamp = require("naive.timestamp")
local M = {}

local function text(value, fallback)
  if type(value) == "string" and value ~= "" then return value end
  return fallback or ""
end

local function state(check)
  return text(check.conclusion, text(check.state, text(check.status, "PENDING")))
end

local function outcome(status)
  if status == "SUCCESS" then return "passed" end
  if status == "SKIPPED" or status == "NEUTRAL" then return "skipped" end
  if status == "PENDING" or status == "IN_PROGRESS" or status == "QUEUED"
    or status == "WAITING" or status == "REQUESTED" then return "pending" end
  return "failed"
end

local icons = {
  passed = span("✓ ", "accent"), skipped = span("– ", "muted"),
  pending = span("◷ ", "warning"), failed = span("✗ ", "removed"),
}

function M.collect(data)
  local passed, failed, pending = 0, 0, 0
  local items, groups = {}, {}
  local runs = type(data.statusCheckRollup) == "table" and data.statusCheckRollup or {}
  for _, check in ipairs(runs) do
    local status = state(check)
    local result = outcome(status)
    if result == "passed" then passed = passed + 1
    elseif result == "failed" then failed = failed + 1
    elseif result == "pending" then pending = pending + 1 end
    local job = {
      name = text(check.name, text(check.context, "Check")), status = status,
      start = timestamp(check.startedAt), finish = timestamp(check.completedAt),
      url = text(check.detailsUrl):match("^https://github%.com/[^/]+/[^/]+/actions/runs/%d+/job/%d+.*$"),
    }
    local suite = check.checkSuite
    local run = type(suite) == "table" and suite.workflowRun
    if type(run) == "table" and run.id then
      local group = groups[run.id]
      if not group then
        group = {
          key = "run:" .. run.id, jobs = {}, status = state(suite),
          name = (type(run.workflow) == "table" and run.workflow.name or "Actions") .. " #" .. run.runNumber,
        }
        groups[run.id], items[#items + 1] = group, group
      end
      -- updatedAt can change long after a run finishes. Measure wall time
      -- across the jobs, including any overlap between parallel jobs.
      if job.start and (not group.start or job.start < group.start) then group.start = job.start end
      if suite.status == "COMPLETED" and job.finish and (not group.finish or job.finish > group.finish) then
        group.finish = job.finish
      end
      group.jobs[#group.jobs + 1] = job
    else items[#items + 1] = job end
  end
  local summary = span("No checks", "muted")
  if failed > 0 then summary = span("✗ " .. failed .. " failed", "removed")
  elseif pending > 0 then summary = span("◷ " .. pending .. " pending", "warning")
  elseif #runs > 0 then summary = span("✓ " .. passed .. "/" .. #runs .. " passed", "accent") end
  local badge = #runs > 0 and span(" " .. summary.text:match("^%S+"), summary.style) or nil
  return {
    summary = summary, items = items, badge = badge, pending = pending > 0,
    passed = passed > 0 and pending == 0 and failed == 0 and data.checkState == "SUCCESS",
    failed = failed > 0 or data.checkState == "FAILURE" or data.checkState == "ERROR",
  }
end

local function elapsed(item, now)
  if not item.start or (not item.finish and outcome(item.status) ~= "pending") then return "" end
  local seconds = math.floor(math.max(0, (item.finish or now) - item.start))
  if seconds >= 3600 then return ("%dh %02dm"):format(seconds // 3600, seconds // 60 % 60) end
  if seconds >= 60 then return ("%dm %02ds"):format(seconds // 60, seconds % 60) end
  return seconds .. "s"
end

function M.render(checks, buffer, cells)
  local now = os.time()
  local function line(item, prefix)
    local icon, duration = icons[outcome(item.status)], elapsed(item, now)
    local status = "  " .. item.status:lower():gsub("_", " ")
    local room = cells - naive.str.width(prefix .. icon.text .. duration) - 1
    if naive.str.width(item.name .. status) > room then status = "" end
    local name = naive.str.truncate(item.name:gsub("%c", " "), math.max(1, room - #status))
    local gap = math.max(1, room - naive.str.width(name .. status) + 1)
    return { span(prefix, "muted"), icon, span(name, "text", item.jobs ~= nil), span(status, "muted"),
      span(string.rep(" ", gap) .. duration, "muted") }
  end
  for _, item in ipairs(checks.items) do
    if item.jobs then
      local prefix = buffer:open(item.key) and "▾ " or "▸ "
      buffer:fold(item.key, line(item, prefix), function()
        for _, job in ipairs(item.jobs) do buffer:line(line(job, "    "), { url = job.url }) end
      end)
    else buffer:line(line(item, "  "), { url = item.url }) end
  end
end

return M
