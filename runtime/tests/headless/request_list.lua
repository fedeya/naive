local function client(height)
  local app = naive.headless.new { width = 100, height = height or 24 }
  app:open("/work/alpha")
  app:submit("Format the report")
  app:feed("<Esc>")
  return app
end

local function ask(app, id, title)
  app:notify("request", {
    session = 1,
    request = {
      id = id,
      kind = "choice",
      title = title,
      description = "Pick one",
      actions = {
        { id = "upper", label = "Upper case", detail = "LIKE\nTHIS" },
        { id = "lower", label = "Lower case" },
      },
    },
  })
end

local function record(app)
  app:lua([[
    answers = {}
    naive.requests.respond = function(item, action) answers[#answers + 1] = item.id .. ":" .. action end
  ]])
end

local function answered(app, expected)
  local got = app:lua("print(table.concat(answers, ' '))"):gsub("\n", "")
  assert(got == expected, got)
end

local function row(app, text)
  local y = 0
  for line in app:screen():gmatch("[^\n]+") do
    if line:find(text, 1, true) then
      return y, line
    end
    y = y + 1
  end
end

local tall = client()
record(tall)
ask(tall, "a", "Case")
local heading, first, last = row(tall, "Case · Pick one"), row(tall, "Upper case  LIKE THIS"), row(tall, "Lower case")
assert(heading and first == heading + 1 and last == first + 1, tall:screen())
tall:click(40, last)
answered(tall, "a:lower")
tall:feed("<C-l><C-j>")
tall:feed("ggyy")
tall:lua("assert(naive.registers.get().text == 'Upper case  LIKE THIS')")
tall:feed("<CR>")
answered(tall, "a:lower a:upper")
tall:feed("/lower<CR><CR>")
answered(tall, "a:lower a:upper a:lower")

local low = client(9)
record(low)
ask(low, "a", "Case")
local _, line = row(low, "Upper case · Case · Pick one")
assert(line and not row(low, "Lower case"), low:screen())
low:click(40, (row(low, "Upper case")))
answered(low, "a:upper")
low:feed("<C-l><C-j>j<CR>")
answered(low, "a:upper a:lower")

local app = client()
ask(app, "a", "Case")
app:lua([[
  local at = naive.windows.current() and naive.windows.list()[1]
  reader = "@window:" .. at.id .. ":requests/1/1/a"
  buffer = naive.ui.document_state(reader).buffer
  assert(naive.ui.document_state(reader).rows == 2)
]])
ask(app, "b", "Second")
app:lua("shown = buffer.revision")
app:notify("reply", { session = 1, text = "Done" })
assert(not row(app, "Case") and not row(app, "Second") and not row(app, "Lower case"), app:screen())
app:lua("assert(not naive.ui.document_state(reader) and buffer.revision > shown, 'the rows are gone')")
for i = 1, 3 do
  app:submit("Again")
  ask(app, "r" .. i, "Round " .. i)
  assert(row(app, "Round " .. i) and row(app, "Upper case"), app:screen())
  app:lua(([[
    local at = naive.windows.list()[1]
    local state = naive.ui.document_state(("@window:%%d:requests/1/%d/r%d"):format(at.id))
    assert(state.buffer == buffer and state.cursor.item == "upper" and state.rows == 2)
  ]]):format(i + 1, i))
  app:notify("reply", { session = 1, text = "Done" })
  assert(not row(app, "Upper case"), app:screen())
end

do
  local choices = client()
  record(choices)
  choices:lua('naive.keymap.set("n", "ga", naive.requests.approve)')
  choices:notify("request", {
    session = 1,
    request = {
      id = "mode",
      kind = "choice",
      title = "Mode",
      description = "Pick one",
      actions = { { id = "approve", label = "Accept" }, { id = "lower", label = "Lower case" } },
    },
  })
  local y, first_line = row(choices, "ga Accept")
  local _, second_line = row(choices, "Lower case")
  assert(first_line and second_line, choices:screen())
  assert(first_line:find("Accept") == second_line:find("Lower case"), choices:screen())
  local before = first_line:match("^(.-)ga Accept")
  choices:click(utf8.len(before), y)
  answered(choices, "mode:approve")
  choices:feed("<C-l><C-j>ggyy")
  choices:lua("assert(naive.registers.get().text == 'Accept')")
end
