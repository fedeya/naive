-- A list from a plugin, without any code for selections.
local app = naive.headless.new({ width = 100, height = 20 })
app:open("/work/source")
app:submit("question")
app:notify("reply", { session = 1, text = "answer" })
app:feed("<Esc><Esc><C-h>gg")
local function cursor(id, anchor)
  local at = app:lua(('local at = naive.ui.cursor(); assert(at.list:match("^@window:%d+:results$")); return tostring(at.id) .. " " .. tostring(at.anchor)'))
  assert(at:find(id .. " " .. tostring(anchor), 1, true), at)
end
local function register(text)
  app:lua(("local got = require('naive.modal').get().text; assert(got == %q, got)"):format(text))
end
local function shaded()
  local want, rows = app:lua('=naive.ui.highlight.get("text.selected").bg'):match("#%x+"), {}
  for x, y, _, _, bg in app:cells() do
    if x == 5 and bg == want then rows[#rows + 1] = y end
  end
  return table.concat(rows, " ")
end

cursor("item1", nil)
app:feed("vj")
cursor("item2", "item1")
assert(app:screen():find("VISUAL", 1, true), app:screen())
-- Both lines of both rows, including the one with its own background.
assert(shaded() == "0 1 2 3", shaded())
app:lua("assert(naive.g.marked)")
-- A shortcut for one item must not run on a selection.
app:feed("c")
app:lua("assert(not naive.g.shortcut)")
app:feed("y")
cursor("item1", nil)
register("result 1\n  detail\nresult 2\n  detail")
assert(shaded() == "" and app:screen():find("NORMAL", 1, true), app:screen())
app:feed("c")
app:lua("assert(naive.g.shortcut == 1)")

-- Escape ends the selection and stays on the list. Ends swap and counts work.
app:feed("v2jo")
cursor("item1", "item3")
app:feed("<Esc>")
cursor("item1", nil)
app:feed("vjgx")
app:lua('assert(naive.g.picked == "item1 item2")')
app:feed("<Esc>")
-- Page jumps extend, and activating a row ends the selection.
app:feed("ggv<C-d>")
app:lua('assert(naive.ui.cursor().anchor == "item1" and naive.ui.cursor().id ~= "item1")')
app:feed("<CR>")
app:lua("assert(naive.g.activated and not naive.ui.cursor().anchor)")

-- The register is shared with the draft.
app:feed("ggyyp")
app:lua('local draft = naive.sessions.draft(1); assert(draft == "result 1\\n  detail", draft)')
app:feed("yiz")
app:lua('assert(select(2, require("naive.modal").get().text:gsub("result", "")) == 6)')

-- A refresh can remove the row where the selection began.
app:feed("ggvj")
app:lua("naive.g.remove(); naive.g.hide_sidebar = false")
cursor("item2", nil)
assert(app:screen():find("NORMAL", 1, true), app:screen())

-- Conversations keep their own units.
app:feed("<C-l>vy")
app:lua('assert(require("naive.modal").get().kind == "turn" or require("naive.modal").get().kind == "it")')
