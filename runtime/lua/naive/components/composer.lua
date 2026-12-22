local conversation = require("naive.conversation")
local ui = require("naive.ui")

---@param ctx Naive.Context
---@return Naive.Node?
return function(ctx)
  local id = ctx.active
  if not id then return nil end
  local session = ctx.session
  ---@cast session Naive.ActiveSession
  -- Keep permissions visible when the input shares a row with other panes.
  ---@param width integer
  ---@return Naive.InputFooter
  local function footer(width)
    local fields = { conversation.agent(session.provider) }
    for _, option in ipairs(session.options) do fields[#fields + 1] = option.label end
    local left, right = {}, {}
    local status = session.status
    if status ~= "done" and status ~= "working" and status ~= "sending" then
      local icon = conversation.icon(session)
      local text = icon.text .. " " .. status:gsub("_", " ")
      if naive.str.width(fields[#fields]) + naive.str.width(text) + 2 > width then
        text = icon.text
      end
      left[1] = ui.span(text, icon.style)
      width = width - naive.str.width(text) - 2
    end
    local first = #fields
    width = width - naive.str.width(fields[first])
    while first > 1 do
      width = width - naive.str.width(fields[first - 1]) - 3
      if width < 0 then break end
      first = first - 1
    end
    right[1] = ui.span(fields[first], "special")
    for i = first + 1, #fields do
      right[#right + 1] = ui.span(" · " .. fields[i], "muted")
    end
    return { left = left, right = right }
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
    max_rows = math.max(1, math.min(6, ctx.height // 4)),
    ---@param text string
    on_submit = function(text)
      -- Picking up a settled session puts it back on the list.
      if session.stage == "settled" and text:find("%S") then naive.sessions.set_stage(id) end
      naive.sessions.submit(id)
    end,
  }
end
