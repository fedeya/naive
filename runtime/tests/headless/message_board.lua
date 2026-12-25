-- Runs with examples/message_board.lua as its configuration.
local app = naive.headless.new({ width = 140, height = 30 })
local function shows(text) assert(app:screen():find(text, 1, true), text .. "\n" .. app:screen()) end
local function hides(text) assert(not app:screen():find(text, 1, true), text .. "\n" .. app:screen()) end
local function feed(keys) app:feed(keys) app:wait(20) end
local function write(text) feed("i") app:type(text) feed("<CR>") end
local function pick(id) app:lua("naive.ui.set_cursor('threads', " .. id .. ")") app:wait(20) end
local function open(path)
  app:open(path)
  app:wait(20)
  feed("<Esc><leader>b")
end
local function agent(thread)
  return tonumber((app:lua(([[
    for _, s in ipairs(naive.sessions.list()) do if s.links["board:thread"] == "%d" then return s.id end end
  ]]):format(thread))))
end
local function call(session, name, args)
  return app:lua(([[
    local caller
    for _, s in ipairs(naive.sessions.list()) do if s.id == %d then caller = s end end
    local ok, result = pcall(naive.tools.call, caller, nil, %q, naive.json.decode(%q))
    print(ok, type(result) == "table" and naive.json.encode(result) or result)
  ]]):format(session, name, naive.json.encode(args)))
end

-- Each project has a channel. Only the first sentence becomes the title.
open("/work/web")
write("Replace the logo")
open("/work/api")
write("Add rate limits. Return 429 with a Retry-After header.")
write("? Which cache do we use")
shows("#web")
shows("Add rate limits ")
shows("question")
hides("Return 429")
hides("Replace the logo")

-- An agent starts behind the board and gets the whole message.
pick(2)
feed("a")
shows("Codex 1")
local first = agent(2)
assert(app:lua(("=naive.sessions.turns(%d)[1].prompt"):format(first)):find("Return 429 with", 1, true))
feed("a")
assert(agent(2) == first and app:lua("=#naive.sessions.list()") == "2")

-- Its question reaches the thread, and the answer starts its next turn.
app:notify("reply", { session = first, text = "Per user or per token?" })
app:wait(20)
shows("Codex 1 waits for you")
feed("<CR>")
shows("Per user or per token?")
write("Per user")
assert(app:lua(("=naive.sessions.turns(%d)[2].prompt"):format(first)):find("Per user", 1, true))

-- Agents share the channel of their project and hold one thread at a time.
assert(call(first, "board_read", {}):find("Which cache", 1, true))
assert(call(first, "board_read", { thread = 1 }):find("Unknown thread", 1, true))
assert(call(first, "board_claim", { thread = 3 }):find("Finish your current thread", 1, true))
assert(call(first, "board_post", { text = "Document the 429" }):find("^true"))
assert(call(first, "board_finish", { result = "Added **limits**" }):find("^true"))
app:notify("reply", { session = first, text = "All done" })
app:wait(20)
shows("Added limits")
hides("All done")

-- A channel on auto takes your tasks, but not what an agent proposed.
feed("h")
write("One more")
feed("A")
app:wait(50)
assert(agent(3) and agent(5) and not agent(4))
shows("proposed")

-- Opening an agent leaves the board, which returns to its thread.
pick(5)
feed("o")
assert(app:inspect().session == agent(5))
hides("New task in")
feed("<Esc><leader>b")
shows("Reply to #5")

-- A deleted session releases its thread. It cannot be deleted while it works.
app:notify("reply", { session = agent(5), text = "Which one?" })
app:wait(20)
shows("waits for you")
app:lua(("naive.sessions.delete(%d)"):format(agent(5)))
app:wait(50)
assert(call(first, "board_read", {}):find('"state":"open","thread":5', 1, true))
feed("<Esc><leader>b")
feed("h")

app:resize(60, 20)
shows("One more")
hides("Channels")

-- The board survives a restart.
local again = naive.headless.new({ width = 140, height = 30 })
again:open("/work/api")
again:wait(20)
again:feed("<Esc><leader>b")
assert(again:screen():find("Document the 429", 1, true), again:screen())
-- The keyboard starts on the threads.
again:wait(20)
again:feed("<CR>")
again:wait(20)
assert(again:screen():find("Reply to #", 1, true), again:screen())
