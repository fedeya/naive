local options = require("naive.backends.acp.options")
local suggestion_prompt = require("naive.backends.suggestions").prompt

local M = {}

---@param conv table
---@param cleanup fun(id: string)?
---@param fork_id? string
function M.clean_fork(conv, cleanup, fork_id)
  local forks = conv.forks
  if not forks then
    return
  end
  if fork_id then
    if not forks[fork_id] then
      return
    end
    forks[fork_id] = nil
    if cleanup then
      cleanup(fork_id)
    end
    return
  end
  conv.forks = nil
  if not cleanup then
    return
  end
  for id in pairs(forks) do
    cleanup(id)
  end
end

---@param conv table
---@param cleanup fun(id: string)?
---@param retire fun()
---@param fork_id? string
---@param quiet? boolean
function M.close_fork(conv, cleanup, retire, fork_id, quiet)
  if fork_id and conv.can_close and not conv.closed then
    conv.rpc:request("session/close", { sessionId = fork_id }, function()
      M.clean_fork(conv, cleanup, fork_id)
      retire()
    end)
  else
    M.clean_fork(conv, cleanup, fork_id)
    if not quiet then
      retire()
    end
  end
end

---@param conv table
---@param cleanup fun(id: string)?
---@param retire fun()
---@param quiet? boolean
function M.cancel(conv, cleanup, retire, quiet)
  local suggestion = conv.suggestion
  if not suggestion then
    return
  end
  conv.suggestion = nil
  local fork_id = suggestion.fork_id
  suggestion.fork_id = nil
  if fork_id and not conv.closed then
    if not suggestion.aborted then
      suggestion.aborted = true
      conv.rpc:notify("session/cancel", { sessionId = fork_id })
    end
    M.close_fork(conv, cleanup, retire, fork_id, quiet)
  end
end

---@param conv table
---@param run Naive.Run
---@param agent table
---@param empty table
---@param cleanup fun(id: string)?
---@param retire fun()
function M.start(conv, run, agent, empty, cleanup, retire)
  local suggestion = { run = run, parts = {}, aborted = false, deadline = os.time() + 20 }
  conv.suggestion = suggestion
  local function done(text)
    if conv.suggestion ~= suggestion then
      return
    end
    conv.suggestion = nil
    if not conv.turn and type(text) == "string" and text:find("%S") then
      suggestion.run:signal { kind = "prompt_suggestion", text = text }
    end
    local fork_id = suggestion.fork_id
    suggestion.fork_id = nil
    M.close_fork(conv, cleanup, retire, fork_id)
  end
  conv.rpc:request("session/fork", {
    cwd = conv.directory,
    sessionId = conv.id,
    mcpServers = empty,
  }, function(response, err)
    if err or conv.closed or type(response) ~= "table" or type(response.sessionId) ~= "string" then
      return done()
    end
    local fork_id = response.sessionId
    conv.forks = conv.forks or {}
    conv.forks[fork_id] = true
    if conv.suggestion ~= suggestion then
      return M.close_fork(conv, cleanup, retire, fork_id)
    end
    suggestion.fork_id = fork_id
    local function ask()
      conv.rpc:request("session/prompt", {
        sessionId = fork_id,
        prompt = { { type = "text", text = suggestion_prompt } },
      }, function(result, failure)
        if conv.suggestion ~= suggestion then
          return
        end
        if failure or suggestion.aborted or type(result) ~= "table" or result.stopReason ~= "end_turn" then
          return done()
        end
        done(table.concat(suggestion.parts))
      end)
    end
    local level = options.lowest_reasoning(response.configOptions, agent.reasoning)
    if level then
      conv.rpc:request("session/set_config_option", {
        sessionId = fork_id,
        configId = agent.reasoning,
        value = level,
      }, function()
        if not conv.closed and conv.suggestion == suggestion then
          ask()
        end
      end)
    else
      ask()
    end
  end)
end

---@param conv table
---@param params table
---@return boolean
function M.handle_update(conv, params)
  local suggestion = conv.suggestion
  if not suggestion or not suggestion.fork_id or params.sessionId ~= suggestion.fork_id then
    return false
  end
  local update = params.update
  local event = update.sessionUpdate
  if event == "agent_message_chunk" then
    local block = update.content
    if type(block) == "table" and block.type == "text" and type(block.text) == "string" then
      suggestion.parts[#suggestion.parts + 1] = block.text
    end
  elseif event == "tool_call" and not suggestion.aborted then
    suggestion.aborted = true
    conv.rpc:notify("session/cancel", { sessionId = suggestion.fork_id })
  end
  return true
end

return M
