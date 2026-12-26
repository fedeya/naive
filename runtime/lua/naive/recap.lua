-- A recap for someone returning to a session. The daemon asks the agent. Each
-- client decides when to ask and shows what it got.
local M = {}

M.prompt = [[Write a one-line recap for someone returning to this coding session. Use the user's language. Say what they were trying to do, where the work stands and the next step if known. Be specific, plain text, preferably under 100 characters and never more than 400. Omit headings and greetings. Do not answer the conversation.]]

local function clean(answer)
  if not answer then return end
  local text = answer:gsub("[%s%c]+", " "):match("^%s*(.-)%s*$")
  local length = utf8.len(text)
  if not length or length == 0 then return end
  if length > 400 then return text:sub(1, utf8.offset(text, 400) - 1) .. "…" end
  return text
end

naive.on_daemon(function()
  naive.bridge.handle("recap.generate", function(args)
    local session = naive.sessions.list({ uuid = args.session })[1]
    local id = session and session.id
    local turns = id and naive.sessions.turns(id, { last = 12, items = 200 })
    if not turns or #turns == 0 then return nil, "No conversation to recap yet" end
    local revision = naive.sessions.revision(id)
    local answer, reason = naive.agent.ask {
      agent = args.agent, prompt = M.prompt,
      input = { chat = require("naive.conversation").excerpt(turns, 24000) },
    }
    -- The conversation went on, so the answer is about something old.
    if naive.sessions.revision(id) ~= revision then return { stale = true } end
    local text = clean(answer)
    if not text then return nil, reason end
    return { text = text }
  end)
end)

naive.on_client(function()
  local client = require("naive.recap.client")
  M.command, M.render = client.command, client.render
end)

return M
