local modal = require("naive.modal")
local spec = modal.list.spec
spec.visual.x = "ignore"
spec.copied = require("naive.defaults.registers").yanked

function spec.read(first, last)
  local rows = naive.ui.selection()
  if not rows then return end
  local text = rows.text(table.move(rows.all, first, last, 1, {}))
  if text and text:find("%S") then return { kind = "line", text = text } end
  naive.notify("Nothing to copy")
end

function spec.empty() naive.notify("Nothing to select") end

function spec.put(...) return modal.workspace.spec.put(...) end
