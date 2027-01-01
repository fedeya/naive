return function(lent)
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
---@field shortcut? string Key that runs the same action.
---@field current? boolean
---@field positions? integer[] Sorted 1-based character positions matched in `label`.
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
---@return fun() remove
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
  local entry = {
    name = name, run = run, desc = desc or "",
    complete = options.complete, args = options.args or false, prompt = options.prompt ~= false,
  }
  lent.append(commands, entry)
  return function()
    for i, command in ipairs(commands) do
      if command == entry then table.remove(commands, i) break end
    end
  end
end

---Use the first matching command as a fallback label for a shortcut.
---@param target function|string
---@return string?
function M.description(target)
  if type(target) == "string" then
    local name = target:match("^%s*(%S+)")
    if not name then return nil end
    if settings[name] then return settings[name] end
    for _, command in ipairs(commands) do
      if command.name == name and command.desc ~= "" then return command.desc end
    end
    return nil
  end
  for _, command in ipairs(commands) do
    if command.run == target and command.desc ~= "" then return command.desc end
  end
end

---Execute a registered command or built-in setting line without opening `:`.
---@param text string
function M.exec(text)
  assert(type(text) == "string", "expected a command string")
  local line = text:match("^%s*(.-)%s*$")
  assert(line ~= "", "Empty command")
  local name, tail = line:match("^(%S+)%s+(.*)$")
  if not name then name = line end
  if settings[name] then
    assert(tail and tail ~= "", "Missing option for :" .. name)
    local items, reason = M.complete(line)
    local _, value = tail:match("^([^%s=]+)%s*=%s*(.*)$")
    if not value then _, value = tail:match("^(%S+)%s+(.*)$") end
    if name == "setlocal" and tail:sub(-1) == "<" then value = "inherit" end
    for _, item in ipairs(items) do
      if item.run and (item.text == line or (value and item.label == value)) then
        return item.run()
      end
    end
    error(reason or ("Invalid setting: " .. line))
  end
  for _, command in ipairs(commands) do
    if command.name == name then
      if not tail or tail == "" then
        assert(command.args ~= true, "Missing argument for :" .. name)
        return command.run()
      end
      if command.complete then
        local items, reason = command.complete(tail, { cache = {}, refresh = function() end })
        local full = name .. " " .. tail
        for _, item in ipairs(items) do
          if item.run and (item.text == full or (#items == 1 and item.label == tail)) then
            return item.run()
          end
        end
        if command.args then return command.run(tail) end
        error(reason or ("Invalid arguments for :" .. name))
      end
      if command.args then return command.run(tail) end
      error("Unexpected arguments for :" .. name)
    end
  end
  error("Unknown command: " .. name)
end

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
    if choice.render == transcript.render then current = choice.id end
  end
  if current == "custom" then custom = transcript.render end
  if custom then
    choices[#choices + 1] = { id = "custom", label = "Restore your transcript view", render = custom }
  end
  return current, choices
end

---Filter and rank command completions with `naive.fuzzy`, keeping an exact label match first.
---@param items Naive.Completion[]
---@param query string
---@param opts? {paths?: boolean}
---@return Naive.Completion[]
function M.filter(items, query, opts)
  if query == "" or #items == 0 then return items end
  local labels = {}
  for i, item in ipairs(items) do labels[i] = item.label end
  local hits = naive.fuzzy.filter(labels, query, {
    case = "ignore",
    paths = opts and opts.paths == true,
    positions = true,
  })
  local ranked, exact = {}, nil
  for _, hit in ipairs(hits) do
    local source = items[hit.index]
    local copy = {}
    for key, value in pairs(source) do copy[key] = value end
    copy.positions = hit.positions
    if not exact and copy.label == query then
      exact = copy
    else
      ranked[#ranked + 1] = copy
    end
  end
  if exact then table.insert(ranked, 1, exact) end
  return ranked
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
  local filter_query = ""
  ---@param prefix string
  ---@param item Naive.Completion
  local function offer(prefix, item)
    filter_query = prefix
    items[#items + 1] = item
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
      local hint = naive.keymap.hint(command.name) or naive.keymap.hint(command.run)
      local extend = command.args == true or command.complete and not prompt
      offer(text, {
        text = command.name .. (extend and " " or ""), label = command.name,
        run = command.args ~= true and command.run or nil,
        detail = command.desc, shortcut = hint,
      })
      ::continue::
    end
    for _, scope in ipairs({ "setlocal", "setglobal" }) do
      offer(text, { text = scope .. " ", label = scope, detail = settings[scope] })
    end
    if prompt then
      local prefixed = {}
      for _, item in ipairs(items) do
        if item.label == text then
          table.insert(prefixed, 1, item)
        elseif item.label:sub(1, #text) == text then
          prefixed[#prefixed + 1] = item
        end
      end
      return prefixed, "Unknown command"
    end
    return M.filter(items, text), "Unknown command"
  end

  local args = tail
  if not options then
    local id = naive.windows.session()
    if id > 0 then draft = id end
  end
  local session = options ~= nil or naive.projects.current() ~= nil
  options = options or (session and naive.sessions.options() or {})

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
    return M.filter(items, filter_query), reason or "Unknown draft option"
  end

  for _, option in ipairs(options) do
    local id = option.id
    if id == "verbosity" or id == "conceallevel" or id == "concealcursor" then id = "agent." .. id end
    if setting(id, option.value, option.choices, function(choice)
      naive.sessions.set_option(option.id, choice.id)
    end) then return M.filter(items, value), "No matching value for " .. id end
  end

  local current, choices = verbosity()
  if setting("verbosity", current, choices, function(choice)
    naive.transcript.render = choice.render
  end) then return M.filter(items, value), "No matching value for verbosity" end
  local reason = draft_options.settings(name, draft, setting)
  if reason then return M.filter(items, filter_query), reason end
  if not session then return M.filter(items, filter_query), "Open a session first" end
  if #options == 0 then return M.filter(items, filter_query), "The agent has not listed its options yet" end
  return M.filter(items, filter_query), "Unknown session option"
end

function M.open()
  local cache = {}
  naive.ui.command_line(function(text, refresh)
    return M.complete(text, nil, false, nil, { cache = cache, refresh = refresh })
  end)
end

return M
end
