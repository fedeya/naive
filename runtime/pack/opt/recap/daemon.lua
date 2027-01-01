local M = {}
local scope

local function clean(answer)
  if not answer then
    return
  end
  local text = answer:gsub("[%s%c]+", " "):match("^%s*(.-)%s*$")
  local length = utf8.len(text)
  if not length or length == 0 then
    return
  end
  if length > 400 then
    return text:sub(1, utf8.offset(text, 400) - 1) .. "…"
  end
  return text
end

function M.is_enabled()
  return scope ~= nil and not scope.closed
end

function M.setup()
  scope = naive.scope("recap.bridge", { clear = true, role = "daemon" })
  scope:defer(naive.bridge.handle("recap.generate", function(args)
    local session = naive.sessions.list({ uuid = args.session })[1]
    local id = session and session.id
    local turns = id and naive.sessions.turns(id, { last = 12, items = 200 })
    if not turns or #turns == 0 then
      return nil, "No conversation to recap yet"
    end
    local revision = naive.sessions.revision(id)
    local answer, reason = naive.agent.ask {
      agent = args.agent,
      prompt = require("naive.recap").prompt,
      input = { chat = require("naive.conversation").excerpt(turns, 24000) },
    }
    if naive.sessions.revision(id) ~= revision then
      return { stale = true }
    end
    local text = clean(answer)
    if not text then
      return nil, reason
    end
    return { text = text }
  end))
end

return M
