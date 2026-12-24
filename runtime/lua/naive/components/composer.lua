local conversation = require("naive.conversation")
local references = require("naive.references")
local side = require("naive.side")
local ui = require("naive.ui")

---@param ctx Naive.Context
---@param status? Naive.Node
---@return Naive.Node?
return function(ctx, status)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  local hint
  -- Keep permissions visible when other panes leave little room.
  ---@param width integer
  ---@return Naive.InputFooter
  local function footer(width)
    local compact = status and status.shows_agent
    local fields = compact and {} or { conversation.agent_label(session) }
    for _, option in ipairs(session.options) do
      if not compact or (option.id ~= "model" and option.id ~= "reasoning") then
        fields[#fields + 1] = option.label or option.value
      end
    end
    local left = hint and { ui.span(hint, "muted") } or nil
    if #fields == 0 then return { left = left } end
    local first = #fields
    width = width - naive.str.width(fields[first])
    while first > 1 do
      width = width - naive.str.width(fields[first - 1]) - 3
      if width < 0 then break end
      first = first - 1
    end
    local right = { ui.span(fields[first], "special") }
    for i = first + 1, #fields do
      right[#right + 1] = ui.span(" · " .. fields[i], "muted")
    end
    return { left = left, right = right }
  end

  ---@param text string
  ---@return Naive.Completion[]?
  local function complete(text)
    local matches
    matches, hint = references.complete(text, session)
    if matches then return matches end
    local prefix = text:match("^@(%S*)$")
    if prefix then
      local agents = {}
      for _, name in ipairs(naive.backends.list()) do
        if name:sub(1, #prefix) == prefix then
          local label = "@" .. name
          agents[#agents + 1] = {
            text = label .. " ", label = label, detail = "Background task · same checkout",
          }
        end
      end
      return agents
    end
    local agent = side.mention(text)
    if agent then hint = "@" .. agent .. " · background task" end
    if text:sub(1, 1) ~= "/" then return end
    local items = naive.commands.complete(text:sub(2), session.options, true)
    local naming = not text:find("%s")
    local side_index
    for i, item in ipairs(items) do
      if item.text == "side" then
        side_index = i
        item.text = "side "
        item.detail = "Open a side chat with an optional question"
        item.run = nil
      end
      item.text = "/" .. item.text
      if naming then item.label = "/" .. item.label end
    end
    if side_index and items[1].text ~= text then
      local entry = table.remove(items, side_index)
      table.insert(items, 1, entry)
    end
    return items
  end

  local top = ctx.height >= 12 and 1 or 0
  local margin = ctx.height >= 9 and #session.requests == 0 and 1 or 0
  return ui.input {
    key = "composer",
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = "Write a message…",
    vim = true,
    height = margin + top + 2,
    padding = 2,
    top = top,
    margin_top = margin,
    background = "composer",
    footer = footer,
    complete = complete,
    max_rows = math.max(1, math.min(6, ctx.height // 4)),
    ---@param text string
    on_submit = function(text)
      if side.submit(id, text) then return end
      if text:sub(1, 1) == "/" then
        local items, reason = naive.commands.complete(text:sub(2), nil, true)
        local first = items[1]
        if first and first.run and "/" .. first.text == text then
          first.run()
          return "consume"
        end
        if text == "/set" or text:match("^/set%s") then
          if first then naive.sessions.set_draft(id, "/" .. first.text, { undo = true })
          else naive.notify(reason or "Unknown session option") end
          return
        end
      end
      if session.queued and text:find("%S") then
        naive.notify("Message already queued · draft preserved")
        return
      end
      -- Picking up a settled session puts it back on the list.
      if session.stage == "settled" and text:find("%S") then naive.sessions.set_stage(id) end
      naive.sessions.submit(id)
    end,
  }
end
