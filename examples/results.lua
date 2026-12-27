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
    return ui.column {
      ui.text({ { ui.span(" Unit tests", "info", true) } }, { height = 1 }),
      ui.document {
        key = "cases",
        buffer = naive.buffers.get_or_create(win.resource, "primary"),
        title = "Test results",
        cursorline = true,
      },
    }
  end,
}

local items = {}
for _, test in ipairs(tests) do
  items[#items + 1] = {
    id = test.name,
    foldable = test.reason ~= nil,
    folded = true,
    lines = {
      {
        id = "title",
        text = test.name,
        prefix = { test.reason and ui.span(" ×  ", "removed") or ui.span(" ✓  ", "accent") },
      },
    },
  }
  if test.reason then
    items[#items + 1] = {
      id = test.name .. "/reason",
      parent = test.name,
      lines = { { id = "reason", spans = { ui.span("    " .. test.reason, "warning") } } },
    }
  end
end
local buffer = naive.buffers.get_or_create(report, "primary")
buffer:replace(items)
naive.keymap.set("n", "q", function()
  naive.windows.close()
end, { buffer = buffer })
naive.keymap.set("n", "<CR>", "za", { buffer = buffer })

naive.keymap.set("n", "<leader>T", function()
  naive.windows.open(buffer, { split = "down" })
end, { desc = "Show test results" })
