-- Predictions stay outside the draft until the user accepts one.
local M = {}
local offers = {}
local group = naive.group("suggestions", { clear = true })

local function clear(event)
  offers[event.session.id] = nil
end
group:on("session.before_submit", clear)
group:on("session.backend_changed", clear)
group:on("session.background", clear)

group:on("session.signal", function(event)
  local s, data = event.session, event.data
  if data.kind ~= "prompt_suggestion" or type(data.text) ~= "string" then return end
  if s.status ~= "done" or s.has_draft or s.background > 0 or s.provider ~= s.conversation_provider then return end
  local text = data.text:match("^%s*(.-)%s*$")
  -- Ignore commands, control characters and punctuation-only replies.
  if text:sub(1, 1) == "/" or text:find("%c") or not text:find("[%w\128-\255]") or text == "…" then return end
  offers[s.id] = { text = text, updated_at = s.updated_at, provider = s.provider }
end)

---@param session Naive.Session
---@return string?, table<string, fun(text: string)>?
function M.for_draft(session)
  local id = session.id
  local offer = offers[id]
  if not offer or session.has_draft or session.status ~= "done" or session.provider ~= offer.provider
      or session.updated_at ~= offer.updated_at then return end
  return offer.text, {
    ["<Tab>"] = function(text)
      if text ~= "" or offers[id] ~= offer then return end
      offers[id] = nil
      naive.sessions.set_draft(id, offer.text, { undo = true })
    end,
    ["<Esc>"] = function()
      if offers[id] == offer then offers[id] = nil end
    end,
  }
end

return M
