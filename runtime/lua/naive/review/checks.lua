local span = require("naive.ui").span

local function text(value, fallback)
  if type(value) == "string" and value ~= "" then return value end
  return fallback or ""
end

return function(data)
  local runs = type(data.statusCheckRollup) == "table" and data.statusCheckRollup or {}
  local passed, failed, pending = 0, 0, 0
  local lines = {}
  for _, check in ipairs(runs) do
    local state = text(check.conclusion, text(check.state, text(check.status, "PENDING")))
    local mark
    if state == "SUCCESS" then
      passed, mark = passed + 1, span("✓ ", "accent")
    elseif state == "SKIPPED" or state == "NEUTRAL" then
      mark = span("– ", "muted")
    elseif state == "PENDING" or state == "IN_PROGRESS" or state == "QUEUED" or state == "WAITING" then
      pending, mark = pending + 1, span("◷ ", "warning")
    else
      failed, mark = failed + 1, span("✗ ", "removed")
    end
    local name = text(check.name, text(check.context, "Check"))
    lines[#lines + 1] = { span("    "), mark, span(name), span("  " .. state:lower():gsub("_", " "), "muted") }
  end
  local summary = span("No checks", "muted")
  if failed > 0 then summary = span("✗ " .. failed .. " failed", "removed")
  elseif pending > 0 then summary = span("◷ " .. pending .. " pending", "warning")
  elseif #runs > 0 then summary = span("✓ " .. passed .. "/" .. #runs .. " passed", "accent") end
  local badge = #runs > 0 and span(" " .. summary.text:match("^%S+"), summary.style) or nil
  return { summary = summary, lines = lines, badge = badge }
end
