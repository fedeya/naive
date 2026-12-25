-- The same modal keys as a conversation, on the rows of the focused list.
local modal = require("naive.modal")
local spec = modal.list.spec
-- A selection is read-only. Do not fall through to the normal interrupt.
spec.visual.x = "ignore"
spec.copied = require("naive.clipboard").yanked

function spec.position()
  local rows = naive.ui.selection()
  if rows then return rows.cursor, rows.anchor, #rows.all end
end

function spec.select(cursor, anchor)
  local rows = naive.ui.selection()
  if not rows then return end
  naive.ui.set_cursor(rows.list, rows.all[cursor].id, anchor and rows.all[anchor].id)
end

function spec.read(first, last)
  local rows = naive.ui.selection()
  if not rows then return end
  local text = rows.text(table.move(rows.all, first, last, 1, {}))
  if text and text:find("%S") then return { kind = "line", text = text } end
  naive.notify("Nothing to copy")
end

function spec.empty() naive.notify("Nothing to select") end

-- Registers are shared, so a put adds to the draft from any pane.
function spec.put(...) return modal.workspace.spec.put(...) end
