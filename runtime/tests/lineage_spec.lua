local t = require("test")
require("naive.lineage")

local from, to = ("a"):rep(36), ("b"):rep(36)

t.it("waits for the first turn of a session whose earlier turns are not loaded", function()
  local links = { ["naive:source"] = "my:kind:" .. from }
  local session = { id = 1, links = links, has_older = true }
  naive.group("delegation"):clear()
  naive.defer = function(_, fn)
    fn()
  end
  naive.sessions.list = t.session_list { session }
  naive.sessions.turns = function()
    return { { uuid = ("c"):rep(36), accepted = false }, { uuid = to, accepted = true } }
  end
  naive.sessions.set_link = function(_, key, state)
    links[key] = state
  end
  local saved
  naive.sessions.relate_turns = function(relation, done)
    saved = relation
    done(relation)
  end
  naive.emit("session.start", { session = session })
  t.eq(nil, saved)
  t.eq("my:kind:" .. from, links["naive:source"])
  session.has_older = false
  naive.emit("session.start", { session = session })
  t.eq({ from = from, to = to, kind = "my:kind" }, saved)
  t.eq(nil, links["naive:source"])
end)
