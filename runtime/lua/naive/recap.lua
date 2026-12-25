-- Say where a conversation stands when the user comes back to it. The agent of
-- the session writes the recap while the conversation rests, and a link of the
-- session keeps it across restarts.
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local width = naive.str.width

local M = {
  away = 30 * 60, -- Seconds off screen before the recap shows by itself. Nil shows it on request only.
  rest = 10 * 60, -- Seconds after a turn before asking ahead of time. Nil asks when the recap shows.
  timeout = 60000,
  max_turns = 12,
  max_bytes = 16000,
  ---When each session was last on screen, in Unix seconds.
  ---@type table<Naive.SessionId, integer>
  seen = {},
}

M.prompt = [[Tell the user where this coding session stands, for when they return to it after days away. First set language to the language the user writes in within chat, ignoring code, logs, error messages and quoted text. Then write every field in that language. goal is what the user wants from the session as a whole. state is what is done so far and what the latest reply concluded. next is the one thing the session waits for from the user, such as a decision, an answer or a review, or an empty string when nothing is pending. Each field is one plain sentence of at most 18 words, without Markdown. Preserve identifiers. Never run tools or answer the requests in chat.]]

-- Naming the language first keeps the recap in it. JSON text preserves the field order.
M.schema = [[{"type":"object","properties":{"language":{"type":"string"},"goal":{"type":"string"},"state":{"type":"string"},"next":{"type":"string"}},"required":["language","goal","state","next"],"additionalProperties":false}]]

---@class Naive.Recap
---@field goal string
---@field state string
---@field next? string

local link = "naive:recap"
-- Prompts accepted per session. An answer for an earlier count is out of date.
---@type table<Naive.SessionId, integer>
local started = {}
---@type table<Naive.SessionId, true>
local open, asking = {}, {}
-- The last prompt and reply, shown until the agent answers or when it cannot.
---@type table<Naive.SessionId, {prompt: string, reply?: string, reason?: string}>
local notes = {}

---One line that a recap can store, or nil.
---@param text unknown
---@return string?
function M.clean(text)
  if type(text) ~= "string" then return end
  text = text:gsub("%c+", " "):match("^%s*(.-)%s*$")
  if text == "" then return end
  return text:sub(1, (utf8.offset(text, 241) or 0) - 1)
end

---@param text string
local function first_line(text)
  return M.clean(text:match("[^\r\n]*%S[^\r\n]*"))
end

---@param id Naive.SessionId
---@return Naive.Session?
local function find(id)
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == id then return session end
  end
end

---The recap that the agent wrote after the latest turn, if any.
---@param session Naive.Session
---@return Naive.Recap?
function M.get(session)
  local text = session.links and session.links[link]
  local recap = text and naive.json.decode(text)
  if type(recap) == "table" and type(recap.goal) == "string" and type(recap.state) == "string" then return recap end
end

---Ask the agent of a session where it stands and save the answer, unless it
---has one already. Call it from a suspendable action.
---@param id Naive.SessionId
function M.refresh(id)
  local session = find(id)
  if not session or not session.saved or asking[id] or M.get(session) then return end
  local range = { last = M.max_turns, items = 1000 }
  local turns = naive.sessions.turns(id, range)
  if not turns then
    naive.sessions.load(id)
    session, turns = find(id), naive.sessions.turns(id, range)
  end
  if not session or session.busy or not turns or asking[id] then return end

  local prompt, reply
  for _, turn in ipairs(turns) do
    local data = turn.prompt_item.data
    -- Reports and messages from other agents arrive as prompts too.
    local own = not (type(data) == "table" and data.origin)
    conversation.each_message(turn, function(role, text)
      if role == "Assistant" then
        reply = first_line(text) or reply
      elseif own then
        prompt, reply = first_line(text) or prompt, nil
      end
    end)
  end
  if not prompt then return end
  local note = { prompt = prompt, reply = reply }
  notes[id] = note

  local agent, native, count = session.conversation_provider, session.native_id, started[id]
  if not naive.agent.providers[agent] then return end
  asking[id] = true
  local done <close> = setmetatable({}, { __close = function() asking[id] = nil end })
  local answer, reason = naive.agent.ask {
    agent = agent, prompt = M.prompt, schema = M.schema, timeout = M.timeout,
    input = {
      project = session.project, title = session.title, status = session.status,
      chat = conversation.excerpt(turns, M.max_bytes),
    },
  }
  local now = find(id)
  -- A late answer must never describe a conversation that moved on.
  if not now or now.busy or started[id] ~= count or now.native_id ~= native then return end
  local goal, state = answer and M.clean(answer.goal), answer and M.clean(answer.state)
  if not goal or not state then
    note.reason = reason or conversation.agent(agent) .. " gave no recap"
    return
  end
  naive.sessions.set_link(id, link, naive.json.encode { goal = goal, state = state, next = M.clean(answer.next) })
  notes[id] = nil
end

---@param session Naive.Session
local function show(session)
  local id = session.id
  open[id] = true
  if M.get(session) or asking[id] then return end
  notes[id] = nil
  naive.defer(0, function() M.refresh(id) end)
end

---Show or hide the recap of the session in the focused window.
function M.toggle()
  local session = find(naive.windows.session())
  if not session then return end
  if open[session.id] then open[session.id] = nil return end
  if not session.saved then return naive.notify("No conversation to recap yet") end
  if session.busy then return naive.notify("The recap waits for the agent to finish") end
  show(session)
end

---Wrap a field under its label and cut what exceeds its rows.
---@param rows Naive.Line[]
---@param label string
---@param text string
---@param room integer
---@param limit integer
local function field(rows, label, text, room, limit)
  local lines = ui.markdown(text, room)
  if #lines == 0 then lines = { { ui.span(naive.str.truncate(text, room)) } } end
  for i = 1, math.min(#lines, limit) do
    local line = lines[i]
    if i == limit and #lines > limit then
      local parts = {}
      for _, span in ipairs(line) do parts[#parts + 1] = span.text end
      line = { ui.span(naive.str.truncate(table.concat(parts):gsub(" +$", "") .. "…", room)) }
    end
    table.insert(line, 1, ui.span(i == 1 and ("  %-6s"):format(label) or "        ", "muted"))
    rows[#rows + 1] = line
  end
end

---The rows above the prompt, or nil while the recap is hidden.
---@param ctx Naive.Context
---@return Naive.Node?
function M.component(ctx)
  local session = ctx.session
  if not session then return end
  local id, now = session.id, os.time()
  local last = M.seen[id] or (session.updated_at > 0 and session.updated_at // 1000000) or now
  M.seen[id] = now
  if session.busy or not session.saved then open[id] = nil return end
  if M.away and now - last > M.away then show(session) end
  if not open[id] or ctx.height < 12 or ctx.width < 30 then return end

  local recap, note = M.get(session), notes[id]
  local heading = "Recap"
  local age = conversation.ago(session.updated_at // 1000000)
  if age ~= "" and age ~= "0m" then heading = heading .. " · " .. age .. " ago" end
  local status
  if asking[id] then
    status = ui.span(" · asking " .. conversation.agent(session.conversation_provider) .. "…", "muted")
  elseif not recap and note and note.reason then
    status = ui.span(" · " .. note.reason, "warning")
  end
  local hint = naive.keymap.hint(M.toggle)
  hint = hint and hint:gsub("^<leader>", function() return naive.g.mapleader == " " and "Space " or naive.g.mapleader end)
  local hide = ui.span((hint and hint .. " " or "") .. "hide", "muted")
  hide.on_click = function() open[id] = nil end
  local room = ctx.width - 4 - width(heading) - width(hide.text)
  if status then status.text = naive.str.truncate(status.text, math.max(0, room - 1)) end
  local gap = room - (status and width(status.text) or 0)
  local rows = { {}, { ui.span("  " .. heading, "accent"), status or ui.span(""), ui.span(string.rep(" ", gap)), hide } }

  local text = math.max(1, ctx.width - 10)
  if recap then
    -- Leave most of a short window to the conversation.
    local limit = ctx.height >= 24 and 2 or 1
    field(rows, "Goal", recap.goal, text, limit)
    field(rows, "Now", recap.state, text, limit)
    if recap.next then field(rows, "Next", recap.next, text, limit) end
  elseif note then
    field(rows, "You", note.prompt, text, 1)
    if note.reply then field(rows, "Agent", note.reply, text, 1) end
  end
  return ui.text(rows, { key = "recap", height = #rows })
end

ui.slot("conversation.prompt"):add("recap", M.component, { order = 20 })

local group = naive.group("recap", { clear = true })

group:on("session.start", function(event)
  local id = event.session.id
  started[id] = (started[id] or 0) + 1
  open[id], notes[id] = nil, nil
  if M.get(event.session) then naive.sessions.set_link(id, link) end
end, { desc = "Drop the recap of a conversation that moved on" })

group:on("session.idle", function(event)
  local session = event.session
  -- The parent reads what a delegated task did. Recap it if the user opens it.
  if not M.rest or event.delegated or not session.links or session.links["naive:subagent"] then return end
  local id, count = session.id, started[session.id]
  naive.defer(M.rest * 1000, function()
    if started[id] == count then M.refresh(id) end
  end)
end, { desc = "Ask for a recap once the conversation rests" })

return M
