local t = require("test")
local transcript = require("naive.transcript")

t.describe("Tool output", function()
  t.it("chooses a formatter from command and provider metadata", function()
    local bodies = transcript.bodies
    local function command(action)
      return bodies.command { data = { actions = { action } } }
    end
    t.eq({ format = "shell" }, bodies.command { data = { command = "cargo test" } })
    t.eq({ format = "code", language = "rs" }, command { type = "read", name = "lib.rs" })
    t.eq({ format = "search" }, command { type = "search" })
    t.eq({ format = "search" }, bodies.tool { data = { tool = "Grep" } })
    local read = { tool = "Read", input = { file_path = "main.py" } }
    t.eq({ format = "code", language = "py" }, bodies.tool { data = read })
    transcript.formats.command = "markdown"
    t.eq(nil, command { type = "search" })
  end)

  t.it("keeps exit status visible when the summary is narrow", function()
    local item = {
      kind = "command", status = "failed", title = "Shell   cargo test",
      data = { command = "cargo test", exit_code = 101, duration_ms = 1234 },
    }
    local function summary(width, expanded)
      local spans = transcript.renderers.command(item, { width = width, expanded = expanded }).summary
      local text = {}
      for i, span in ipairs(spans) do text[i] = span.text end
      return table.concat(text), spans
    end
    local wide, spans = summary(40, true)
    assert(spans[2].bold)
    t.eq("Shell   ", spans[2].text)
    assert(wide:match("^▾ Shell   cargo test") and wide:match("1%.2s · exit 101$"), wide)
    assert(summary(16, false):match("exit 101$"))
  end)
end)
