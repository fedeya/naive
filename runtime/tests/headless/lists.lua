local app = naive.headless.new({ width = 100, height = 20 })
app:open("/work/source")
app:submit("question")
app:notify("reply", { session = 1, text = "answer" })
app:feed("<Esc><Esc><C-h>gg")
local function cursor(id, anchor)
  local at = app:lua(('local at = naive.ui.document_state("results"); return at.cursor.item .. " " .. tostring(at.anchor and at.anchor.item)'))
  assert(at:find(id .. " " .. tostring(anchor), 1, true), at)
end
local function register(text)
  app:lua(("local got = naive.registers.get().text; assert(got == %q, got)"):format(text))
end
local function shaded()
  local want, rows = app:lua('=naive.ui.highlight.get("text.selected").bg'):match("#%x+"), {}
  for x, y, _, _, bg in app:cells() do
    if x == 5 and bg == want then rows[#rows + 1] = y end
  end
  return table.concat(rows, " ")
end

cursor("item1", nil)
app:feed("V3j")
cursor("item2", "item1")
assert(app:screen():find("VISUAL", 1, true), app:screen())
assert(shaded() == "0 1 2 3", shaded())
app:lua('assert(naive.ui.document_state("results").anchor)')
app:feed("c")
app:lua("assert(not naive.g.shortcut)")
app:feed("y")
cursor("item1", nil)
register("result 1\n  detail\nresult 2\n  detail")
assert(shaded() == "" and app:screen():find("NORMAL", 1, true), app:screen())
app:feed("c")
app:lua("assert(naive.g.shortcut == 1)")

app:feed("V4jo")
cursor("item1", "item3")
app:feed("<Esc>")
cursor("item1", nil)
app:feed("V3jgx")
app:lua('assert(naive.g.picked == "result 1\\n  detail\\nresult 2\\n  detail")')
app:feed("<Esc>")
app:feed("ggv<C-d>")
app:lua('assert(naive.ui.document_state("results").anchor.item == "item1" and naive.ui.document_state("results").cursor.item ~= "item1")')
app:feed("<CR>")
app:lua('assert(not naive.g.activated)')
app:feed("<Esc><CR>")
app:lua("assert(naive.g.activated and not naive.ui.document_state('results').anchor)")

app:feed("gg2yyp")
app:lua('assert(naive.sessions.draft(1)=="")')
app:feed("<leader>yp")
app:lua('local draft = naive.sessions.draft(1); assert(draft == "result 1\\n  detail", draft)')
app:feed("yiz")
app:lua('assert(select(2, naive.registers.get().text:gsub("result", "")) == 6)')

app:feed("ggV2j")
app:lua("naive.g.remove(); naive.g.hide_sidebar = false")
cursor("item2", nil)
assert(app:screen():find("NORMAL", 1, true), app:screen())

app:feed("<C-l>yit")
app:lua('assert(naive.registers.get().text == "User: question\\n\\nAssistant: answer")')
