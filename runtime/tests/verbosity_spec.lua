local t = require("test")
local transcript = naive.transcript
local views = transcript.views
local ui = naive.ui

t.describe("Transcript verbosity", function()
  t.it("completes and validates the setting before opening a session", function(app)
    app:feed(":")
    app:filter("set ver")
    app:feed("<Tab>")
    local dialog = app:dialog()
    t.eq("set verbosity=", dialog.text)
    assert(dialog.rows[1]:find("● full"))
    app:filter("set verbosity=bad")
    app:feed("<CR>")
    assert(app:dialog().rows[1]:find("No matching value"))
    t.eq(views.full, transcript.render)
    app:filter("set verbosity compact")
    app:feed("<CR>")
    t.eq(nil, app:dialog())
    t.eq(views.compact, transcript.render)

    app:open("/a")
    for _, step in ipairs { { "compact", "summary" }, { "summary", "minimal" }, { "minimal", "full" } } do
      app:feed(":")
      app:filter("set verbosity=")
      local choices = table.concat(app:dialog().rows, "\n")
      assert(choices:find("● " .. step[1], 1, true), choices)
      app:filter("set verbosity=" .. step[2])
      app:feed("<CR>")
      t.eq(nil, app:dialog())
      t.eq(views[step[2]], transcript.render)
    end
  end)

  t.it("restores a custom projection after switching views", function(app)
    local function custom() return {} end
    transcript.render = custom
    for _, view in ipairs { "compact", "custom" } do
      app:feed(":")
      app:filter("set verbosity=" .. view)
      app:feed("<CR>")
      t.eq(nil, app:dialog())
      t.eq(view == "custom" and custom or views.compact, transcript.render)
    end
  end)
end)

local prompt = { id = "prompt", kind = "prompt", status = "completed" }
local command = { id = "a", kind = "command", status = "completed" }
local tool = { id = "b", kind = "tool", status = "completed" }
local message = { id = "reply", kind = "message", status = "completed" }
local running = { id = "c", kind = "command", status = "running" }
local failed = { id = "d", kind = "tool", status = "failed" }

local view = { window = 1, width = 80 }

local function compact(items, fields)
  local turn = { prompt = prompt, items = items, status = "done" }
  for key, value in pairs(fields or {}) do turn[key] = value end
  local blocks = views.compact(turn, view)
  t.eq(ui.item(prompt), table.remove(blocks, 1))
  return blocks
end

local function summarize(turns, opts)
  if turns.prompt then turns = { turns } end
  return views.summary.render(turns, opts or view)
end

local function text(fold)
  local parts = {}
  for i, span in ipairs(fold.summary) do parts[i] = span.text end
  return table.concat(parts)
end

local function call(id, status, title, kind)
  return { id = id, kind = kind or "command", status = status, title = title or "Shell   " .. id }
end

t.describe("Compact transcript", function()
  t.it("groups a call from the moment it starts and keeps one row as the group grows", function()
    local items, expected = {}, {
      { "running", "1 tool call  Shell a" },
      { "completed", "1 tool call  Shell a" },
      { "running", "2 tool calls  Shell b" },
      { "failed", "2 tool calls · 1 failed  Shell b" },
    }
    for step, want in ipairs(expected) do
      local index = (step + 1) // 2
      items[index] = call(index == 1 and "a" or "b", want[1])
      local blocks = compact(items, { status = "working" })
      t.eq(1, #blocks)
      t.eq("fold", blocks[1].kind)
      t.eq("calls:a", blocks[1].key)
      t.eq(want[2], text(blocks[1]))
      t.eq(index, #blocks[1].children)
    end
    t.eq("2 tool calls · 1 failed", text(compact(items)[1]))
  end)

  t.it("names the call still running when a later one finishes first", function()
    local fold = compact({ call("a", "running"), call("b", "completed") }, { status = "working" })[1]
    t.eq("2 tool calls  Shell a", text(fold))
  end)

  t.it("only splits groups at messages and unknown kinds", function()
    local thought = call("thought", "completed", "Thought for 2s", "thinking")
    local edit = call("edit", "completed", "Edit    a.rs", "edit")
    local report = call("report", "completed", "Coverage", "report")
    local blocks = compact({
      call("a", "completed"), thought, edit, call("b", "declined"), message, call("c", "completed"), report,
    }, { status = "working" })
    t.eq(4, #blocks)
    t.eq("2 tool calls · 1 edit · 1 declined", text(blocks[1]))
    t.eq(4, #blocks[1].children)
    t.eq(ui.item(message), blocks[2])
    t.eq("1 tool call", text(blocks[3]))
    t.eq(ui.item(report), blocks[4])
  end)

  t.it("shows thinking in the group row and unwraps it when no call follows", function()
    local thought = call("thought", "running", "Thinking…", "thinking")
    t.eq("Thinking…", text(compact({ thought }, { status = "working" })[1]))
    t.eq({ ui.item(thought), ui.item(message) }, compact({ thought, message }))
  end)

  t.it("keeps only the edit under review below its group", function()
    local first, edit = call("a", "completed"), call("edit", "running", "Edit    a.rs", "edit")
    local other = call("other", "running", "Edit    b.rs", "edit")
    local function shown(items, request)
      local ids = {}
      for i, block in ipairs(compact(items, { status = "working", requests = { request } })) do
        ids[i] = block.key or block.source.id
      end
      return ids
    end
    local approval = { kind = "approval", data = { item = "edit" } }
    t.eq({ "calls:a", "edit" }, shown({ first, edit, other }, approval))
    t.eq({ "calls:edit", "edit" }, shown({ edit, other }, approval))
    t.eq({ "edit" }, shown({ edit }, approval))
    t.eq({ "calls:a", "edit", "other" }, shown({ first, edit, other }, { kind = "approval" }))
    t.eq({ "calls:a" }, shown({ first, edit }, { kind = "approval", data = { item = "a" } }))
    t.eq({ "calls:a" }, shown({ first, edit }, { kind = "question", data = {} }))
    t.eq({ "calls:a" }, shown({ first, edit }))
    edit.status = "completed"
    t.eq({ "calls:a" }, shown({ first, edit }, approval))
  end)

  t.it("fits the latest call in a narrow window", function()
    local turn = { prompt = prompt, status = "working", items = { call("a", "running", ("long "):rep(20)) } }
    for _, width in ipairs { 12, 24, 40 } do
      local fold = views.compact(turn, { window = 1, width = width })[2]
      assert(naive.str.width(text(fold)) <= math.max(11, width - 6), text(fold))
    end
  end)
end)

t.it("minimal hides completed activity but keeps prompts, messages and non-completed calls", function()
  local followup = { id = "followup", kind = "prompt", status = "completed" }
  local thinking = { id = "thought", kind = "thinking", status = "completed" }
  local turn = { prompt = prompt, items = { thinking, command, failed, message, followup, tool, running } }
  t.eq({
    ui.item(prompt), ui.item(failed), ui.item(message), ui.item(followup), ui.item(running),
  }, views.minimal(turn))
end)

t.describe("Transcript summary", function()
  local update = call("update", "completed", "Progress", "message")
  local thought = call("thought", "completed", "Thought", "thinking")
  local edit = call("edit", "completed", "Edit", "edit")

  t.it("folds commentary and activity in order only once the turn finishes", function()
    local items = { update, thought, command, edit, message }
    local turn = { prompt = prompt, items = items, status = "working" }
    t.eq(views.compact(turn, view), summarize(turn))
    turn.status = "done"
    local blocks = summarize(turn)
    t.eq(3, #blocks)
    t.eq(ui.item(prompt), blocks[1])
    t.eq("fold", blocks[2].kind)
    t.eq("worked", blocks[2].key)
    t.eq("Worked · 1 tool call · 1 edit", text(blocks[2]))
    t.eq({ ui.item(update), ui.item(thought), ui.item(command), ui.item(edit) }, blocks[2].children)
    t.eq(ui.item(message), blocks[3])
  end)

  t.it("shows the duration once and counts only calls and edits in each fold", function()
    local items = { update, thought }
    for i = 1, 12 do items[#items + 1] = call("call" .. i, "completed") end
    for i = 1, 3 do items[#items + 1] = call("edit" .. i, "completed", "Edit", "edit") end
    local declined = call("declined", "declined")
    items[#items + 1] = declined
    items[#items + 1] = tool
    items[#items + 1] = message
    local turn = { prompt = prompt, items = items, status = "done", duration_ms = 154999 }
    local blocks = summarize(turn)
    t.eq("Worked for 2m 34s · 12 tool calls · 3 edits", text(blocks[2]))
    t.eq(ui.item(declined), blocks[3])
    t.eq("Worked · 1 tool call", text(blocks[4]))
    t.eq("Worked for 2m 34s", text(summarize(turn, { window = 1, width = 25 })[2]))
    t.eq("Worked", text(summarize(turn, { window = 1, width = 12 })[2]))
  end)

  t.it("counts failed attempts before the reply and prioritizes errors on narrow screens", function()
    local retry = call("retry", "failed")
    local turn = {
      prompt = prompt, items = { failed, update, retry, command, message }, status = "done", duration_ms = 154000,
    }
    local blocks = summarize(turn)
    t.eq(3, #blocks)
    t.eq("Worked for 2m 34s · 3 tool calls · 2 errors", text(blocks[2]))
    t.eq("warning", blocks[2].summary[2].style)
    t.eq({ ui.item(failed), ui.item(update), ui.item(retry), ui.item(command) }, blocks[2].children)
    t.eq(ui.item(message), blocks[3])
    t.eq("Worked for 2m 34s · 2 errors", text(summarize(turn, { width = 40 })[2]))
    t.eq("Worked · 2 errors", text(summarize(turn, { width = 25 })[2]))
    t.eq("Worked", text(summarize(turn, { width = 12 })[2]))
    turn.items = { message, failed }
    t.eq(views.full(turn), summarize(turn))
  end)

  t.it("formats short and long turns without inventing counts for commentary", function()
    local turn = { prompt = prompt, items = { update, message }, status = "done" }
    t.eq("Worked", text(summarize(turn)[2]))
    for ms, label in pairs { [0] = "<1s", [5100] = "5s", [60000] = "1m 0s", [3780000] = "1h 3m" } do
      turn.duration_ms = ms
      t.eq("Worked for " .. label, text(summarize(turn)[2]))
    end
  end)

  t.it("preserves the last message even with trailing activity and skips empty folds", function()
    local turn = { prompt = prompt, items = { message }, status = "done" }
    t.eq(views.full(turn), summarize(turn))
    turn.items = { update, message, tool }
    local blocks = summarize(turn)
    t.eq({ ui.item(update) }, blocks[2].children)
    t.eq(ui.item(message), blocks[3])
    t.eq({ ui.item(tool) }, blocks[4].children)
    assert(blocks[2].key ~= blocks[4].key)
  end)

  t.it("keeps barriers visible while folding completed custom items", function()
    local followup = call("followup", "completed", "Also check tests", "prompt")
    local compact_mark = call("compact", "completed", "Context compacted", "compaction")
    local custom = call("report", "completed", "Coverage", "report")
    local turn = {
      prompt = prompt, status = "done",
      items = { command, followup, tool, failed, running, compact_mark, custom },
    }
    local blocks = summarize(turn)
    t.eq({ ui.item(command) }, blocks[2].children)
    t.eq(ui.item(followup), blocks[3])
    t.eq({ ui.item(tool) }, blocks[4].children)
    t.eq(ui.item(failed), blocks[5])
    t.eq(ui.item(running), blocks[6])
    t.eq(ui.item(compact_mark), blocks[7])
    t.eq("Worked · 1 tool call", text(blocks[8]))
    t.eq({ ui.item(custom) }, blocks[8].children)

    turn.items[#turn.items + 1] = message
    local recovered = summarize(turn)
    t.eq("Worked · 2 tool calls · 1 error", text(recovered[4]))
    t.eq({ ui.item(tool), ui.item(failed) }, recovered[4].children)
    t.eq(ui.item(running), recovered[5])
    t.eq(ui.item(compact_mark), recovered[6])
    t.eq({ ui.item(custom) }, recovered[7].children)
    t.eq(ui.item(message), recovered[8])
  end)

  t.it("folds continuation steers inside Worked and splits at human steers", function()
    local steer_update = {
      id = "steer-agent", kind = "prompt", status = "completed",
      data = { origin = { kind = "naive.messages", continues = true, data = { agents = { { session = "child-1" } } } } },
    }
    local steer_human = { id = "steer-user", kind = "prompt", status = "completed" }
    local r1 = call("r1", "completed", "First", "message")
    local r2 = call("r2", "completed", "Second", "message")
    local turn = { prompt = prompt, status = "done", items = { command, steer_update, r1, steer_human, tool, r2 } }
    local blocks = summarize(turn)
    t.eq(ui.item(prompt), blocks[1])
    t.eq("Worked · 1 agent update · 1 tool call", text(blocks[2]))
    t.eq({ ui.item(command), ui.item(steer_update) }, blocks[2].children)
    t.eq(ui.item(r1), blocks[3])
    t.eq(ui.item(steer_human), blocks[4])
    t.eq("Worked · 1 tool call", text(blocks[5]))
    t.eq(ui.item(r2), blocks[6])
  end)

  t.it("leaves interrupted and failed turns open for diagnosis", function()
    for _, status in ipairs { "interrupted", "error" } do
      local turn = { prompt = prompt, items = { update, command, failed }, status = status }
      t.eq(views.full(turn), summarize(turn))
    end
  end)
end)

t.describe("Agent updates and continuations", function()
  local function update(kind, items, ms, extra)
    local origin = {
      kind = kind,
      continues = true,
      data = { agents = { { status = "completed", session = extra and extra.session or "child-1" } } },
    }
    if extra then
      origin.source_turn = extra.source_turn
      origin.source_turns = extra.source_turns
      if extra.continues ~= nil then origin.continues = extra.continues end
    end
    return {
      uuid = extra and extra.uuid or "turn-update",
      prompt = { id = "", kind = "prompt", status = "completed", data = { origin = origin } },
      items = items, duration_ms = ms, status = "done",
    }
  end

  t.it("folds a human acknowledgement and subsequent matching continuations into one Worked row", function()
    local delegated = call("delegate", "completed", "Delegate", "agent")
    delegated.data = { agent = { session = "child-1" } }
    local ack = call("ack", "completed", "Checking now.", "message")
    local first = {
      uuid = "turn-human", prompt = prompt, items = { delegated, ack }, status = "done", duration_ms = 5000,
    }
    local mid = update("naive.results", { tool }, 3000, { source_turn = "turn-human", uuid = "turn-2" })
    local last = update("naive.results", { command, message }, 4000, { source_turn = "turn-human", uuid = "turn-3" })
    assert(views.summary.join(first, mid))
    assert(views.summary.join(mid, last))
    local blocks = summarize { first, mid, last }
    t.eq(3, #blocks)
    t.eq(ui.item(prompt), blocks[1])
    t.eq("worked", blocks[2].key)
    t.eq("Worked for 12s · 2 agent updates · 2 tool calls · 1 delegation", text(blocks[2]))
    t.eq({
      ui.item(delegated), ui.item(ack), ui.item(mid.prompt), ui.item(tool), ui.item(last.prompt), ui.item(command),
    }, blocks[2].children)
    t.eq(ui.item(message), blocks[3])
  end)

  t.it("falls back to delegated agent session matching for older turns without source_turn", function()
    local delegated = call("delegate", "completed", "Delegate", "agent")
    delegated.data = { agent = { session = "child-1" } }
    local ack = call("ack", "completed", "Checking now.", "message")
    local human = { prompt = prompt, items = { delegated, ack }, status = "done" }
    local report = update("naive.results", { message }, nil, { session = "child-1" })
    report.prompt.data.origin.continues = nil
    assert(views.summary.join(human, report))
    local unrelated = update("naive.results", { message }, nil, { session = "child-2" })
    assert(not views.summary.join(human, unrelated))
  end)

  t.it("preserves an unrelated human reply when a late continuation arrives", function()
    local port = { uuid = "turn-port", prompt = prompt, items = { message }, status = "done" }
    local late = update("naive.results", { command, message }, 4000, { source_turn = "turn-earlier" })
    assert(not views.summary.join(port, late))
    local second_late = update("naive.results", { tool, message }, 2000, { source_turn = "turn-earlier" })
    assert(views.summary.join(late, second_late))
    local blocks = summarize { late, second_late }
    t.eq(2, #blocks)
    t.eq("Worked for 6s · 2 agent updates · 2 tool calls", text(blocks[1]))
    t.eq(ui.item(message), blocks[2])
  end)

  t.it("joins a completed worktree move and custom plugin continuations by source_turn", function()
    local move_tool = call("move", "completed", "Move", "tool")
    move_tool.data = { tool = "mcp__naive__move_to_worktree" }
    local human = { uuid = "turn-1", prompt = prompt, items = { move_tool, message }, status = "done", duration_ms = 2000 }
    local moved = {
      uuid = "turn-2",
      prompt = {
        id = "", kind = "prompt", status = "completed",
        data = { origin = { kind = "naive.move", continues = true, source_turn = "turn-1", data = { cwd = "/wt" } } },
      },
      items = { call("e", "completed", "Edit", "edit"), message },
      status = "done",
      duration_ms = 3000,
    }
    assert(views.summary.join(human, moved))
    local blocks = summarize { human, moved }
    t.eq(3, #blocks)
    t.eq("Worked for 5s · 1 tool call · 1 edit", text(blocks[2]))

    moved.prompt.data.origin.continues = nil
    moved.prompt.data.origin.data.failed = "no commit"
    assert(not views.summary.join(human, moved))

    local custom = {
      uuid = "turn-3",
      prompt = {
        id = "", kind = "prompt", status = "completed",
        data = { origin = { kind = "ci.result", continues = true, source_turn = "turn-1" } },
      },
      items = { command, message },
      status = "done",
    }
    assert(views.summary.join(human, custom))
  end)

  t.it("counts automatic turns once and only adds known durations", function()
    local agent = call("delegate", "completed", "Delegate", "agent")
    local first = update("naive.messages", { command, message }, 61000)
    local last = update("naive.results", { tool, agent, message }, 4000)
    assert(views.summary.join(first, last))
    local function label(width)
      return text(summarize({ first, last }, { width = width })[1])
    end
    t.eq("Worked for 1m 5s · 2 agent updates · 2 tool calls · 1 delegation", label(88))
    t.eq("Worked for 1m 5s", label(32))
    last.duration_ms = nil
    t.eq("Worked · 2 agent updates · 2 tool calls · 1 delegation", label(80))
  end)

  t.it("sums errors across agent updates without splitting the group", function()
    local first = update("naive.messages", { failed, message })
    local edit = call("patch", "failed", "Edit", "edit")
    local last = update("naive.results", { edit, command, message })
    assert(views.summary.join(first, last))
    t.eq("Worked · 1 agent update · 1 tool call · 1 error", text(summarize(first)[1]))
    t.eq("Worked · 2 agent updates · 2 tool calls · 1 edit · 2 errors", text(summarize({ first, last })[1]))
  end)

  t.it("folds finished MCP requests and subsequent work in ordinary turns and agent updates", function()
    for _, name in ipairs { "naive_request_decision", "mcp__naive__request_review", "propose_plan", "AskUserQuestion" } do
      local request = call("choose", "completed", "Choose", "tool")
      request.data = { tool = name }
      local items = { command, request, tool, message }
      local turn = update("naive.results", items)
      local blocks = summarize(turn)
      t.eq(2, #blocks)
      t.eq("Worked · 1 agent update · 3 tool calls", text(blocks[1]))
      t.eq({ ui.item(turn.prompt), ui.item(command), ui.item(request), ui.item(tool) }, blocks[1].children)
      t.eq(ui.item(message), blocks[2])
      turn.prompt = prompt
      local plain = summarize(turn)
      t.eq(3, #plain)
      t.eq("Worked · 3 tool calls", text(plain[2]))
      t.eq(ui.item(message), plain[3])
      request.status = "failed"
      t.eq("Worked · 3 tool calls · 1 error", text(summarize(turn)[2]))
    end
  end)

  t.it("uses reply timing only if a measured duration is unavailable", function()
    local reply = call("final", "completed", "Done", "message")
    reply.data = { turn_elapsed_ms = 83000 }
    local first = update("naive.messages", { command, reply })
    local last = update("naive.results", { message }, 2000)
    t.eq("Worked for ~1m 23s · 1 agent update · 1 tool call", text(summarize(first)[1]))
    t.eq("Worked for ~1m 25s · 2 agent updates · 1 tool call", text(summarize({ first, last })[1]))
    first.prompt = prompt
    t.eq("Worked for ~1m 23s · 1 tool call", text(summarize(first)[2]))
    reply.data.turn_elapsed_ms = 0
    t.eq("Worked · 1 tool call", text(summarize(first)[2]))
    reply.data.turn_elapsed_ms = 83000
    first.duration_ms = 108000
    t.eq("Worked for 1m 48s · 1 tool call", text(summarize(first)[2]))
  end)

  t.it("keeps user input, pending requests, provider changes and incomplete reports visible", function()
    local turn = update("naive.results", { message })
    local function separate()
      t.eq(ui.item(turn.prompt), summarize(turn)[1])
    end
    turn.prompt.data.previous_provider = "codex"
    separate()
    turn.prompt.data.previous_provider = nil
    local agent = turn.prompt.data.origin.data.agents[1]
    agent.status = "failed"
    separate()
    agent.status = "completed"
    turn.requests = { { kind = "approval" } }
    separate()
    turn.requests = nil
    turn.items = {}
    separate()
    turn.items = { message }
    turn.prompt.data.origin = { kind = "naive.schedule" }
    separate()
  end)
end)
