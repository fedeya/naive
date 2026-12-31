local t = require("test")
require("naive.moves.opencode")
require("naive.moves.claude")

local link = "naive:opencode:move"
local claude_link = "naive:claude:handoff"

local function fixture(provider, opts)
  opts = opts or {}
  local session = {
    id = 1,
    provider = provider,
    conversation_provider = opts.conversation_provider or provider,
    native_id = opts.native_id ~= false and (opts.native_id or "ses_1") or nil,
    previous_conversations = opts.previous_conversations,
    status = opts.status,
    unseen_turns = opts.unseen_turns,
    cwd = opts.cwd or "/trees/one",
    root = opts.root or "/work",
    links = {},
  }
  naive.sessions.list = function() return { session } end
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.sessions.turns = function()
    return {
      {
        index = 1, uuid = "t1", accepted = true, prompt = "Look at the bug",
        items = { { kind = "message", text = "Found the root cause" } },
      },
    }
  end
  naive.defer = function(_, fn) fn() end
  local commands, result = {}, { code = 0, stdout = "", stderr = "" }
  naive.system = function(command) commands[#commands + 1] = command return result end
  return session, commands, result
end

t.it("moves the OpenCode session once, before the next prompt", function()
  local session, commands = fixture("opencode")
  naive.sessions.events.moved:emit({ session = session, from = "/work", from_root = "/work", followed = false })
  t.eq("pending", session.links[link])
  t.eq(0, #commands)
  naive.sessions.before_submit:run({ session = session, text = "go on" })
  t.eq("opencode api POST /api/session/ses_1/move --data {\"directory\":\"/trees/one\"} --standalone",
    table.concat(commands[1], " "))
  t.eq(nil, session.links[link])
  naive.sessions.before_submit:run({ session = session, text = "again" })
  t.eq(1, #commands)
end)

t.it("does not send a prompt to the old directory", function()
  local session, commands, result = fixture("opencode")
  session.links[link] = "pending"
  result.code, result.stderr = 1, "No such folder\nmore"
  local ok, reason = pcall(naive.sessions.before_submit.run, naive.sessions.before_submit, { session = session, text = "go on" })
  t.eq(false, ok)
  assert(tostring(reason):find("could not move to /trees/one · No such folder", 1, true), reason)
  t.eq("pending", session.links[link])
  t.eq(1, #commands)
end)

t.it("leaves other agents and followed moves alone", function()
  local session = fixture("codex")
  naive.sessions.events.moved:emit({ session = session, from = "/work", from_root = "/work", followed = false })
  t.eq(nil, session.links[link])
  local other = fixture("opencode")
  other.links[link] = "pending"
  naive.sessions.events.moved:emit({ session = other, from = "/work", from_root = "/work", followed = true })
  t.eq(nil, other.links[link])
end)

t.it("hands off a Claude session to a fresh thread when its project changes", function()
  local session = fixture("claude", { cwd = "/pro/app", root = "/pro/app", native_id = "c1" })
  naive.sessions.events.moved:emit({
    session = session, from = "/data/.naive-scratch-12345678", from_root = "/data/.naive-scratch-12345678", followed = false,
  })
  t.eq("c1", session.links[claude_link])

  local event = naive.sessions.before_submit:run({ session = session, text = "continue" })
  t.eq(false, event.resume)
  assert(event.context and event.context:find("This session moved to /pro/app", 1, true), event.context)
  assert(event.context:find("Look at the bug", 1, true), event.context)
  assert(event.context:find("Found the root cause", 1, true), event.context)

  session.native_id = "c2"
  naive.sessions.events.started:emit({ session = session, turn_uuid = "t2" })
  t.eq(nil, session.links[claude_link])

  local second = naive.sessions.before_submit:run({ session = session, text = "next" })
  t.eq(nil, second.resume)
  t.eq(nil, second.context)
end)

t.it("keeps resuming a Claude session when moving within the same project", function()
  local session = fixture("claude", { cwd = "/trees/one", root = "/pro/app", native_id = "c1" })
  naive.sessions.events.moved:emit({
    session = session, from = "/pro/app", from_root = "/pro/app", followed = false,
  })
  t.eq(nil, session.links[claude_link])
  local event = naive.sessions.before_submit:run({ session = session, text = "continue" })
  t.eq(nil, event.resume)
  t.eq(nil, event.context)
end)

t.it("skips Claude handoff when no thread has started yet", function()
  local session = fixture("claude", { cwd = "/pro/app", root = "/pro/app", native_id = false })
  naive.sessions.events.moved:emit({
    session = session, from = "/data/.naive-scratch-12345678", from_root = "/data/.naive-scratch-12345678", followed = false,
  })
  t.eq(nil, session.links[claude_link])
end)

t.it("prevents resuming a stale scratch Claude thread after switching providers and back", function()
  local session = fixture("claude", {
    conversation_provider = "codex",
    previous_conversations = { { provider = "claude", native_id = "c1" } },
    cwd = "/pro/app",
    root = "/pro/app",
    native_id = "x1",
    unseen_turns = 1,
  })
  session.links[claude_link] = "c1"
  local event = naive.sessions.before_submit:run({ session = session, text = "back to claude" })
  t.eq(false, event.resume)
  assert(event.context:find("This session moved to /pro/app", 1, true), event.context)
end)

t.it("records a stale Claude thread when moving projects while another provider is active", function()
  local session = fixture("codex", {
    conversation_provider = "codex",
    previous_conversations = { { provider = "claude", native_id = "c1" } },
    cwd = "/pro/app",
    root = "/pro/app",
    native_id = "x1",
    unseen_turns = 1,
  })
  naive.sessions.events.moved:emit({
    session = session, from = "/pro/old", from_root = "/pro/old", followed = false,
  })
  t.eq("c1", session.links[claude_link])

  naive.sessions.events.moved:emit({
    session = session, from = "/pro/app", from_root = "/pro/app", followed = true,
  })
  t.eq("c1", session.links[claude_link])

  session.provider = "claude"
  local event = naive.sessions.before_submit:run({ session = session, text = "back to claude" })
  t.eq(false, event.resume)
  assert(event.context:find("This session moved to /pro/app", 1, true), event.context)
end)

t.it("tracks a project move that happens while the first Claude turn is still sending", function()
  local session = fixture("claude", {
    conversation_provider = nil, cwd = "/pro/app", root = "/pro/app", native_id = false, status = "sending",
  })
  session.conversation_provider = nil
  naive.sessions.events.moved:emit({
    session = session, from = "/data/.naive-scratch-12345678", from_root = "/data/.naive-scratch-12345678", followed = false,
  })
  t.eq("pending", session.links[claude_link])

  session.conversation_provider = "claude"
  session.native_id = "c1"
  session.status = "working"
  naive.sessions.events.started:emit({ session = session, turn_uuid = "t2" })
  t.eq("c1", session.links[claude_link])

  local event = naive.sessions.before_submit:run({ session = session, text = "second turn" })
  t.eq(false, event.resume)
  assert(event.context:find("This session moved to /pro/app", 1, true), event.context)

  session.native_id = "c2"
  naive.sessions.events.started:emit({ session = session, turn_uuid = "t3" })
  t.eq(nil, session.links[claude_link])
end)

t.it("clears a pending Claude handoff if the starting turn finishes without starting a thread", function()
  local session = fixture("claude", {
    cwd = "/pro/app", root = "/pro/app", native_id = false, status = "sending",
  })
  session.conversation_provider = nil
  naive.sessions.events.moved:emit({
    session = session, from = "/data/.naive-scratch-12345678", from_root = "/data/.naive-scratch-12345678", followed = false,
  })
  t.eq("pending", session.links[claude_link])

  session.status = "error"
  naive.sessions.events.finished:emit({ session = session, turn_uuid = "t1", outcome = "failed" })
  t.eq(nil, session.links[claude_link])
end)
