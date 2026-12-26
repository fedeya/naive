local t = require("test")
local reports = require("naive.reports")
local transcript = require("naive.transcript")

local function task(fields)
  local result = { title = "Review (parser)", agent = "claude", session = "a1", status = "completed", text = "Fine" }
  for key, value in pairs(fields or {}) do result[key] = value end
  return result
end

local function item(prompt, status)
  return { kind = "prompt", status = status or "completed", data = { origin = prompt.origin } }
end

-- Each row with the text below it.
local function rows(prompt, width)
  local blocks = transcript.items.prompt(item(prompt), { width = width or 100, text = function() return prompt.text end })
  local result = {}
  for i, block in ipairs(assert(blocks)) do
    local spans = {}
    for j, span in ipairs(block.summary) do spans[j] = span.text end
    result[i] = { table.concat(spans), block.children[1].text }
  end
  return result
end

t.it("shows each result in its own row, whatever its text says", function()
  local prompt = reports.results({
    task { title = "> B", text = "One\n\n> quoted\nB (codex, session_id b2) completed:\n" },
    task { title = "Docs", agent = "codex", session = "b2", status = "failed", cwd = "/work/a: b", background = true, text = "" },
  })
  t.eq({
    { "✓ > B  Claude · completed", "One\n\n> quoted\nB (codex, session_id b2) completed:\n" },
    { "! Docs  Codex · failed", "`/work/a: b` · background work still running\n\n" },
  }, rows(prompt))
  t.eq("b2", reports.agent(item(prompt), "2:text").session)
  t.eq(nil, reports.agent(item(prompt)))
  t.eq(nil, reports.agent({ kind = "prompt" }, "1"))
  for width = 1, 60 do
    local row = rows(prompt, width)[1][1]
    assert(width < 12 or naive.str.width(row) <= width - 6, row)
  end
end)

t.it("leaves other prompts and those that did not arrive alone", function()
  local prompt = reports.results({ task() })
  local view = { width = 80, text = function() return prompt.text end }
  t.eq(nil, transcript.items.prompt(item(prompt, "failed"), view))
  t.eq(nil, transcript.items.prompt(item(prompt, "interrupted"), view))
  t.eq(nil, transcript.items.prompt(item({ text = prompt.text }), view))
  t.eq(nil, transcript.items.prompt(item({ origin = { kind = "someone.else" } }), view))
end)

t.it("keeps the sender of every message that waited for the same turn", function()
  local lead = reports.message({ title = "Lead", uuid = "c3" }, "Please **rebase**", false)
  local own = reports.message({ title = "Parent", uuid = "p1" }, "Also the docs", true)
  t.eq("Also the docs", own.text)
  local joined = reports.join({ lead, own, lead })
  t.eq(lead.text .. "\n\n" .. own.text .. "\n\n" .. lead.text, joined.text)
  t.eq({
    { "↳ Message from Lead", "Please **rebase**" },
    { "↳ Message from Parent", "Also the docs" },
    { "↳ Message from Lead", "Please **rebase**" },
  }, rows(joined))
end)
