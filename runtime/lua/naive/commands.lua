return function()
---@class Naive.Commands
local M = {}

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
---@field options? Naive.SessionOption[] Pre-supplied session options when completing outside an active session.
---@field draft? Naive.SessionId Draft session ID when completing outside the active window.

---@alias Naive.CommandComplete fun(tail: string, ctx: Naive.CommandContext): Naive.Completion[], string?
---@type {name: string, run: function, desc: string, args: boolean|"optional", complete?: Naive.CommandComplete}[]
local commands = {}

---Register a command independently of its shortcut.
---@param name string
---@param run function
---@param opts? string|{desc?: string, args?: boolean|"optional", complete?: Naive.CommandComplete}
---@return fun() remove
function M.add(name, run, opts)
  local desc = opts
  if type(opts) == "table" then desc = opts.desc end
  assert(desc == nil or type(desc) == "string", "expected a command description")
  assert(type(name) == "string" and name:match("^[%a][%w_-]*!?$"), "expected a command name")
  assert(type(run) == "function", "expected a command callback")
  for _, command in ipairs(commands) do
    assert(command.name ~= name, "duplicate command: " .. name)
  end
  local options = type(opts) == "table" and opts or {}
  assert(options.complete == nil or type(options.complete) == "function", "expected a command completer")
  local entry = {
    name = name, run = run, desc = desc or "",
    complete = options.complete, args = options.args or false,
  }
  commands[#commands + 1] = entry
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
    for _, command in ipairs(commands) do
      if command.name == name and command.desc ~= "" then return command.desc end
    end
    return nil
  end
  for _, command in ipairs(commands) do
    if command.run == target and command.desc ~= "" then return command.desc end
  end
end

---Execute a registered command line without opening `:`.
---@param text string
function M.exec(text)
  assert(type(text) == "string", "expected a command string")
  local line = text:match("^%s*(.-)%s*$")
  assert(line ~= "", "Empty command")
  local name, tail = line:match("^(%S+)%s+(.*)$")
  if not name then name = line end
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
---@param options? Naive.SessionOption[]
---@param ctx? Naive.CommandContext
---@return Naive.Completion[], string? empty
function M.complete(text, options, ctx)
  ---@type Naive.Completion[]
  local items = {}
  local name, tail = text:match("^(%S+)%s+(.*)$")
  for _, command in ipairs(commands) do
    if command.complete and command.name == name then
      local cache = ctx and ctx.cache or {}
      cache[name] = cache[name] or {}
      return command.complete(tail, {
        cache = cache[name],
        refresh = ctx and ctx.refresh or function() end,
        options = options or (ctx and ctx.options),
        draft = ctx and ctx.draft,
      })
    end
    if command.args and command.name == name then
      local run = command.args == "optional" and command.run or nil
      if tail ~= "" then run = function() command.run(tail) end end
      return { { text = text, label = name, detail = command.desc, run = run } }
    end
    local hint = naive.keymap.hint(command.name) or naive.keymap.hint(command.run)
    local extend = command.args == true or command.complete ~= nil
    items[#items + 1] = {
      text = command.name .. (extend and " " or ""), label = command.name,
      run = command.args ~= true and command.run or nil,
      detail = command.desc, shortcut = hint,
    }
  end
  return M.filter(items, text), "Unknown command"
end

function M.open()
  local cache = {}
  naive.ui.command_line(function(text, refresh)
    return M.complete(text, nil, { cache = cache, refresh = refresh })
  end)
end

return M
end
