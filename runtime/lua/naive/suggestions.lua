local M = {}
local scope = naive.scope("suggestions", { clear = true, role = "daemon" })
local offers = naive.bridge.shared("suggestions")
scope:defer(offers.dispose)
local tracking = {}
---@type table<table, true>
local dismissed = setmetatable({}, { __mode = "k" })

scope:on(naive.sessions.events.signal, function(event)
  local s, data = event.session, event.data
  if data.kind ~= "prompt_suggestion" or type(data.text) ~= "string" then return end
  if s.status ~= "done" or s.background > 0 or s.provider ~= s.conversation_provider then return end
  local text = data.text:match("^%s*(.-)%s*$")
  if text:sub(1, 1) == "/" or text:find("%c") or not text:find("[%w\128-\255]") or text == "…" then return end
  if tracking[s.uuid] then tracking[s.uuid]() end
  tracking[s.uuid] = scope:watch(naive.sessions.state(s), function(current, previous)
    if current.revision == previous.revision and current.background == previous.background then return end
    tracking[s.uuid]()
    tracking[s.uuid] = nil
    offers.set(s.uuid, nil)
  end)
  offers.set(s.uuid, { text = text, provider = s.provider })
end)

---@param session Naive.Session
---@return string?, table<string, fun(text: string)>?
function M.for_draft(session)
  local id = session.id
  local offer = offers.get(session.uuid, session.host)
  if not offer or dismissed[offer] or session.has_draft or session.status ~= "done" or session.provider ~= offer.provider then return end
  local accepted = false
  return offer.text, {
    ["<Tab>"] = function(text)
      if accepted or text ~= "" or offers.get(session.uuid, session.host) ~= offer then return end
      accepted = true
      naive.sessions.set_draft(id, offer.text, { undo = true })
    end,
    ["<Esc>"] = function()
      if not accepted then dismissed[offer] = true end
    end,
  }
end

return M
