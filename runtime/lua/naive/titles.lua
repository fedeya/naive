-- Replace the title Naive takes from the first prompt with a short one from
-- the agent that accepted it. Failure leaves that title in place.
local M = {
  timeout = 45000,
  branch_wait = 10000,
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

local function first_message(id)
  local turns = naive.sessions.turns(id, { through = 1, items = 0 })
  local prompt = turns and turns[1] and turns[1].prompt
  if prompt then return prompt:sub(1, (utf8.offset(prompt, M.prompt_chars + 1) or 0) - 1) end
end

local branch_prompt = [[Suggest a Git branch name in English. Translate the task into English even when the title or message is in another language. Use lowercase kebab-case, up to 48 ASCII characters, without a prefix. Omit private details and secrets. Use an empty string if unclear.]]
local branch_only = [[{"type":"object","properties":{"branch":{"type":"string"}},"required":["branch"],"additionalProperties":false}]]

local function ask(agent, project, message, branch)
  local instruction, schema = M.prompt, M.schema
  if branch then
    instruction = instruction .. " " .. branch_prompt
    schema = M.branch_schema
  end
  return naive.agent.ask {
    agent = agent, prompt = instruction, schema = schema, timeout = M.timeout,
    input = { project = project, first_message = message },
  }
end

local pending = {}

---Start alongside the fetch. Reuse the same request on retry and on acceptance.
---@param session Naive.Session
function M.prepare(session)
  local agent = session.provider
  if naive.g.titles == false or not naive.agent.providers[agent] then return end
  local title = session.title
  local message = not title and first_message(session.id)
  if not title and not message then return end
  -- Only a new conversation needs the answer again when the agent accepts it.
  local request = not title and pending[session.id]
  if not request or request.agent ~= agent or request.message ~= message then
    request = { agent = agent, message = message }
    if not title then pending[session.id] = request end
    request.task = naive.task.spawn(function()
      local answer
      if title then
        answer = naive.agent.ask {
          agent = agent, prompt = branch_prompt, schema = branch_only, timeout = M.timeout,
          input = { title = title },
        }
      else
        answer = ask(agent, session.project, message, true)
      end
      request.ready = true
      return answer
    end)
  end
  return function(report)
    if not request.ready then report("Naming worktree") end
    -- Only stop waiting for the branch. A late title can still update the sidebar.
    local answer = naive.task.race({
      function() return request.task:join() end,
      function() naive.sleep(M.branch_wait) end,
    })
    return answer and answer.branch
  end
end

---@param session Naive.Session Snapshot when its agent accepted the first prompt.
function M.suggest(session)
  local request = pending[session.id]
  pending[session.id] = nil
  local agent, seed, native = session.conversation_provider, session.title, session.native_id
  if not seed or not naive.agent.providers[agent] then return end
  local message = first_message(session.id)
  if not message then return end
  local answer
  if request and request.agent == agent and request.message == message then
    answer = request.task:join()
  else
    answer = ask(agent, session.project, message, false)
  end
  local title = answer and M.clean(answer.title)
  local now = title and title ~= seed and find(session.id)
  -- A late answer must never replace a rename or follow a switch to another agent.
  if now and now.title == seed and now.native_id == native and now.conversation_provider == agent then
    naive.sessions.set_title(session.id, title)
  end
end

naive.group("titles", { clear = true, role = "daemon" }):on("session.start", function(event)
  if naive.g.titles ~= false and event.untitled then
    M.suggest(event.session)
  else
    pending[event.session.id] = nil
  end
end, { desc = "Ask the agent for a short title" })

return M
