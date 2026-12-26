---@class Naive.Commands
local M = {}
local draft_options = require("naive.options")
local settings = {
  set = "Change an option",
  setlocal = "Change an option for this draft",
  setglobal = "Change a default for drafts",
}

function M.is_setting(text)
  return settings[text:match("^/?(%S+)")] ~= nil
end

---@class Naive.Completion
---@field text string Full command line after completion, without the colon.
---@field label string
---@field detail string
---@field current? boolean
---@field run? fun() Absent when another argument is needed.

---@class Naive.CommandContext
---@field refresh fun() Recompute the current query while this command line is open.
---@field cache table Per-dialog state for the completer.

---@alias Naive.CommandComplete fun(tail: string, ctx: Naive.CommandContext): Naive.Completion[], string?
---@type {name: string, run: function, desc: string, args: boolean|"optional", prompt: boolean, complete?: Naive.CommandComplete}[]
local commands = {}

---Register a command independently of its shortcut.
---@param name string
---@param run function
---@param opts? string|{desc?: string, args?: boolean|"optional", prompt?: boolean, complete?: Naive.CommandComplete}
function M.add(name, run, opts)
  local desc = opts
  if type(opts) == "table" then desc = opts.desc end
  assert(desc == nil or type(desc) == "string", "expected a command description")
  assert(type(name) == "string" and name:match("^[%a][%w_-]*!?$"), "expected a command name")
  assert(type(run) == "function", "expected a command callback")
  assert(not settings[name], name .. " is a built-in command")
  for _, command in ipairs(commands) do
    assert(command.name ~= name, "duplicate command: " .. name)
  end
  local options = type(opts) == "table" and opts or {}
  assert(options.complete == nil or type(options.complete) == "function", "expected a command completer")
  commands[#commands + 1] = {
    name = name, run = run, desc = desc or "",
    complete = options.complete, args = options.args or false, prompt = options.prompt ~= false,
  }
end

-- A command used directly as a shortcut has no command-line arguments.
-- Passing a context as its first argument could select a different window.
function M._invoke_key(run, ctx)
  for _, command in ipairs(commands) do
    if command.run == run then run(); return end
  end
  return run(ctx)
end

---Use the first named command as a fallback label for a shortcut.
---@param run function
---@return string?
function M.description(run)
  for _, command in ipairs(commands) do
    if command.run == run and command.desc ~= "" then return command.desc end
  end
end

-- Keep a user projection reachable after switching to a bundled view.
---@type Naive.TranscriptProjection?
local custom

local function verbosity()
  local transcript = naive.transcript
  local views = transcript.views
  local choices = {
    { id = "full", label = "Show every transcript item", render = views.full },
    { id = "compact", label = "Group tool calls between messages", render = views.compact },
    { id = "minimal", label = "Hide completed activity between messages", render = views.minimal },
  }
  local current = "custom"
  for _, choice in ipairs(choices) do
    if choice.render == transcript.render then current = choice.id end
  end
  if current == "custom" then custom = transcript.render end
  if custom then
    choices[#choices + 1] = { id = "custom", label = "Restore your transcript view", render = custom }
  end
  return current, choices
end

---@param text string
---@param options? Naive.SessionOption[] Available when completing from a render callback.
---@param prompt? boolean Complete a slash command in the composer.
---@return Naive.Completion[], string? empty
---@param draft? Naive.SessionId
---@param ctx? Naive.CommandContext
function M.complete(text, options, prompt, draft, ctx)
  ---@type Naive.Completion[]
  local items = {}
  -- Prefer an exact match even when a longer name was registered first.
  ---@param prefix string
  ---@param item Naive.Completion
  local function offer(prefix, item)
    if item.label == prefix then
      table.insert(items, 1, item)
    elseif item.label:sub(1, #prefix) == prefix then
      items[#items + 1] = item
    end
  end

  local name, tail = text:match("^(%S+)%s+(.*)$")
  if not settings[name] then
    offer(text, { text = "set ", label = "set", detail = settings.set })
    for _, command in ipairs(commands) do
      if prompt and not command.prompt then goto continue end
      if command.complete and command.name == name and not prompt then
        local cache = ctx and ctx.cache or {}
        cache[name] = cache[name] or {}
        return command.complete(tail, { cache = cache[name], refresh = ctx and ctx.refresh or function() end })
      end
      if command.args and command.name == name then
        local run = command.args == "optional" and command.run or nil
        if tail ~= "" then run = function() command.run(tail) end end
        return { { text = text, label = name, detail = command.desc, run = run } }
      end
      local hint = naive.keymap.hint(command.run)
      local extend = command.args == true or command.complete and not prompt
      offer(text, {
        text = command.name .. (extend and " " or ""), label = command.name,
        run = command.args ~= true and command.run or nil,
        detail = command.desc .. (hint and "  " .. hint or ""),
      })
      ::continue::
    end
    for _, scope in ipairs({ "setlocal", "setglobal" }) do
      offer(text, { text = scope .. " ", label = scope, detail = settings[scope] })
    end
    return items, "Unknown command"
  end

  local args = tail
  if not options then
    local id = naive.windows.session()
    if id > 0 then draft = id end
  end
  local session = options ~= nil or naive.projects.current() ~= nil
  options = options or (session and naive.sessions.options() or {})

  -- Accept both set option=value and set option value.
  local key, value = args:match("^([^%s=]+)%s*=%s*(.*)$")
  if not key then key, value = args:match("^(%S+)%s+(.*)$") end
  if name == "setlocal" and args:sub(-1) == "<" then
    key, value = args:sub(1, -2), "inherit"
  end
  local function setting(id, current, choices, apply)
    local assignment = name .. " " .. id .. "="
    if not key then
      offer(args, { text = assignment, label = id, detail = current })
    elseif key == id then
      for _, choice in ipairs(choices) do
        offer(value, {
          text = args == id .. "<" and text or assignment .. choice.id, label = choice.id,
          detail = choice.label ~= choice.id and choice.label or choice.detail,
          current = choice.id == current,
          run = function() apply(choice) end,
        })
      end
      return true
    end
  end

  if name ~= "set" then
    local reason = draft_options.settings(name, draft, setting)
    return items, reason or "Unknown draft option"
  end

  for _, option in ipairs(options) do
    local id = option.id
    if id == "verbosity" or id == "conceallevel" or id == "concealcursor" then id = "agent." .. id end
    if setting(id, option.value, option.choices, function(choice)
      naive.sessions.set_option(option.id, choice.id)
    end) then return items, "No matching value for " .. id end
  end

  local current, choices = verbosity()
  if setting("verbosity", current, choices, function(choice)
    naive.transcript.render = choice.render
  end) then return items, "No matching value for verbosity" end
  local reason = draft_options.settings(name, draft, setting)
  if reason then return items, reason end
  if not session then return items, "Open a session first" end
  if #options == 0 then return items, "The agent has not listed its options yet" end
  return items, "Unknown session option"
end

function M.open()
  local cache = {}
  naive.ui.command_line(function(text, refresh)
    return M.complete(text, nil, false, nil, { cache = cache, refresh = refresh })
  end)
end

return M
