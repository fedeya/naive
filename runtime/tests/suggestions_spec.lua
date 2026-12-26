local t = require("test")
local suggestions = require("naive.suggestions")
naive.defer = function(_, fn) fn() end

local function session()
  return {
    id = 1, provider = "demo", conversation_provider = "demo", status = "done",
    updated_at = 3, background = 0, has_draft = false,
  }
end

local function offer(s, text)
  naive.emit("session.signal", { session = s, data = { kind = "prompt_suggestion", text = text } })
  return suggestions.for_draft(s)
end

t.describe("Prompt suggestions", function()
  t.it("shows only the suggestion and keeps the footer for backend options", function()
    local s = session()
    s.requests, s.options = {}, { { id = "model", label = "Small" } }
    offer(s, "Try the empty case")
    local input = require("naive.components.composer") {
      active = s.id, session = s, sessions = { s }, width = 80, height = 24,
    }
    t.eq("Try the empty case", input.placeholder)
    for _, width in ipairs { 20, 80 } do
      local footer = input.footer(width)
      t.eq(nil, footer.left)
      t.eq("Small", footer.right[#footer.right].text)
    end
    t.eq("function", type(input.insert_keys["<Tab>"]))
    t.eq("function", type(input.insert_keys["<Esc>"]))
  end)

  t.it("accepts once as an undoable edit and never sends", function()
    local s = session()
    local value, keys = offer(s, "  Probá con ñ  ")
    t.eq("Probá con ñ", value)
    local edits = {}
    naive.sessions.set_draft = function(id, text, opts) table.insert(edits, { id, text, opts.undo }) end
    naive.sessions.submit = function() error("unexpected send") end
    keys["<Tab>"]("already typing")
    t.eq({}, edits)
    keys["<Tab>"]("")
    keys["<Tab>"]("")
    t.eq({ { 1, value, true } }, edits)
    t.eq(nil, suggestions.for_draft(s))
  end)

  t.it("keeps dismissals local and invalidates old keys and edits", function()
    local s, other = session(), session()
    other.id = 2
    local _, keys = offer(s, "First")
    offer(other, "Second")
    keys["<Esc>"]()
    t.eq(nil, suggestions.for_draft(s))
    t.eq("Second", suggestions.for_draft(other))
    offer(s, "Third")
    keys["<Esc>"]()
    t.eq("Third", suggestions.for_draft(s))
    s.updated_at = 4
    t.eq(nil, suggestions.for_draft(s))
  end)

  t.it("ignores commands, empty responses, failed turns and existing drafts", function()
    local s = session()
    for _, text in ipairs { "...", "…", "   ", "/quit", "a\nb" } do
      t.eq(nil, offer(s, text))
    end
    s.status = "error"
    t.eq(nil, offer(s, "Again"))
    s.status, s.has_draft = "done", true
    offer(s, "Again")
    s.has_draft = false
    t.eq(nil, suggestions.for_draft(s))
  end)
end)
