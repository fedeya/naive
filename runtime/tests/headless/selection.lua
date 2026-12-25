local app = naive.headless.new({ width = 100, height = 26 })

local function find(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then return utf8.len(line:sub(1, at - 1)), y end
    y = y + 1
  end
  error("missing " .. text .. "\n" .. app:screen())
end

local function copied()
  app:wait(20) -- Listeners run as separate actions.
  return app:inspect().clipboard
end

local function select(from, to)
  local x, y = find(from)
  local tx, ty = find(to)
  app:drag(x, y, tx + utf8.len(to) - 1, ty)
  return copied()
end

local function mouse(kind, x, y)
  app:input({ Mouse = { kind = { [kind] = "Left" }, column = x, row = y, modifiers = "" } })
end

local function eq(expected, actual)
  assert(expected == actual, ("expected %q, got %q"):format(tostring(expected), tostring(actual)))
end

app:open("/work/beta")
app:submit("Review this diff")
app:notify("reply", { session = 1, text = [[
All tests passed. This paragraph is deliberately long so that it wraps around the edge of the conversation pane at least once.

- first item
- second item

```sh
cargo test --workspace
./deploy --now
```

```make
build:
	cargo build	--release
```

See https://example.test/page now.]] })

-- Copy the source lines instead of the rows on screen.
eq("deliberately long so that it wraps around", select("deliberately", "around"))
assert(app:screen():find("Copied", 1, true))
eq("• first item\n• second item", select("• first", "second item"))
eq("cargo test --workspace\n./deploy --now", select("cargo test", "--now"))

-- A Makefile needs its tabs.
eq("build:\n\tcargo build\t--release", select("build:", "--release"))

-- A drag over a link copies it. Only a click opens it.
app:lua("naive.transcript.on_click = function(value) clicked = value end")
eq("https://example.test/page", select("https://example", "/page"))
eq("nil", app:lua("=clicked"))
app:click(find("example.test"))
assert(app:lua("=clicked"):find("https://example.test/page", 1, true))

-- Escape abandons the selection.
local x, y = find("cargo test")
mouse("Down", x, y)
mouse("Drag", x + 4, y)
app:feed("<Esc>")
mouse("Up", x + 4, y)
eq("https://example.test/page", copied())

-- Yanks reach the clipboard too, except into a named register or when deleting.
app:feed("yia")
assert(copied():find("\n\tcargo build\t--release", 1, true))
local answer = copied()
app:feed('"ayip')
eq(answer, copied())
assert(app:screen():find("Yanked 16 bytes into a", 1, true))
app:feed("i")
app:type("one two")
app:feed("<Esc>0dw")
eq(answer, copied())
app:feed("yiw")
eq("two", copied())
app:feed("dd")
app:click(find("All tests"))

-- A plugin can decide what happens with the text. Failed actions copy nothing.
app:lua([[
  naive.group("clipboard", { clear = true }):on("selection.finish", function(event)
    naive.clipboard.write("<" .. event.text .. ">")
  end)
]])
eq("<cargo>", select("cargo", "cargo"))
app:lua("naive.try_action(function() naive.clipboard.write('lost') error('failed') end)")
eq("<cargo>", copied())

-- Output that arrives during the drag moves nothing under the pointer.
app:submit("Continue")
x, y = find("cargo test")
mouse("Down", x, y)
mouse("Drag", x + 4, y)
app:notify("reply", { session = 1, text = ("filler\n\n"):rep(30) })
local now_x, now_y = find("cargo test")
assert(now_x == x and now_y == y)
mouse("Up", x + 4, y)
eq("<cargo>", copied())
assert(not app:screen():find("cargo test", 1, true))

-- A table copies the text of its cells with tabs between them, and leaves its box.
app = naive.headless.new({ width = 60, height = 24 })
app:open("/work/gamma")
app:submit("Compare")
app:notify("reply", { session = 1, text = [[
Before.

| File | Why it matters | Lines |
|---|---|--:|
| `markdown.rs` | Lays out replies while they arrive, and tables with them | 824 |
| `html.rs` | | 635 |

After.]] })
assert(app:screen():find("│ arrive, and tables", 1, true), app:screen())
eq(
  "Before.\n\nFile\tWhy it matters\tLines\n"
    .. "markdown.rs\tLays out replies while they arrive, and tables with them\t824\n"
    .. "html.rs\t\t635\n\nAfter.",
  select("Before", "After.")
)
eq("markdown.rs\tLays out replies while they", select("markdown.rs", "while they"))
eq("out replies", select("out", "replies"))
-- A drag inside one column stays in it, down a cell or down the table.
eq("Lays out replies while they arrive, and tables with them", select("Lays", "with them"))
eq("File\nmarkdown.rs\nhtml.rs", select("File", "html.rs"))
eq("824\n635", select("824", "635"))
