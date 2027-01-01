local agents = require("naive.sources.agents")
local side = require("naive.side")
local scope = naive.scope("defaults.slash", { clear = true })

scope:defer(naive.slash.add("side", side.run_side, {
  desc = "Open a side chat with an optional question",
  args = "optional",
}))

scope:defer(naive.slash.add("spawn", side.run_spawn, {
  desc = "Start a background task",
  hint = "<agent[:model]> <task>",
  args = true,
  complete = agents.spawn,
}))
