-- ACP replays the same updates for session/load that it sends during a turn.
local diff = require("naive.backends.diff")
local images = require("naive.backends.images")
local session = require("naive.backends.session")
local M = {}

local function str(value)
  return type(value) == "string" and value:find("%S") and value or nil
end

local function text(block)
  if type(block) == "table" and block.type == "text" then return block.text end
end

local function tool(state, update)
  local id = "tool-" .. update.toolCallId
  local item = state.tools[id]
  if not item then
    item = { id = id, title = "Tool", kind = "tool", status = "running" }
    state.tools[id] = item
    if state.turn then table.insert(state.turn.items, item) end
  end
  item.title = str(update.title) or item.title
  -- The title of a call starts as the name of its tool.
  local name = item.title:match("^naive_[%w_]+$")
  if name then
    item.data = item.data or {}
    item.data.tool = name
  end
  local own = item.data and str(item.data.tool)
  if own and type(update.rawInput) == "table" and next(update.rawInput) then item.data.input = update.rawInput end
  local output = update.rawOutput
  local metadata = type(output) == "table" and output.metadata
  local child = type(metadata) == "table" and str(metadata.sessionId)
  if state.program == "opencode" and child and child:match("^ses_[%w_%-]+$") then
    item.data = item.data or {}
    item.data.agent = { id = child, title = item.title, provider = "opencode", spawn = true }
  end
  if update.kind == "execute" then item.kind = "command" end
  if item.kind == "command" then
    item.data = item.data or {}
    local input, output = update.rawInput, update.rawOutput
    if type(input) == "table" and str(input.command) then item.data.command = input.command end
    if type(output) == "table" and type(output.metadata) == "table" then
      item.data.exit_code = output.metadata.exit
    end
  end
  if update.status == "completed" or update.status == "failed" then item.status = update.status end
  if type(update.content) == "table" then
    -- ACP replaces the whole content array, even when it is empty.
    if item.data then
      item.data.thumbnail, item.data.thumbnail_index, item.data.images = nil, nil, nil
    end
    local lines = {}
    local add = images.tool()
    for index, block in ipairs(update.content) do
      if type(block) == "table" and block.type == "diff" and type(block.newText) == "string" then
        item.kind = "edit"
        local before = type(block.oldText) == "string" and block.oldText or ""
        lines[#lines + 1] = block.path .. "\n" .. diff.change(before, block.newText)
      elseif type(block) == "table" and block.type == "content" then
        local content = block.content
        if type(content) == "table" and content.type == "image" then
          item.data = item.data or {}
          add(item.data, index, content.data)
          lines[#lines + 1] = "[Image]"
        else
          lines[#lines + 1] = text(content)
        end
      end
    end
    item.text = table.concat(lines, "\n")
  end
  if own then session(item, item.data.input) end
  if state.run then state.run:item(item) end
end

function M.flush(state)
  if state.prompt_parts and state.turn then
    state.turn.prompt = table.concat(state.prompt_parts)
    state.prompt_parts = nil
  end
  local item = state.chunk
  if not item then return end
  if state.run then
    if item.kind == "thinking" then
      item.status, item.title = "completed", "Thought"
      state.run:item(item)
    else
      state.run:final(item.id, table.concat(state.parts))
    end
  else
    item.text = table.concat(state.parts)
    if item.kind == "message" then state.turn.status = "completed" end
  end
  state.chunk = nil
end

function M.update(state, update)
  local event = update.sessionUpdate
  if event == "user_message_chunk" and not state.run then
    local prompt = text(update.content)
    if not prompt then return end
    local annotations = update.content.annotations
    local audience = type(annotations) == "table" and annotations.audience
    if type(audience) == "table" and #audience == 1 and audience[1] == "assistant" then return end
    -- The instructions are a second block of the same prompt, before any reply.
    if not audience and state.prompt_parts and state.prompt_id == update.messageId
      and state.is_instructions and state.is_instructions(prompt) then
      M.flush(state)
      return
    end
    if state.turn and update.messageId and state.prompt_id == update.messageId then
      if not state.prompt_parts then state.prompt_parts = { state.turn.prompt } end
      state.prompt_parts[#state.prompt_parts + 1] = prompt
      return
    end
    M.flush(state)
    state.turn = { prompt = prompt, items = {}, status = "interrupted" }
    state.prompt_parts = { prompt }
    table.insert(state.turns, state.turn)
    state.tools, state.serial, state.prompt_id = {}, 0, update.messageId
    return
  end
  if not state.run and not state.turn then return end
  if event == "tool_call" or event == "tool_call_update" then
    M.flush(state)
    tool(state, update)
    return
  end
  if event ~= "agent_message_chunk" and event ~= "agent_thought_chunk" then return end
  local delta = text(update.content)
  if not delta or delta == "" then return end
  local kind = event == "agent_message_chunk" and "message" or "thinking"
  if not state.chunk or state.chunk.kind ~= kind or state.message_id ~= update.messageId then
    M.flush(state)
    state.serial = state.serial + 1
    state.message_id = update.messageId
    state.chunk = {
      id = kind .. "-" .. state.serial, kind = kind, status = state.run and "running" or "completed",
      title = state.run and "Thinking…" or "Thought",
    }
    if not state.run or kind == "message" then state.parts = {} end
    if not state.run then
      table.insert(state.turn.items, state.chunk)
    elseif kind == "thinking" then
      state.run:item(state.chunk)
    end
  end
  if state.run then
    state.run:delta(state.chunk.id, delta)
  end
  if not state.run or kind == "message" then
    table.insert(state.parts, delta)
  end
end

return M
