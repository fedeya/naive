-- A plugin can hold on to a resource and show it in several windows.
-- Replace the sample results with the output of a test runner.
local ui = require("naive.ui")
local tests = {
  { name = "Reopen a hidden window", status = "passed" },
  { name = "Keep the cursor after resize", status = "passed" },
  { name = "Restore the last tab", status = "failed", reason = "Expected tab 2, got 1" },
  { name = "Release deleted sessions", status = "passed" },
}

local report = naive.resources.create {
  title = "Test results",
  render = function(win)
    local state = win.state
    state.expanded = state.expanded or {}
    local buf = ui.buffer { expanded = state.expanded }
    for _, test in ipairs(tests) do
      local label = ui.span(test.name)
      if test.reason then
        buf:fold(test.name, { ui.span(" ×  ", "removed"), label }, function()
          buf:line({ ui.span("    " .. test.reason, "warning") })
        end)
      else
        buf:line({ ui.span(" ✓  ", "accent"), label }, { id = test.name })
      end
    end
    buf:map("q", function() naive.windows.close() end)
    return ui.column {
      ui.text({ { ui.span(" Unit tests", "info", true) } }, { height = 1 }),
      buf:view { key = "cases", title = "Test results" },
    }
  end,
}

naive.keymap.set("n", "<leader>T", function()
  naive.windows.open(report, { split = "down" })
end, { desc = "Show test results" })
