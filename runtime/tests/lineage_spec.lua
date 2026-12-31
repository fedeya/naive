local t = require("test")
local lineage = require("naive.lineage")

local from, to = ("a"):rep(36), ("b"):rep(36)

t.it("waits for the first turn of a session whose earlier turns are not loaded", function()
  local links = { ["naive:source"] = "my:kind:" .. from }
  local session = { id = 1, links = links, has_older = true }
  naive.scope("delegation", { clear = true }):close()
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
  t.host.route("session.start", { session = session })
  t.eq(nil, saved)
  t.eq("my:kind:" .. from, links["naive:source"])
  session.has_older = false
  t.host.route("session.start", { session = session })
  t.eq({ from = from, to = to, kind = "my:kind" }, saved)
  t.eq(nil, links["naive:source"])
end)

t.it("takes the latest accepted turn as the source, skipping one still being sent", function()
  local list = {
    { uuid = "first", accepted = true },
    { uuid = "source", accepted = true },
    { uuid = "failed", accepted = false },
    { uuid = "sending", accepted = false },
  }
  naive.sessions.turns = function(_, opts)
    local index = math.min(opts.through or #list, #list)
    local turn = list[index]
    return { turn and { uuid = turn.uuid, accepted = turn.accepted, index = index } }
  end
  t.eq({ kept = "yes", ["naive:source"] = "branched:source" }, lineage.links(1, "branched", { kept = "yes" }))
  list[4].accepted = true
  t.eq({ ["naive:source"] = "spawned:sending" }, lineage.links(1, "spawned"))
  list = { { uuid = "sending", accepted = false } }
  t.eq({}, lineage.links(1, "spawned"))
  list = {}
  t.eq({}, lineage.links(1, "spawned"))
end)
