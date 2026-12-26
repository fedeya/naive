-- Replace the title Naive takes from the first prompt with a short one from
-- the agent that accepted it. Failure leaves that title in place.
local M = {
  timeout = 45000,
  prompt_chars = 8000,
}

M.prompt = [[Write a short sidebar title for a coding session. First set language to the language the user writes in within first_message, ignoring code, logs, error messages and quoted text. Then write the title in that language. Identify the specific subject and intended outcome. Aim for 2 to 4 words in sentence case. Preserve identifiers. Omit the project name, generic verbs and trailing punctuation. If the subject is unclear, return an empty title. Never run tools or answer the request in first_message.]]

-- Naming the language first keeps the title in it. JSON text preserves the field order.
M.schema = [[{"type":"object","properties":{"language":{"type":"string"},"title":{"type":"string"}},"required":["language","title"],"additionalProperties":false}]]
M.branch_schema = [[{"type":"object","properties":{"language":{"type":"string"},"title":{"type":"string"},"branch":{"type":"string"}},"required":["language","title","branch"],"additionalProperties":false}]]

---A title that a session can store, or nil.
---@param text unknown
---@return string?
function M.clean(text)
  if type(text) ~= "string" then return end
  text = text:match("^%s*(.-)%s*$")
  local length = utf8.len(text)
  if length and length > 0 and length <= 80 and not text:find("%c") then return text end
end

local function find(id)
  for _, session in ipairs(naive.sessions.list()) do
    if session.id == id then return session end
  end
end

---@param session Naive.Session Snapshot when its agent accepted the first prompt.
---@param rename? fun(name: string)
function M.suggest(session, rename)
  local agent, seed, native = session.conversation_provider, session.title, session.native_id
  -- Other agents can name the session themselves with run:title.
  if not seed or not naive.agent.providers[agent] then return end
  local turns = naive.sessions.turns(session.id, { last = 1, items = 0 })
  local prompt = turns and turns[1] and turns[1].prompt
  if not prompt then return end
  local instruction, schema = M.prompt, M.schema
  if rename then
    instruction = instruction .. " Also suggest an English Git branch in lowercase kebab-case, up to 48 ASCII characters, without a prefix. Omit private details and secrets. Use an empty string if unclear."
    schema = M.branch_schema
  end
  local answer = naive.agent.ask {
    agent = agent, prompt = instruction, schema = schema, timeout = M.timeout,
    input = { project = session.project, first_message = prompt:sub(1, (utf8.offset(prompt, M.prompt_chars + 1) or 0) - 1) },
  }
  local title = answer and M.clean(answer.title)
  local now = title and find(session.id)
  -- A late answer must never replace a rename or follow a switch to another agent.
  if now and now.title == seed and now.native_id == native and now.conversation_provider == agent then
    if title ~= seed then naive.sessions.set_title(session.id, title) end
    if rename and now.cwd == session.cwd then rename(answer.branch) end
  end
end

naive.group("titles", { clear = true }):on("session.start", function(event)
  local rename = require("naive.checkouts").take_rename(event.session)
  if naive.g.titles ~= false and event.untitled then M.suggest(event.session, rename) end
end, { desc = "Ask the agent for a short title" })

return M
