local t = require("test")
local ui = require("naive.ui")

t.it("builds a test report with local keys, nested folds and named targets", function()
  local expanded = { suite = true }
  local function report()
    local buffer = ui.buffer { expanded = expanded }
    buffer:fold("suite", "Unit tests", function()
      buffer:append({ "3 passed", "1 failed" })
      buffer:fold("failure", "Missing output", function()
        local item = buffer:line("Expected 42", { id = "assertion" })
        buffer:mark("first error", item)
      end)
    end)
    buffer:map("]e", function() return buffer:resolve("first error") end)
    return buffer:view { key = "results" }
  end
  local view = report()
  t.eq(4, #view.items)
  t.eq("suite", view.items[4].parent)
  assert(not view.keys["]e"]())
  t.eq("failure", view.on_activate(view.items[4]))
  view = report()
  t.eq("assertion", view.keys["]e"]())
  t.eq("failure", view.items[5].parent)
  t.eq("Expected 42", view.render(view.items[5])[1][1].text)
  view.on_activate(view.items[1])
  t.eq(1, #report().items)
end)

t.it("highlights plain snippets and styles Markdown without requiring a list", function()
  local code = naive.syntax.highlight("local n = 42", "lua")
  t.eq("syntax.keyword", code[1][1].style)
  t.eq("syntax.number", code[1][#code[1]].style)
  assert(not code[1].background)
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
