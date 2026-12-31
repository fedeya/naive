local t = require("test")
local ui = require("naive.ui")

t.it("builds a test report with local keys, nested folds and named targets", function(app)
  app:open("/work/tests")
  local b=naive.buffers.get_or_create(naive.resources.create{render=function()end},"report")
  local function row(id,text,parent,closed)
    return {id=id,parent=parent,folded=closed,lines={{id="row",text=text}}}
  end
  b:replace{row("suite","Unit tests",nil,false),row("ok","3 passed","suite"),
    row("fail","1 failed","suite"),row("failure","Missing output","suite",true),
    row("assertion","Expected 42","failure")}
  naive.keymap.set("n","]e",function(ctx)
    local first=ctx.document:item_bounds("assertion")
    if first then ctx.reader:move(first) end
  end,{buffer=b})
  ui.root(function() return ui.document{key="results",buffer=b} end)
  t.eq({"suite","ok","fail","failure"},app:list_ids("results"))
  app:feed("]e")
  app:panes(100,24)
  t.eq("suite",ui.document_state("results").cursor.item)
  app:feed("G")
  app:panes(100,24)
  app:feed("za")
  t.eq({"suite","ok","fail","failure","assertion"},app:list_ids("results"))
  app:feed("]e")
  app:panes(100,24)
  app:feed("yy")
  t.eq("Expected 42",naive.registers.get().text)
  app:panes(100,24)
  app:feed("gg")
  app:panes(100,24)
  app:feed("za")
  t.eq({"suite"},app:list_ids("results"))
end)

t.it("highlights plain snippets and styles Markdown without requiring a list", function()
  local code = naive.syntax.highlight("local n = 42", "lua")
  t.eq("syntax.keyword", code[1][1].style)
  local styles = {}
  for _, span in ipairs(code[1]) do
    if span.style then styles[span.text] = span.style end
  end
  t.eq("syntax.variable", styles.n)
  t.eq("syntax.operator", styles["="])
  t.eq("syntax.number", code[1][#code[1]].style)
  assert(not code[1].background)
  local punct = naive.syntax.highlight('{"ok": true}', "json")[1]
  t.eq("syntax.punctuation", punct[1].style)
  t.eq("syntax.punctuation", punct[#punct].style)
  local wrapped = naive.syntax.highlight("// 🇺🇸x\n\nok", "rs", 4)
  t.eq({ 1, 1, 2, 3 }, { wrapped[1].line, wrapped[2].line, wrapped[3].line, wrapped[4].line })
  t.eq("🇺🇸x", wrapped[2][1].text)
  t.eq("rs", naive.syntax.language("src/Main.RS"))
  t.eq("makefile", naive.syntax.language("dir/Makefile"))
  t.eq("make", naive.syntax.language("Makefile.in"))
  t.eq("docker", naive.syntax.language("ops/Dockerfile.prod"))
  t.eq("dotenv", naive.syntax.language(".env.local"))
  t.eq("gitignore", naive.syntax.language(".gitignore"))
  t.eq("toml", naive.syntax.language("Cargo.lock"))
  t.eq("cmake", naive.syntax.language("CMakeLists.txt"))
  t.eq("bash", naive.syntax.language("~/.zshrc"))
  t.eq("", naive.syntax.language(nil))
  local title = ui.markdown("Read `docs`", 40, { bold = true, styles = { ["markdown.code"] = "info" } })
  assert(title[1][1].bold)
  t.eq("info", title[1][2].style)
end)

t.it("allows a diff plugin to omit numbers while keeping semantic coordinates", function()
  local patch = "@@ -1 +1 @@\n-local a = 0\n+local a = 1"
  local lines = naive.diff.parse(patch)
  local rows = ui.diff(lines, 60, { path = "main.lua", numbers = false })
  t.eq("-", rows[2][1].text)
  t.eq("syntax.keyword", rows[3][2].style)
  t.eq(1, rows[2].old_line)
  t.eq(1, rows[3].new_line)
  assert(not rows[2].new_line and not rows[3].old_line)
  t.eq(3, rows[3].source)
  t.eq(3, #ui.diff(patch, 60))
end)

t.it("projects styled Markdown across soft wraps without code padding", function()
  local markdown = "Hello **beautiful world** end\n\n```lua\nprint(123456)\n```"
  for _, width in ipairs({ 10, 40 }) do
    local lines = ui.markdown(markdown, width, { logical = true })
    t.eq(3, #lines)
    local function source(line)
      local parts = {}
      for i, part in ipairs(line) do parts[i] = part.text end
      return table.concat(parts)
    end
    t.eq("Hello beautiful world end", source(lines[1]))
    t.eq("", source(lines[2]))
    t.eq("print(123456)", source(lines[3]))
    t.eq("syntax.function", lines[3][1].style)
    for _, span in ipairs(lines[1]) do
      if span.text:find("beautiful") then assert(span.bold) end
    end
  end
end)

t.it("validates media before replacing the snapshot and keeps HTML labels separate", function()
  local b = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "plots")
  local media = { width_px = 200, height_px = 100, max_rows = 10 }
  local line = { id = "plot", media = media }
  local items = { { id = "report", lines = { line } } }
  local revision = b:replace(items)
  for field, value in pairs({ width_px = 0, height_px = -1, max_rows = 1001, column = -1, alt = "one\ntwo" }) do
    local old = media[field]
    media[field] = value
    assert(not pcall(b.replace, b, items))
    media[field] = old
  end
  for _, value in ipairs({ 0, -1, 1.5, 1001, "48", false }) do
    media.max_columns = value
    assert(not pcall(b.replace, b, items))
  end
  media.max_columns = 48
  line.text = "duplicate"
  assert(not pcall(b.replace, b, items))
  t.eq(revision, b.revision)
  local row = ui.html('<p>界 <img src="a" alt="Café"> and <img src="b" alt="雪"></p>', nil, { logical = true })[1]
  t.eq("Café", row.image_alts[1])
  t.eq("雪", row.image_alts[2])
end)

t.it("removes unsubscribed after_setup hooks without leaving tombstones or skipping siblings", function(app)
  collectgarbage("collect")
  collectgarbage("collect")
  local before = collectgarbage("count")
  for _ = 1, 20000 do
    local stop = naive.buffers.after_setup(function() end)
    stop()
    stop()
  end
  collectgarbage("collect")
  collectgarbage("collect")
  local growth = collectgarbage("count") - before
  assert(growth < 256, ("expected bounded memory after unsubscribing hooks, grew by %.1f KiB"):format(growth))
  local order, target = {}, nil
  local stop_first
  stop_first = naive.buffers.after_setup(function(buf)
    if buf == target then
      order[#order + 1] = "first"
      stop_first()
    end
  end)
  local stop_second = naive.buffers.after_setup(function(buf)
    if buf == target then
      order[#order + 1] = "second"
    end
  end)
  app:open("/work/hooks")
  naive.commands.add("make_hook_buf", function()
    target = naive.buffers.get_or_create(naive.resources.create { render = function() end }, "hook-test")
  end)
  app:feed(":")
  app:filter("make_hook_buf")
  app:feed("<CR>")
  t.eq({ "first", "second" }, order)
  stop_second()
end)
