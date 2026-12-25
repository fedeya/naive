local t = require("test")
local agents = require("naive.subagents")

t.it("goes up one level from a nested conversation", function(app)
  app:restore { { title = "Root" }, { parent = 1 }, { parent = 2 } }
  app:feed(" ab")
  t.eq(2, app:current().id)
  app:feed(" ab")
  t.eq(1, app:current().id)
  app:feed(" as")
  t.eq("No subagents in this conversation", app:notice())
end)

t.it("groups updates by native thread and keeps running agents first", function()
  local turns, sessions = naive.sessions.turns, naive.sessions.list
  local function agent(id, status, title)
    return { id = id, status = status, data = {
      agent = { provider = "codex", id = id, title = title, spawn = title ~= nil },
    } }
  end
  naive.sessions.turns = function()
    return {
      { items = { agent("a", "running", "Read"), agent("b", "running", "Review") } },
      { items = { agent("a", "completed"), agent("unrelated", "running") } },
    }
  end
  naive.sessions.list = function() return {} end
  local items = agents.list(1)
  naive.sessions.turns, naive.sessions.list = turns, sessions
  t.eq(2, #items)
  t.eq("Review", items[1].title)
  t.eq("Read", items[2].title)
  t.eq("completed", items[2].status)
end)
