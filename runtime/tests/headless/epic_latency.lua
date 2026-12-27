local app = naive.headless.new { width = 180, height = 38, backend = "history" }
app:open("/work/latency")
app:lua([[
  naive.g.hide_sidebar = true
  full = naive.transcript.render
  naive.transcript.render = function() return {} end
  local notes = {}
  for i = 1, 40 do
    notes[i] = { section = "Decisions", text = "Preserve the **source** for item " .. i }
  end
  naive.tools.call(naive.sessions.list({id=1})[1], nil, "start_epic", { title = "Release", items = notes })
]])
local block = [[## Findings

The **renderer** keeps finished rows between windows. See [notes](https://example.org/notes).

- Read each updated block and wrap the new lines.
- Keep the top of the viewport on the original source after resizing the terminal.

| Step | Cost |
|---|---|
| wrap | linear |
| paint | constant |

```rust
fn main() {
    println!("hello");
}
```

]]
for i = 1, 100 do
  app:submit("Review item " .. i)
  app:notify("tool", { id = "shell", title = "Shell  cargo test", text = ("test passed\n"):rep(30) })
  app:notify("append", { text = block:rep(12 + i % 23) .. "End of reply " .. i })
  app:notify("finish", {})
end
for i = 1, 40 do
  app:lua(([[
    local n = %d
    local links = { ["naive:subagent"] = "spawn" }
    if n <= 15 then links["https://github.com/example/project/pull/" .. n] = "merged" end
    naive.sessions.create { parent = 1, background = true, title = "Task " .. n, prompt = "Task " .. n, links = links }
  ]]):format(i))
end
app:feed("<Esc>")
app:lua([[
  reads, workers, prepares = 0, 0, 0
  local turns, stream, document = naive.sessions.turns, naive.buffers.markdown, naive.ui.document
  naive.sessions.turns = function(id,opts)
    if opts and opts.output then reads=reads+1 end
    return turns(id,opts)
  end
  naive.buffers.markdown = function(...)
    workers=workers+1
    return stream(...)
  end
  local callbacks = {}
  naive.ui.document = function(opts)
    local f=opts.prepare
    if f and opts.key=="naive.history" then
      callbacks[f] = callbacks[f] or function(...)
        prepares = prepares + 1
        f(...)
        if checkpoint then
          start_reads, start_prepares, checkpoint = reads, prepares, false
        end
      end
      opts.prepare=callbacks[f]
    end
    return document(opts)
  end
]])
app:begin_frame(true)
app:lua("naive.transcript.render=full")
print("open", (app:end_frame()))
assert(app:screen():find("End of reply 100"), app:screen())
app:feed(":epics")
app:begin_frame()
app:feed("<CR>")
print("split", (app:end_frame()))
assert(
  app:screen():find("15 PRs") and app:screen():find("Task ") and app:screen():find("End of reply 100"),
  app:screen()
)
local function keys(name, first, second)
  local times = {}
  local changed = 0
  for i = 1, 50 do
    app:begin_frame()
    app:feed(i <= 25 and first or second)
    local ms, bytes = app:end_frame()
    if bytes > 0 then
      changed = changed + 1
    end
    times[i] = ms
  end
  table.sort(times)
  print(name, times[25], times[48], changed, table.concat(times, ","))
  assert(changed > 0, app:screen())
end
local function counters(name)
  print(name, app:lua("print(reads - start_reads, prepares - start_prepares, workers)"))
end
app:lua("checkpoint=true start_reads=reads start_prepares=prepares")
keys("epic", "j", "k")
counters("epic_counts")
app:feed("<C-h>")
app:feed("G")
app:lua("checkpoint=true start_reads=reads start_prepares=prepares")
keys("conversation", "k", "j")
counters("conversation_counts")
