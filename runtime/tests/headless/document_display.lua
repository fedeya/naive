local app = naive.headless.new { width = 40, height = 18 }
app:open("/work/report")
app:feed("<Esc>")
app:lua([[
  ui = naive.ui
  local res = naive.resources.create {render = function(win) return ui.document {key="body", buffer=win.primary} end}
  doc = naive.buffers.get_or_create(res, "report")
  local text = "Intro\n\n- Item\n  - Child\n- [x] Done\n- [ ] Later\n\n10. Ten\n\n> Quote\n> - Nested"
  doc:replace({})
  assert(doc:patch(doc.revision,naive.buffers.markdown_blocks(text,{width=40,prefix="md:"})))
  ui.root(function() return ui.document {key="report",buffer=doc,on_link=function(link) opened=link end} end)
]])
local function at(byte)
  app:lua(("local c = ui.document_state('report').cursor; assert(c.byte == %d, c.byte)"):format(byte))
end
local function copied(value)
  app:lua(("local t = naive.registers.get().text; assert(t == %q, t)"):format(value))
end
local function press(keys, value)
  app:feed(keys)
  copied(value)
end
local function find(label)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local i = line:find(label, 1, true)
    if i then
      return utf8.len(line:sub(1, i - 1)), y
    end
    y = y + 1
  end
  error(label .. "\n" .. app:screen())
end
local function cell(x, y)
  for col, row, _, _, bg, _, _, underline in app:cells() do
    if col == x and row == y then
      return bg, underline
    end
  end
end
local x, y = find("• Item")
assert(x == 0)
app:feed("ggj")
at(0)
press("yy", "- Item")
press("Vjy", "- Item\n  - Child")
press("0wvey", "Item")
app:feed("0j^")
at(2)
app:feed("0j")
at(0)
press("vy", "- [x]")
app:feed("0l")
at(5)
press("0wvey", "Done")
press("0Vjy", "- [x] Done\n- [ ] Later")
press("0jjyy", "10. Ten")
at(0)
press("jyy", "> Quote")
at(0)
press("jyy", ">")
press("jyy", "> - Nested")
app:feed("k0")
at(0)
app:drag(0, y, 5, y + 2)
copied("- Item\n  - Child\n- [x] Done")
app:drag(2, y, 5, y)
copied("Item")
app:feed("gg/- [x]<CR>")
at(0)
press("yy", "- [x] Done")
app:feed("/Done<CR>")
at(6)
assert(cell(3, y + 2) == app:lua("=ui.highlight.get('search.current').bg"):match("#%x+"))
app:feed("gg/- <CR>")
at(0)
assert(cell(1, y) == app:lua("=ui.highlight.get('search.current').bg"):match("#%x+"))

local body = "One two three four five six seven eight nine ten eleven"
app:lua(([[
  local body = %q
  local line = ui.markdown("- [x] [" .. body .. "](help)", nil, {
    logical=true, actions={{first=8,last=7+#body,value="help",underline=true}}
  })[1]
  assert(line[1].text=="- [x]" and line[1].display=="☑" and not line.prefix)
  doc:replace({{id="link",wrap_words=true,lines={{id="line",spans=line,continuation=line.continuation_span}}}})
]]):format(body))
local _, first = find("☑ One")
local col, last = find("ten eleven")
assert(last == first + 1 and col >= 2, app:screen())
for _, row in ipairs { first, last } do
  local _, underline = cell(2, row)
  assert(underline, app:screen())
  app:click(1, row)
  app:lua("assert(not opened)")
  app:click(2, row)
  app:lua("assert(opened=='help'); opened=nil")
end
app:drag(0, first, col + 9, last)
copied("- [x] " .. body)
press("gg0v$y", "- [x] " .. body)
app:feed("0wj")
app:lua("assert(ui.document_state('report').cursor.byte > 6)")
app:feed("k")
at(6)
app:lua([[
  doc:patch(doc.revision,{updated={{id="link",lines={{id="line",spans={{text="source",display="界!"},{text=" end"}}}}}}})
]])
find("界! end")
app:lua([[
  ui.root(function() return ui.document {
    key="report",buffer=doc,export_lines=function(lines) return "line: "..lines[1].text end,
  } end)
]])
press("gg0yy", "line: source end")
press("gg0vy", "source")
app:drag(2, 0, 5, 0)
copied("source en")
app:lua([[
  doc:replace({{id="header",expanded={{text="source",display="!"}},lines={{id="one",text="Closed"}}}})
  ui.root(function() return ui.document {key="report",buffer=doc} end)
]])
find("!")
press("ggyy", "source")
app:lua([[
  ui.root(function()
    return ui.column {
      ui.text({{{text="-",display="•"},{text=" Item"}}},{height=1}),
      ui.document {key="report",buffer=doc},
    }
  end)
]])
find("• Item")

app:lua([[
  doc:replace({{id="code",lines={{id="row",text=("a"):rep(50),prefix={text=" │ "},
    continuation={text=" │   "},padding=true,background="code"}}}})
  ui.root(function()
    return ui.document {key="report",buffer=doc,margin=2,decorate=function() return {extend=2} end}
  end)
]])
local code = app:lua("=ui.highlight.get('code').bg"):match("#%x+")
assert(code and cell(4, 0) ~= code and cell(5, 0) == code and cell(39, 0) == code, app:screen())
assert(cell(6, 1) ~= code and cell(7, 1) == code and cell(39, 1) == code, app:screen())
press("ggyy", ("a"):rep(50))
app:lua([[
  doc:replace({{id="code",lines={{id="row",text=("b"):rep(50),prefix={text=" │   "},
    continuation={text=" │ "},padding=true,background="code"}}}})
]])
app:feed("gg0j")
at(31)
app:feed("k")
at(0)
app:lua([[
  local row = ui.markdown("10. [x] Done",nil,{logical=true})[1]
  doc:replace({{id="task",lines={{id="row",spans=row}}}})
]])
find("☑ Done")
press("ggyy", "10. [x] Done")
press("0vy", "10. [x]")
