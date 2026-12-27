local perf = require("naive.preview.perf")
local preview = require("naive.preview")
local app = naive.headless.new { width = 90, height = 20 }
app:open("/work/alpha")
app:submit("Review the timeline")
local lines = {}
for i = 1, 80 do lines[i] = "- Frame " .. i end
app:notify("reply", { session = 1, text = table.concat(lines, "\n") })
local before = app:screen()
local result = perf.run(app, { count = 8, native = true, budget = 1000 }, preview.actions)
assert(result.initial_bytes > 0 and result.bytes > 0)
assert(result.changed_frames == 8 and result.image_frames == 0)
assert(result.p50_ms <= result.p95_ms and result.p99_ms == result.max_ms)
assert(#result.samples == 8 and app:screen() == before)
local total = 0
for _, sample in ipairs(result.samples) do
  assert(sample.ms >= sample.input_ms and sample.input_ms >= sample.backend_ms)
  total = total + sample.bytes
end
assert(total == result.bytes)

local fake = { begin_frame = function() end }
local i = 0
function fake:end_frame()
  i = i + 1
  return 101 - i, i % 2, 0, 0, i % 2
end
local fixed = perf.run(fake, { count = 100, budget = 95, action = "noop", args = {} }, { noop = { run = function() end } })
assert(fixed.p50_ms == 49 and fixed.p95_ms == 94 and fixed.p99_ms == 98 and fixed.max_ms == 99)
assert(fixed.slow_frames == 4 and fixed.image_frames == 50 and fixed.changed_frames == 50)

local timed = naive.headless.new { width = 100, height = 20, backend = "timed" }
timed:open("/work/alpha")
timed:lua("naive.transcript.render = naive.transcript.views.summary")
timed:submit("Check the build")
timed:lua("assert(naive.sessions.turns(1)[1].duration_ms == nil)")
timed:notify("complete", { duration_ms = 154000 })
timed:lua("assert(naive.sessions.turns(1)[1].duration_ms == 154000)")
assert(timed:screen():find("Worked for 2m 34s · 1 tool call", 1, true), timed:screen())
timed:submit("Run again")
timed:wait(10)
timed:notify("complete", { duration_ms = 0 })
timed:lua("assert(naive.sessions.turns(1)[2].duration_ms == 0)")
