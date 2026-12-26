-- Predictions stay outside the draft until the user accepts one. The agent
-- sends them to the daemon, and each client can dismiss its own.
local M = {}
local offers = naive.bridge.shared("suggestions", function() naive.ui.redraw() end)
---@type table<table, true>
local dismissed = setmetatable({}, { __mode = "k" })
local group = naive.group("suggestions", { clear = true, role = "daemon" })

local function clear(event)
  if offers.get(event.session.uuid) then offers.set(event.session.uuid, nil) end
end
group:on("session.before_submit", clear)
group:on("session.start", clear)
group:on("session.backend_changed", clear)
group:on("session.background", clear)

group:on("session.signal", function(event)
  local s, data = event.session, event.data
  if data.kind ~= "prompt_suggestion" or type(data.text) ~= "string" then return end
  if s.status ~= "done" or s.background > 0 or s.provider ~= s.conversation_provider then return end
  local text = data.text:match("^%s*(.-)%s*$")
  -- Ignore commands, control characters and punctuation-only replies.
  if text:sub(1, 1) == "/" or text:find("%c") or not text:find("[%w\128-\255]") or text == "…" then return end
  offers.set(s.uuid, { text = text, provider = s.provider })
end)

---@param session Naive.Session
---@return string?, table<string, fun(text: string)>?
function M.for_draft(session)
  local id = session.id
  local offer = offers.get(session.uuid)
  if not offer or dismissed[offer] or session.has_draft or session.status ~= "done" or session.provider ~= offer.provider then return end
  -- Consume the binding, keeping the prediction for the next empty draft.
  local accepted = false
  return offer.text, {
    ["<Tab>"] = function(text)
      if accepted or text ~= "" or offers.get(session.uuid) ~= offer then return end
      accepted = true
      naive.sessions.set_draft(id, offer.text, { undo = true })
    end,
    ["<Esc>"] = function()
      if not accepted then dismissed[offer] = true end
    end,
  }
end

return M
