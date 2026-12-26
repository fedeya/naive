-- A task watches a pull request, with GitHub and the clock under the test's control.
local app = naive.headless.new({ width = 100, height = 30 })
app:open("/work/api")
app:submit("Coordinate")
app:notify("reply", { session = 1, text = "Ready" })
app:lua([[
  local time, defer = os.time, naive.defer
  skipped = 0
  os.time = function(date) return date and time(date) or time() + skipped end
  -- The watcher counts the seconds itself, so its timers can fire early.
  naive.defer = function(ms, ...) return defer(math.min(ms, 20), ...) end
  pull = { state = "OPEN", mergeable = "MERGEABLE", headRefOid = "aaaaaaa1" }
  function checks(rollup, ...)
    pull.commits = { nodes = { { commit = {
      oid = pull.headRefOid, statusCheckRollup = { state = rollup, contexts = { nodes = { ... } } },
    } } } }
  end
  require("naive.review.api").activity = function(_, done) done(pull, nil, "me") end
  naive.sessions.create({
    parent = 1, background = true, prompt = "Port tokens", title = "Port tokens",
    links = { ["naive:subagent"] = "spawn", ["naive:report"] = "pending" },
  })
]])
app:lua([[naive.tools.call(naive.sessions.list()[2], nil, "watch_pull_request", { url = "https://github.com/acme/api/pull/7" })]])
app:lua([[checks("FAILURE", { name = "test", conclusion = "FAILURE", url = "https://ci/1" })]])
-- The next round of lookups is due.
local function later() app:lua("skipped = skipped + 61") end
local function task(expression) return app:lua(("=(function(task) return %s end)(naive.sessions.list()[2])"):format(expression)) end
local function prompts(id) return tonumber(app:lua(("=#naive.sessions.turns(%d)"):format(id))) end
local function wait(check)
  for _ = 1, 50 do
    if check() then return end
    app:wait(50)
  end
  error("timed out\n" .. app:screen(), 2)
end

-- Nothing arrives while it works.
later()
app:wait(200)
assert(prompts(2) == 1, prompts(2))
app:notify("reply", { session = 2, text = "Opened #7" })
app:wait(100)
local reported = prompts(1)
app:notify("reply", { session = 1, text = "Waiting" })
later()
wait(function() return prompts(2) == 2 end)
assert(app:lua("=naive.sessions.turns(2)[2].prompt"):find("- test https://ci/1", 1, true))
app:notify("reply", { session = 2, text = "Fixed" })
app:wait(100)
-- The coordinator only hears of the end.
assert(prompts(1) == reported, prompts(1))
assert(task("require('naive.schedules').label(task)"):find("waits CI/review", 1, true))
app:lua([[pull.headRefOid = "bbbbbbb2"; checks("SUCCESS", { name = "test", conclusion = "SUCCESS" })]])
-- It takes a second look before it says so.
wait(function()
  later()
  return prompts(2) == 3
end)
assert(app:lua("=naive.sessions.turns(2)[3].prompt"):find("All checks passed on commit bbbbbbb", 1, true))
app:notify("reply", { session = 2, text = "Ready to merge" })
wait(function() return prompts(1) == reported + 1 end)
assert(app:lua(("=naive.sessions.turns(1)[%d].prompt"):format(reported + 1)):find("Ready to merge", 1, true))
app:lua([[pull.state = "MERGED"]])
later()
wait(function() return task("#require('naive.schedules').list(task) == 0") == "true" end)
assert(prompts(2) == 3, prompts(2))
