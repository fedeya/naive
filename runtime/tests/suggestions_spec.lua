local t = require("test")
naive.defaults.setup()
local suggestions = require("naive.suggestions")
naive.defer = function(_, fn) fn() end
naive.scope("delegation", { clear = true }):close()
naive.scope("lineage", { clear = true }):close()

local function session()
  return {
    id = 1, uuid = "s1", provider = "demo", conversation_provider = "demo", status = "done",
    background = 0, has_draft = false,
  }
end

local function offer(s, text)
  naive.sessions.events.signal:emit({ session = s, data = { kind = "prompt_suggestion", text = text } })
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

  t.it("restores the suggestion when the last character is deleted", function(app)
    app:open("/work")
    app:turn("Check the parser", "It works")
    t.eq("Add a test", offer(app:current(), "Add a test"))
    app:draft("ñ")
    t.eq(nil, suggestions.for_draft(app:current()))
    app:draft("")
    t.eq("Add a test", suggestions.for_draft(app:current()))
    app:turn("Another prompt", "Done")
    t.eq(nil, suggestions.for_draft(app:current()))
  end)

  t.it("can accept again after clearing an undoable insertion without sending", function()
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
    s.has_draft = true
    t.eq(nil, suggestions.for_draft(s))
    s.has_draft = false
    local restored, new_keys = suggestions.for_draft(s)
    t.eq(value, restored)
    new_keys["<Tab>"]("")
    t.eq(2, #edits)
  end)

  t.it("keeps dismissals local and invalidates old keys", function()
    local s, other = session(), session()
    other.id, other.uuid = 2, "s2"
    local _, keys = offer(s, "First")
    offer(other, "Second")
    keys["<Esc>"]()
    t.eq(nil, suggestions.for_draft(s))
    t.eq("Second", suggestions.for_draft(other))
    offer(s, "Third")
    keys["<Esc>"]()
    t.eq("Third", suggestions.for_draft(s))
  end)

  t.it("hides a prediction arriving during typing until the draft is cleared", function()
    local s = session()
    s.has_draft = true
    t.eq(nil, offer(s, "Again"))
    s.has_draft = false
    t.eq("Again", suggestions.for_draft(s))
  end)

  t.it("ignores commands, empty responses and failed turns", function()
    local s = session()
    for _, text in ipairs { "...", "…", "   ", "/quit", "a\nb" } do
      t.eq(nil, offer(s, text))
    end
    s.status = "error"
    t.eq(nil, offer(s, "Again"))
  end)
end)

t.it("redraws only the tracked suggestion and releases it on invalidation or scope clear", function(app)
  local s, other = session(), session()
  other.id, other.uuid = 2, "s2"
  naive.ui.root(function()
    suggestions.for_draft(s)
    return naive.ui.text("Draft")
  end)
  app:open("/demo")
  naive.sessions.list = t.session_list({ assert(app:current()) })
  app:panes(96, 24)
  local count = 0
  local stub <close> = t.stub(naive.ui, { redraw = function() count = count + 1 end })
  offer(other, "Elsewhere")
  t.eq(0, count)
  offer(s, "Try it")
  t.eq(1, count)
  s.background = 1
  t.host.route("session.background", { session = s })
  t.eq(nil, suggestions.for_draft(s))
  t.eq(2, count)
  s.background = 0
  t.host.route("session.background", { session = s })
  offer(s, "Another")
  t.host.route("session.backend_changed", { session = s })
  t.eq(nil, suggestions.for_draft(s))
  offer(s, "Last")
  naive.scope("suggestions", { clear = true }):close()
  t.eq(nil, suggestions.for_draft(s))
  t.eq(nil, offer(s, "Too late"))
end)
