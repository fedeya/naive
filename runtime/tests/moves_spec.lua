local t = require("test")
require("naive.opencode_moves")

local link = "naive:opencode:move"

local function fixture(provider)
  local session = {
    id = 1, provider = provider, conversation_provider = provider, native_id = "ses_1", cwd = "/trees/one", links = {},
  }
  naive.sessions.set_link = function(_, key, value) session.links[key] = value end
  naive.defer = function(_, fn) fn() end
  local commands, result = {}, { code = 0, stdout = "", stderr = "" }
  naive.system = function(command) commands[#commands + 1] = command return result end
  return session, commands, result
end

t.it("moves the OpenCode session once, before the next prompt", function()
  local session, commands = fixture("opencode")
  naive.sessions.events.moved:emit({ session = session, from = "/work", followed = false })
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
  naive.sessions.events.moved:emit({ session = session, from = "/work", followed = false })
  t.eq(nil, session.links[link])
  local other = fixture("opencode")
  other.links[link] = "pending"
  naive.sessions.events.moved:emit({ session = other, from = "/work", followed = true })
  t.eq(nil, other.links[link])
end)
