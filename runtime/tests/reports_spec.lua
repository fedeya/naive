local t = require("test")
local reports = require("naive.reports")
local transcript = require("naive.transcript")

local function task(fields)
  local result = { title = "Review (parser)", agent = "claude", session = "a1", status = "completed", text = "Fine" }
  for key, value in pairs(fields or {}) do result[key] = value end
  return result
end

local function summary(text, width)
  local item = assert(transcript.prompt_item(text))
  local spans = {}
  for i, span in ipairs(transcript.renderers[item.kind](item, { width = width or 100 }).summary) do
    spans[i] = span.text
  end
  return table.concat(spans), item
end

t.it("reads back every field of the reports it writes", function()
  local tasks = {
    task { text = "One\n\n> quoted\nB (codex, session_id b2) completed:\n" },
    task { title = "Docs", agent = "codex", session = "b2", status = "failed", cwd = "/work/a: b", background = true },
  }
  t.eq(tasks, reports.read(reports.write(tasks)))
  t.eq({ tasks[1] }, reports.read(reports.write({ tasks[1] })))
end)

t.it("leaves anything else as a prompt", function()
  local text = reports.write({ task() })
  for _, other in ipairs({ "Fix the parser", "Naive: scheduled prompt 1.\n\nCheck", text .. "\n\nAnd one more thing",
    "Look at this\n\n" .. text, (text:match("^[^\n]*")) }) do
    t.eq(nil, transcript.prompt_item(other))
  end
end)

t.it("shows results in one row and points out the ones that failed", function()
  local one, item = summary(reports.write({ task { cwd = "/tree" } }))
  t.eq("▸ ✓ Review (parser)  Claude · completed", one)
  t.eq("`/tree`\n\nFine", item.text)
  t.eq("▸ ✓ 2 tasks completed  Review (parser) · Docs",
    (summary(reports.write({ task(), task { title = "Docs" } }))))
  local mixed = reports.write({ task(), task { title = "Docs", status = "failed" }, task { title = "UI", status = "interrupted" } })
  t.eq("▸ ! 3 tasks finished  Review (parser) · Docs · UI  1 failed · 1 interrupted", (summary(mixed)))
  for width = 1, 60 do
    local row = summary(mixed, width)
    assert(width < 6 or naive.str.width(row) <= width, row)
  end
end)

t.it("shows a message from another agent with its sender", function()
  local text = reports.write_message({ title = "Lead", uuid = "c3" }, "Please **rebase**")
  local row, item = summary(text)
  t.eq("▸ ↳ Message from Lead", row)
  t.eq("Please **rebase**", item.text)
  t.eq("c3", item.data.agents[1].session)
end)
