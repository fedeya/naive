local failures = {}
local function case(name, run)
  local ok, err = pcall(run)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err)
  end
end

local function find(app, text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then
      return utf8.len(line:sub(1, at - 1)), y
    end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end

local GROUPS = {
  "base",
  "panel",
  "prompt",
  "composer",
  "code",
  "question",
  "question.choice",
  "diff.added",
  "diff.removed",
  "diff.added.word",
  "diff.removed.word",
  "diff.file",
  "diff.hunk",
  "review.heading",
  "review.code",
  "review.tab",
  "statusline.git",
  "cursorline",
}

--- Backgrounds by name, as the theme defines them and as they dim.
local function colors(app)
  local lit, dim = {}, {}
  for _, name in ipairs(GROUPS) do
    local bg, shade = app
      :lua(([[
      local groups = naive.ui.highlight
      local group = groups.get(%q)
      if group then
        print(group.bg, naive.ui.color.blend(groups.get("dim").bg, group.bg, 0.3))
      end
    ]]):format(name))
      :match("(#%x+)%s+(#%x+)")
    if bg then
      lit[bg], dim[shade] = lit[bg] or name, dim[shade] or name
    end
  end
  return lit, dim
end

local function rgb(hex)
  local value = tonumber(hex:sub(2), 16)
  return { value >> 16, value >> 8 & 255, value & 255 }
end

--- The host blends with integers, so a channel can be off by one.
local function named(hex, names)
  for color, name in pairs(names) do
    local a, b = rgb(hex), rgb(color)
    if math.max(math.abs(a[1] - b[1]), math.abs(a[2] - b[2]), math.abs(a[3] - b[3])) <= 1 then
      return name
    end
  end
end

--- How text stands out from its background, from 1 to 21.
local function contrast(a, b)
  local function luminance(hex)
    local light = {}
    for i, part in ipairs(rgb(hex)) do
      part = part / 255
      light[i] = part <= 0.04045 and part / 12.92 or ((part + 0.055) / 1.055) ^ 2.4
    end
    return 0.2126 * light[1] + 0.7152 * light[2] + 0.0722 * light[3]
  end
  local x, y = luminance(a), luminance(b)
  return (math.max(x, y) + 0.05) / (math.min(x, y) + 0.05)
end

--- Whether every cell of the columns keeps its color, or none does.
local function expect(app, lit, first, last, top, bottom)
  local bright, dim = colors(app)
  local names, wrong = lit and bright or dim, lit and dim or bright
  local near, clear = {}, {}
  local current = app:lua("=naive.ui.highlight.get('sidebar.current').bg"):match("#%x+")
  local seen = {}
  for x, y, symbol, fg, bg in app:cells() do
    if x >= first and x < last and y >= top and y < bottom and symbol ~= "▀" then
      if near[bg] == nil then
        near[bg] = bg ~= current and not names[bg] and named(bg, wrong) or false
        seen[bg == current and "selected" or named(bg, names) or bg] = true
      end
      if near[bg] then
        error(("%s is %s at %d,%d %s\n%s"):format(near[bg], lit and "dim" or "lit", x, y, symbol, app:screen()))
      end
      local pair = fg and symbol:find("%w") and fg .. bg
      if pair and not clear[pair] then
        assert(contrast(fg, bg) >= 2, ("%s on %s at %d,%d"):format(fg, bg, x, y))
        clear[pair] = true
      end
    end
  end
  return seen
end

local function pane(app, resource, key)
  for _, window in ipairs(app:inspect().windows) do
    local kind = type(window.resource) == "table" and window.resource.kind
    if kind == resource and tostring(window.key):find(key, 1, true) then
      return window
    end
  end
  error("no " .. resource .. " pane\n" .. app:screen())
end

local function conversation(size)
  local app = naive.headless.new(size or { width = 150, height = 36, backend = "unanswered" })
  app:lua("naive.scope('notifications', { clear = true }):close()")
  app:open("/work/dimming")
  app:submit("Explain the parser")
  app:notify("reply", { session = 1, text = "Read `src/parser.rs`\n\n```lua\nlocal value = 1\n```\n\nIt is ready" })
  app:feed("<Esc>")
  return app
end

--- Open a document beside the conversation and return the first column of it.
local function beside(app)
  app:lua([[
    chat = naive.windows.current().id
    local resource = naive.resources.create { title = "Notes", render = function(win)
      return naive.ui.document { key = "notes", buffer = win.primary }
    end }
    local notes = naive.buffers.get_or_create(resource, "notes")
    notes:replace { { id = "a", lines = { { id = "1", text = "Notes" } } } }
    naive.windows.open(notes, { split = "right" })
    other = naive.windows.current().id
  ]])
  app:wait(20)
  return pane(app, "plugin", "notes").bounds
end

--- Every cell of the conversation, from its title to its draft, dims at once.
local function conversation_dims(app, wanted)
  local notes = beside(app)
  local left, bottom = notes[1] - 1, notes[2] + notes[4]
  expect(app, true, notes[1], notes[1] + notes[3], notes[2], bottom)
  local seen
  local function check(lit)
    seen = expect(app, lit, 31, left, notes[2], bottom)
  end
  check(false)
  app:lua("naive.windows.focus(chat)")
  app:wait(20)
  check(true)
  for _, name in ipairs(wanted) do
    assert(seen[name], "no " .. name .. "\n" .. app:screen())
  end
  expect(app, false, notes[1], notes[1] + notes[3], notes[2], bottom)
end

case("a conversation dims with its prompts, its code and its draft", function()
  conversation_dims(conversation(), { "base", "prompt", "code", "composer" })
end)

case("the position and the header of a subagent dim with their conversation", function()
  local app = conversation()
  app:lua([[
    naive.sessions.create({ parent = 1, background = true, prompt = "Read it", title = "Read the parser",
      links = { ["naive:subagent"] = "spawn" } })
  ]])
  app:lua("naive.sessions.focus(2)")
  app:notify("reply", { session = 2, text = "It is short" })
  app:wait(20)
  find(app, "Subagent")
  conversation_dims(app, { "base", "panel", "composer" })
end)

case("a queued message dims with its conversation", function()
  local app = naive.headless.new { width = 150, height = 36 }
  app:lua([[
    require("naive.checkouts").create = function() end
    naive.sessions.create { cwd = "/work/dimming", prepare = true }
  ]])
  app:type("Explain the parser")
  app:feed("<CR><Esc>")
  app:wait(20)
  find(app, "◌")
  conversation_dims(app, { "base", "composer" })
end)

local function ask(app, kind)
  app:submit("Format it")
  app:notify("request", {
    session = 1,
    request = {
      id = "a",
      kind = kind,
      title = "Format the report",
      description = "Pick one",
      actions = { { id = "upper", label = "Upper case" }, { id = "lower", label = "Lower case" } },
    },
  })
  app:feed("<Esc>")
  app:wait(20)
  find(app, "Format the report")
end

for kind, group in pairs { choice = "panel", approval = "question.choice" } do
  case("requests stay lit with the conversation that asks: " .. kind, function()
    local app = conversation()
    ask(app, kind)
    conversation_dims(app, { "base", "composer", group })
  end)
end

case("the focus on the requests keeps the conversation lit", function()
  local app = conversation()
  ask(app, "choice")
  local notes = beside(app)
  app:lua("naive.windows.focus(chat)")
  local x, y = find(app, "Upper case")
  app:lua("naive.requests.respond = function() end")
  local requests = pane(app, "conversation", "requests")
  app:feed("<C-j>")
  app:wait(20)
  assert(app:inspect().focused == requests.id, app:screen())
  assert(y >= requests.bounds[2] and x > 0)
  expect(app, true, 31, notes[1] - 1, notes[2], notes[2] + notes[4])
  expect(app, false, notes[1], notes[1] + notes[3], notes[2], notes[2] + notes[4])
end)

case("a request that is being answered dims with its conversation", function()
  local app = conversation()
  ask(app, "choice")
  app:lua("naive.requests.respond(naive.requests.list()[1], 'upper')")
  app:wait(20)
  find(app, "Responding")
  conversation_dims(app, { "base", "composer" })
end)

case("the footer of a working turn dims with its conversation", function()
  local app = conversation()
  app:submit("Format it")
  app:feed("<Esc>")
  app:wait(20)
  local notes = beside(app)
  local _, y = find(app, "interrupt")
  expect(app, false, 31, notes[1] - 1, y, y + 1)
  expect(app, false, 31, notes[1] - 1, notes[2], notes[2] + notes[4])
  app:lua("naive.windows.focus(chat)")
  app:wait(20)
  _, y = find(app, "interrupt")
  expect(app, true, 31, notes[1] - 1, y, y + 1)
  expect(app, true, 31, notes[1] - 1, notes[2], notes[2] + notes[4])
end)

case("the heading of the requests marks the focus", function()
  local app = conversation()
  ask(app, "choice")
  local function heading()
    local x, y = find(app, "Format the report")
    for column, row, _, fg in app:cells() do
      if column == x and row == y then
        return fg
      end
    end
  end
  local function color(name)
    return app:lua(("=naive.ui.highlight.get(%q).fg"):format(name)):match("#%x+")
  end
  assert(heading() == color("text"), heading())
  app:feed("<C-k>")
  app:feed("<C-j>")
  app:wait(20)
  assert(app:inspect().focused == pane(app, "conversation", "requests").id)
  assert(heading() == color("normal"), heading())
end)

case("the sidebar dims around the open session", function()
  local app = conversation()
  local _, y = find(app, "Explain the parser")
  local seen = expect(app, false, 0, 30, 1, 34)
  assert(seen.selected, "the open session dims")
  app:feed("<C-h>")
  app:wait(20)
  expect(app, true, 0, 30, 1, 34)
  expect(app, false, 31, 150, 1, 34)
  assert(y > 0)
end)

local function escapes(app)
  local before = app:inspect().focused
  app:feed("<Esc>")
  app:wait(20)
  assert(app:inspect().focused == before, "Escape leaves the window")
end

case("an epic dims with its heading and its help", function()
  local app = conversation()
  app:lua([[
    chat = naive.windows.current().id
    naive.tools.call(naive.sessions.list()[1], nil, "start_epic", { title = "Release", items = {
      { section = "Plan", text = "Port the tokens" },
    } })
  ]])
  app:feed(":epics<CR>")
  app:wait(20)
  local epic = pane(app, "plugin", "epic")
  local x, top = find(app, "Tasks · ")
  local _, help = find(app, "q close")
  assert(top < epic.bounds[2] and help >= epic.bounds[2] + epic.bounds[4], app:screen())
  local left, right = epic.bounds[1], epic.bounds[1] + epic.bounds[3]
  expect(app, true, left, right, top - 1, help + 1)
  expect(app, false, 31, left - 1, top - 1, help + 1)
  escapes(app)
  app:lua("naive.windows.focus(chat)")
  app:wait(20)
  expect(app, false, left, right, top - 1, help + 1)
  expect(app, true, 31, left - 1, top - 1, help + 1)
  assert(x > 0)
end)

local REVIEW = [[
  local loaded
  function arrive() loaded() end
  chat = naive.windows.current().id
  local api = require("naive.review.api")
  api.read = function(_, done)
    loaded = function() done({ title = "Port the parser", body = "## Goal\n\n```lua\nlocal c\n```", headRefName = "feature", baseRefName = "main", headRefOid = "a",
      baseRefOid = "b", state = "OPEN", additions = 1, deletions = 1, changedFiles = 1, author = { login = "sam" },
      statusCheckRollup = {} }) end
  end
  api.stack = function(_, done) done({}) end
  api.files = function(_, done)
    done({ { filename = "one.lua", additions = 1, deletions = 1, patch = "@@ -1,2 +1,2 @@\n-local a\n+local b\n ctx" } })
  end
  api.commits = function(_, done) done({ { oid = "a", messageHeadline = "Change" } }) end
  api.threads = function(_, done) done({}) end
  require("naive.review").open("https://github.com/demo/demo/pull/1")
]]

case("a review dims with its tabs, its patch and its status", function()
  local app = conversation { width = 190, height = 36 }
  app:lua(REVIEW)
  app:wait(20)
  local start = find(app, "#1  ") - 2
  local function check(lit)
    expect(app, lit, start, 190, 0, 34)
    return expect(app, not lit, 31, start - 1, 0, 34)
  end
  check(true)
  app:lua("review = naive.windows.current().id naive.windows.focus(chat)")
  app:wait(20)
  check(false)
  app:lua("arrive()")
  app:wait(20)
  expect(app, false, start, 190, 0, 34)
  app:lua("naive.windows.focus(review)")
  app:wait(20)
  local summary = expect(app, true, start, 190, 0, 34)
  assert(summary["review.heading"] and summary["review.code"], app:screen())
  app:feed("gdz4")
  app:lua("naive.windows.current().state.error = 'Not mergeable' naive.ui.redraw()")
  app:wait(20)
  local review = pane(app, "plugin", "review").bounds
  local _, top = find(app, "#1  ")
  local _, status = find(app, "Not mergeable")
  local _, bottom = find(app, "g? keys")
  assert(top + 2 == review[2] and status == review[2] + review[4] and bottom == status + 1, app:screen())
  local left, right = review[1], review[1] + review[3]
  local seen = expect(app, true, left, right, top, bottom + 1)
  for _, name in ipairs { "review.tab", "statusline.git", "diff.added", "diff.removed" } do
    assert(seen[name], "no " .. name)
  end
  escapes(app)
  expect(app, false, 31, left - 1, top, bottom + 1)
  app:lua("naive.windows.focus(chat)")
  app:wait(20)
  expect(app, false, left, right, top, bottom + 1)
  expect(app, true, 31, left - 1, top, bottom + 1)
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
