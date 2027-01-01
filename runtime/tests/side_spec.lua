local t = require("test")
local side = require("naive.side")

---A child that is active and its parent, with the actions that the module takes.
local function fixture()
  local parent = { id = 1, uuid = "p", conversation = {}, loaded_turns = 1, has_older = true }
  local child = { id = 2, uuid = "c", parent = 1, conversation = {}, active = true }
  for _, session in ipairs { parent, child } do
    session.conversation.kind, session.conversation.session = "conversation", session.id
    session.root, session.project = "/work", "work"
  end
  local seen = { current = child.conversation }
  naive.sessions.list = t.session_list { parent, child }
  naive.defer = function(_, fn)
    fn()
  end
  naive.notify = function(text)
    seen.notice = text
  end
  naive.windows.current = function()
    return { id = 9, resource = seen.current }
  end
  naive.windows.find = function(opts)
    return opts.resource == parent.conversation and seen.window or nil
  end
  naive.windows.set_resource = function(_, resource)
    seen.current, parent.active, child.active = resource, true, false
  end
  naive.windows.focus = function()
    seen.current, parent.active, child.active = parent.conversation, true, false
  end
  naive.windows.set_turn = function(index)
    seen.turn = index
  end
  naive.sessions.load = function(_, done)
    done()
  end
  naive.sessions.load_older = function(_, _, done)
    parent.loaded_turns, parent.has_older = 3, false
    done(true, false)
  end
  naive.sessions.turns = function(_, opts)
    if opts.last then
      return { { uuid = "latest", index = parent.loaded_turns, accepted = true } }
    end
    if parent.loaded_turns == 1 then
      return { { uuid = "latest", index = 1 } }
    end
    return { { uuid = "source", index = 1 }, { uuid = "other", index = 2 } }
  end
  naive.sessions.turn_relations = function(query, done)
    seen.query, seen.answer = query, done
  end
  return seen, parent, child
end

local function from(kind, session, turn)
  return { kind = kind, from_session = session, from_turn_uuid = turn }
end

t.it("returns to the turn a session came from, even in a page not loaded yet", function()
  local seen = fixture()
  side.parent()
  local jumps = require("naive.jumplist").list()
  t.eq(2, jumps[1].session)
  t.eq(9, jumps[1].window)
  t.eq({ sessions = { 2 }, direction = "incoming" }, seen.query)
  seen.answer {
    from("messaged", 1, "latest"),
    from("spawned", 7, "latest"),
    from("branched", 1, "source"),
  }
  t.eq(1, seen.turn)
  t.eq(nil, seen.notice)
end)

t.it("leaves a terminal tab of the parent before showing the turn", function()
  local seen, parent = fixture()
  seen.window = { id = 17 }
  side.parent()
  local shell = {}
  seen.current = shell
  local focus = naive.windows.focus
  naive.windows.focus = function(id)
    t.eq(17, id)
    assert(seen.current == shell)
    focus(id)
  end
  seen.answer { from("delegated", 1, "source") }
  assert(seen.current == parent.conversation)
  t.eq(1, seen.turn)
end)

t.it("only focuses the parent without a usable relation or after leaving it", function()
  for _, relations in ipairs { {}, { from("messaged", 1, "source") }, false } do
    local seen, parent = fixture()
    side.parent()
    seen.answer(relations or nil, not relations and "This workspace does not support turn relations" or nil)
    assert(parent.active)
    t.eq(nil, seen.turn)
    t.eq(nil, seen.notice)
  end
  local seen, parent, child = fixture()
  side.parent()
  parent.active, child.active = false, true
  seen.answer { from("branched", 1, "source") }
  t.eq(nil, seen.turn)
end)

t.it("remembers the latest turn of the parent in side chats and tasks", function()
  fixture()
  naive.backends.list = function()
    return { "codex" }
  end
  local created
  naive.sessions.create = function(opts)
    created = opts
  end
  naive.slash.submit(1, "/side")
  t.eq("branched:latest", created.links["naive:source"])
  naive.slash.submit(1, "/spawn codex Review")
  t.eq({ ["naive:subagent"] = "spawn", ["naive:source"] = "spawned:latest" }, created.links)
  naive.sessions.turns = function()
    return nil, "loading"
  end
  naive.slash.submit(1, "/side")
  t.eq({}, created.links)
end)
