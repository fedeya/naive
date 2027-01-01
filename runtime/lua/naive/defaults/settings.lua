local draft_options = require("naive.options")

local M = {}

---@type Naive.TranscriptProjection?
local custom

local function verbosity()
  local transcript = naive.transcript
  local views = transcript.views
  local choices = {
    { id = "full", label = "Show every transcript item", render = views.full },
    { id = "compact", label = "Group tool calls between messages", render = views.compact },
    { id = "summary", label = "Fold work, intermediate messages and agent updates", render = views.summary },
    { id = "minimal", label = "Hide completed activity between messages", render = views.minimal },
  }
  local current = "custom"
  for _, choice in ipairs(choices) do
    if choice.render == transcript.render then
      current = choice.id
    end
  end
  if current == "custom" then
    custom = transcript.render
  end
  if custom then
    choices[#choices + 1] = { id = "custom", label = "Restore your transcript view", render = custom }
  end
  return current, choices
end

---@param name "set"|"setlocal"|"setglobal"
---@return Naive.CommandComplete
local function completer(name)
  return function(args, ctx)
    ---@type Naive.Completion[]
    local items = {}
    local filter_query = ""
    local function offer(prefix, item)
      filter_query = prefix
      items[#items + 1] = item
    end

    local options = ctx and ctx.options
    local draft = ctx and ctx.draft
    if not options then
      local id = naive.windows.session()
      if id > 0 then
        draft = id
      end
    end
    local session = options ~= nil or naive.projects.current() ~= nil
    options = options or (session and naive.sessions.options() or {})

    local key, value = args:match("^([^%s=]+)%s*=%s*(.*)$")
    if not key then
      key, value = args:match("^(%S+)%s+(.*)$")
    end
    if name == "setlocal" and args:sub(-1) == "<" then
      key, value = args:sub(1, -2), "inherit"
    end
    local full = name .. " " .. args
    local function setting(id, current, choices, apply)
      local assignment = name .. " " .. id .. "="
      if not key then
        offer(args, { text = assignment, label = id, detail = current })
      elseif key == id then
        for _, choice in ipairs(choices) do
          offer(value, {
            text = args == id .. "<" and full or assignment .. choice.id,
            label = choice.id,
            detail = choice.label ~= choice.id and choice.label or choice.detail,
            current = choice.id == current,
            run = function()
              apply(choice)
            end,
          })
        end
        return true
      end
    end

    if name ~= "set" then
      local reason = draft_options.settings(name, draft, setting)
      return naive.commands.filter(items, filter_query), reason or "Unknown draft option"
    end

    for _, option in ipairs(options) do
      local id = option.id
      if id == "verbosity" or id == "conceallevel" or id == "concealcursor" then
        id = "agent." .. id
      end
      if
        setting(id, option.value, option.choices, function(choice)
          naive.sessions.set_option(option.id, choice.id)
        end)
      then
        return naive.commands.filter(items, value), "No matching value for " .. id
      end
    end

    local current, choices = verbosity()
    if
      setting("verbosity", current, choices, function(choice)
        naive.transcript.render = choice.render
      end)
    then
      return naive.commands.filter(items, value), "No matching value for verbosity"
    end
    local reason = draft_options.settings(name, draft, setting)
    if reason then
      return naive.commands.filter(items, filter_query), reason
    end
    if not session then
      return naive.commands.filter(items, filter_query), "Open a session first"
    end
    if #options == 0 then
      return naive.commands.filter(items, filter_query), "The agent has not listed its options yet"
    end
    return naive.commands.filter(items, filter_query), "Unknown session option"
  end
end

---@param name "set"|"setlocal"|"setglobal"
---@param complete Naive.CommandComplete
local function runner(name, complete)
  return function(tail)
    assert(tail and tail ~= "", "Missing option for :" .. name)
    local items, reason = complete(tail, { cache = {}, refresh = function() end })
    local _, value = tail:match("^([^%s=]+)%s*=%s*(.*)$")
    if not value then
      _, value = tail:match("^(%S+)%s+(.*)$")
    end
    if name == "setlocal" and tail:sub(-1) == "<" then
      value = "inherit"
    end
    local full = name .. " " .. tail
    for _, item in ipairs(items) do
      if item.run and (item.text == full or (value and item.label == value)) then
        return item.run()
      end
    end
    error(reason or ("Invalid setting: " .. full))
  end
end

---@param add fun(name: string, run: function, opts?: string|table)
function M.register(add)
  for _, spec in ipairs {
    { name = "set", desc = "Change an option" },
    { name = "setlocal", desc = "Change an option for this draft" },
    { name = "setglobal", desc = "Change a default for drafts" },
  } do
    local complete = completer(spec.name)
    add(spec.name, runner(spec.name, complete), { desc = spec.desc, args = true, complete = complete })
  end
end

return M
