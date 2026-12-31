local t = require("test")
local ui = require("naive.ui")
local activity = require("naive.activity")

local function row_text(row)
  local parts = {}
  for _, span in ipairs(row) do
    parts[#parts + 1] = span.text
  end
  return table.concat(parts)
end

t.describe("ANSI SGR and tool formatting in Lua", function()
  t.it("parses ANSI SGR styles, strips control escapes, and tracks wrapped source lines", function()
    local rows = ui.ansi("\27[1;31m🍊ab\r\nred\27[0m!\27[2J\27]0;hidden\7", 3)
    t.eq({ "🍊a", "b", "red", "!" }, { row_text(rows[1]), row_text(rows[2]), row_text(rows[3]), row_text(rows[4]) })
    t.eq({ 1, 1, 2, 2 }, { rows[1].line, rows[2].line, rows[3].line, rows[4].line })
    for i = 1, 3 do
      t.eq("removed", rows[i][1].style)
      t.eq(true, rows[i][1].bold)
      t.eq(nil, rows[i].background)
    end
    t.eq(nil, rows[4][1].style)
    t.eq(nil, rows[4][1].bold)
  end)

  t.it("highlights shell diagnostics in Lua while preserving ANSI-styled lines", function()
    local rows =
      naive.syntax.shell("warning: unused\ntest a ... ok\nerror[E0308]: mismatch\n\27[36merror: ansi wins\27[0m", 40)
    t.eq({ "warning", "success", "removed", "info" }, {
      rows[1][1].style,
      rows[2][1].style,
      rows[3][1].style,
      rows[4][1].style,
    })
    for _, row in ipairs(rows) do
      t.eq("code", row.background)
    end

    local wrapped = naive.syntax.shell("fatal: something went very wrong", 12)
    assert(#wrapped >= 2)
    for _, row in ipairs(wrapped) do
      t.eq("removed", row[1].style)
    end
  end)

  t.it("groups adjacent search matches, highlights code by filename, and preserves unmatched lines", function()
    local input =
      "a.rs:1:let x = 1;\na.rs:23:fn bar() {}\n... truncated ...\na.rs:34:baz\ndir/Dockerfile:1:FROM rust:1.80"
    local rows = naive.syntax.search(input)
    t.eq("a.rs", row_text(rows[1]))
    t.eq("info", rows[1][1].style)
    t.eq(true, rows[1][1].bold)
    t.eq("   1  ", rows[2].prefix)
    t.eq("      ", rows[2].continuation)
    t.eq("muted", rows[2].prefix_spans[1].style)
    t.eq("syntax.keyword", rows[2][1].style)
    t.eq("  23  ", rows[3].prefix)
    t.eq("... truncated ...", row_text(rows[4]))
    t.eq(nil, rows[4].prefix)
    t.eq("a.rs", row_text(rows[5]))
    t.eq("  34  ", rows[6].prefix)
    t.eq("dir/Dockerfile", row_text(rows[7]))
    t.eq("FROM", rows[8][1].text)
    t.eq("syntax.keyword", rows[8][1].style)
  end)

  t.it("formats code blocks with code background and width padding in Lua", function()
    local rows = ui.code("fn foo() {}", "rs", 16)
    t.eq(1, #rows)
    t.eq("code", rows[1].background)
    t.eq("fn", rows[1][1].text)
    t.eq("syntax.keyword", rows[1][1].style)
    t.eq(16, naive.str.width(row_text(rows[1])))

    local colored = ui.code("\27[32mok\27[0m", "", 6)
    t.eq("code", colored[1].background)
    t.eq("success", colored[1][1].style)
    t.eq(6, naive.str.width(row_text(colored[1])))
  end)
end)

t.describe("Session activity status in Lua", function()
  t.it("maps advertised, setup, history, summary, and turn states identically", function()
    t.eq("preparing", activity.of { advertised = "queued" })
    t.eq("sending", activity.of { advertised = "sending" })
    t.eq("working", activity.of { advertised = "running" })
    t.eq("needs_input", activity.of { advertised = "needs_input" })
    t.eq("preparing", activity.of { setup = { state = "running" } })
    t.eq("error", activity.of { setup = { state = "failed" } })
    t.eq("new", activity.of { setup = { state = "deferred" } })
    t.eq("error", activity.of { history = "failed" })
    t.eq("done", activity.of { active_turn = false, last_result = "completed" })
    t.eq("interrupted", activity.of { active_turn = false, last_result = "interrupted" })
    t.eq("error", activity.of { active_turn = false, last_result = "failed" })
    t.eq("saved", activity.of { history = "unloaded" })
    t.eq("loading", activity.of { history = "loading" })
    t.eq("new", activity.of { history = "ready" })
    t.eq("needs_input", activity.of { active_turn = true, latest_turn = { status = "running", requests = true } })
    t.eq("preparing", activity.of { active_turn = true, latest_turn = { status = "queued", requests = false } })
    t.eq("sending", activity.of { active_turn = true, latest_turn = { status = "sending", requests = false } })
    t.eq("working", activity.of { active_turn = true, latest_turn = { status = "running", requests = false } })
    t.eq("done", activity.of { latest_turn = { status = "completed", requests = false } })
    t.eq("interrupted", activity.of { latest_turn = { status = "interrupted", requests = false } })
    t.eq("error", activity.of { latest_turn = { status = "failed", requests = false } })
  end)
end)
