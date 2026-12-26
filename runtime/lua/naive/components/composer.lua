local conversation = require("naive.conversation")
local engine = require("naive.defaults.completion")
local pickers = require("naive.pickers")
local side = require("naive.side")
local suggestions = require("naive.suggestions")
local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  local suggestion, keys = suggestions.for_draft(session)
  -- Keep permissions visible when other panes leave little room.
  ---@param width integer
  ---@return Naive.InputFooter
  local function footer(width)
    local fields = {}
    local function add(text, open)
      local span = ui.span(text, "muted")
      -- Pickers change the focused session. Elsewhere a click focuses the draft.
      if session.active then span.on_click = open end
      fields[#fields + 1] = span
    end
    add(conversation.agent_label(session), pickers.agent)
    for _, option in ipairs(session.options) do
      add(option.label or option.value, function() pickers.options(option.id) end)
    end
    local first = #fields
    width = width - naive.str.width(fields[first].text)
    local hint
    if suggestion then
      if width >= 26 then hint = "Tab accept   Esc dismiss"
      elseif width >= 12 then hint = "Tab accept" end
      if hint then width = width - #hint - 2 end
    end
    while first > 1 do
      width = width - naive.str.width(fields[first - 1].text) - 3
      if width < 0 then break end
      first = first - 1
    end
    fields[first].style = "special"
    local right = { fields[first] }
    for i = first + 1, #fields do
      right[#right + 1] = ui.span(" · ", "muted")
      right[#right + 1] = fields[i]
    end
    local left = hint and { ui.span(hint, "muted") } or nil
    return { left = left, right = right }
  end

  local suggest = engine:provider({
    session = session, sessions = ctx.sessions, cwd = session.ready and session.cwd or session.root,
  })
  local function complete(text)
    local matches, hint = suggest(text)
    return matches, hint and { ui.span(hint, "muted") }
  end

  local top = ctx.height >= 12 and 1 or 0
  local margin = ctx.height >= 9 and #session.requests == 0 and 1 or 0
  return ui.input {
    key = "composer-" .. id,
    buffer = ctx.draft,
    title = "Prompt",
    placeholder = suggestion or "Write a message…",
    insert_keys = keys,
    vim = true,
    height = margin + top + 2,
    padding = 2,
    top = top,
    margin_top = margin,
    background = "composer",
    footer = footer,
    complete = complete,
    conceal = require("naive.sources.sessions").conceal,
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
        if naive.commands.is_setting(text) then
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
