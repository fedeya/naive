local t = require("test")

local function session(id, root)
  return {
    id = id,
    uuid = "member-" .. id,
    provider = id == 2 and "claude" or "codex",
    root = root or "/work",
    cwd = "/work-tree-" .. id,
    links = {},
    ready = true,
    saved = true,
  }
end

local function fixture(saved)
  local members = { session(1), session(2), session(3, "/other") }
  local turns, sent, timers = {}, {}, {}
  local finish, created
  naive.fs.read = function()
    return saved, nil, "not_found"
  end
  naive.fs.write = function(_, text)
    saved = text
    return true
  end
  naive.sessions.list = t.session_list(members)
  naive.sessions.set_link = function(id, key, value)
    members[id].links[key] = value
  end
  naive.sessions.on_finish = function(fn)
    finish = fn
  end
  naive.sessions.turns = function(id)
    return { turns[id] }
  end
  naive.sessions.follow_up = function(id, text, opts)
    assert(not members[id].busy)
    members[id].busy = true
    sent[#sent + 1] = id
    turns[id] = { prompt = text, prompt_item = { data = opts } }
  end
  naive.sessions.create = function(opts, done)
    created = opts
    local worker = session(4, opts.project)
    worker.links, worker.busy = opts.links, true
    members[4], turns[4] = worker, { prompt = opts.prompt }
    done(worker)
  end
  naive.defer = function(_, fn)
    timers[fn] = true
  end
  require("naive.message_board.daemon").setup { file = "/board" }
  local function flush()
    for _ = 1, 20 do
      if not next(timers) then
        return
      end
      local due = timers
      timers = {}
      for fn in pairs(due) do
        fn()
      end
    end
    error("Board did not settle")
  end
  local function change(action, args)
    args = args or {}
    args.root, args.room, args.action = "/work", args.room or "general", action
    local result, reason = naive.bridge.call("message_board.change", args)
    assert(result, reason)
    flush()
    return result
  end
  local function call(id, tool, args)
    local result = naive.tools.call(members[id], nil, tool, args or {})
    flush()
    return result
  end
  local function answer(id, text)
    local turn = turns[id] or {}
    turn.status, turn.items = "done", { { kind = "message", text = text } }
    turns[id], members[id].busy = turn, false
    finish(id, "completed")
    flush()
    if turns[id] == turn then
      turns[id] = nil
    end
  end
  return {
    members = members,
    sent = sent,
    change = change,
    call = call,
    answer = answer,
    created = function()
      return created
    end,
    disk = function()
      return naive.json.decode(saved)
    end,
    mirror = function()
      return require("naive.message_board").mirror.get("board")
    end,
  }
end

t.it("posts a conversation without creating work and explicitly converts it to a task", function()
  local b = fixture()
  b.change("auto")
  local id = b.change("post", { text = "What do you think?" })
  t.eq("message", b.mirror().threads[id].kind)
  t.eq(nil, b.created())
  assert(not pcall(b.call, 1, "board_claim", { thread = id }))
  b.change("task", { thread = id })
  t.eq("/work", b.created().project)
  t.eq("1", b.created().links["board:thread"])
  t.eq("task", b.call(4, "board_read", { thread = id }).kind)
  b.call(4, "board_finish", { result = "Ready" })
  b.answer(4, "Do not post this twice")
  t.eq(true, b.mirror().threads[id].done)
  t.eq(3, #b.disk().threads[id].messages)
end)

t.it("routes human mentions and a member question back to its author without echoing replies", function()
  local b = fixture()
  b.change("member", { uuid = "member-1" })
  b.change("member", { uuid = "member-2" })
  b.change("post", { text = "@codex1 How is it?" })
  t.eq({ 1 }, b.sent)
  b.call(1, "board_post", { thread = 1, text = "@claude1 Can you check?" })
  t.eq({ 1, 2 }, b.sent)
  b.answer(2, "Looks fine")
  t.eq({ 1, 2 }, b.sent)
  b.answer(1, "Checking")
  t.eq({ 1, 2, 1 }, b.sent)
  b.answer(1, "Confirmed")
  t.eq(5, #b.mirror().threads[1].messages)
  t.eq({ 1, 2, 1 }, b.sent)
  t.eq(0, #b.call(3, "board_read").threads)
  assert(not pcall(b.call, 3, "board_post", { thread = 1, text = "Wrong project" }))
end)

t.it("queues a broadcast behind private work and honors room membership", function()
  local b = fixture()
  b.members[2].busy = true
  for i = 1, 2 do
    b.change("member", { uuid = "member-" .. i, room = "design" })
  end
  b.change("post", { text = "No members here" })
  t.eq({}, b.sent)
  b.change("post", { text = "Feedback?", room = "design" })
  t.eq({ 1 }, b.sent)
  b.answer(2, "Private reply")
  t.eq({ 1, 2 }, b.sent)
  b.answer(2, "Public reply")
  t.eq(2, #b.mirror().threads[2].messages)
  t.eq("Public reply", b.disk().threads[2].messages[2].text)
  b.change("member", { uuid = "member-1", room = "design" })
  assert(not pcall(b.change, "post", { room = "design", text = "@codex1 hello" }))
  assert(not pcall(b.change, "member", { uuid = "member-3" }))
end)

t.it("keeps legacy threads readable and only lets the claimant finish once", function()
  local b = fixture(naive.json.encode {
    channels = { ["/work"] = {} },
    names = {},
    threads = {
      { id = 1, channel = "/work", kind = "task", title = "Test", messages = { { by = "You", text = "Test" } } },
    },
  })
  t.eq("general", b.call(1, "board_read", { thread = 1 }).channel)
  b.call(1, "board_claim", { thread = 1 })
  assert(not pcall(b.call, 2, "board_claim", { thread = 1 }))
  assert(not pcall(b.call, 2, "board_finish", { result = "No" }))
  b.call(1, "board_finish", { result = "Yes" })
  assert(not pcall(b.call, 1, "board_finish", { result = "Twice" }))
  t.eq("Yes", b.mirror().threads[1].messages[3].text)
end)

t.it("requires an existing conversation before subscribing to a channel", function()
  local b = fixture()
  b.members[1].saved = false
  assert(not pcall(b.change, "member", { uuid = "member-1" }))
  b.change("post", { text = "Anyone here?" })
  t.eq({}, b.sent)
end)
