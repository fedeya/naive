---@class Naive.Commands
local M = {}

---@class Naive.Completion
---@field text string Full command line after completion, without the colon.
---@field label string
---@field detail string
---@field current? boolean
---@field run? fun() Absent when another argument is needed.

---@type {name: string, run: fun(), desc: string}[]
local commands = {}

---Register a command independently of its shortcut.
---@param name string
---@param run fun()
---@param opts? string|{desc?: string}
function M.add(name, run, opts)
  local desc = opts
  if type(opts) == "table" then desc = opts.desc end
  assert(desc == nil or type(desc) == "string", "expected a command description")
  assert(type(name) == "string" and name:match("^[%a][%w_-]*$"), "expected a command name")
  assert(type(run) == "function", "expected a command callback")
  assert(name ~= "set", "set is a built-in command")
  for _, command in ipairs(commands) do
    assert(command.name ~= name, "duplicate command: " .. name)
  end
  commands[#commands + 1] = { name = name, run = run, desc = desc or "" }
end

---Use the first named command as a fallback label for a shortcut.
---@param run fun()
---@return string?
function M.description(run)
  for _, command in ipairs(commands) do
    if command.run == run and command.desc ~= "" then return command.desc end
  end
end

---@param text string
---@return Naive.Completion[], string? empty
function M.complete(text)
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

  local args = text:match("^set%s+(.*)$")
  if not args then
    offer(text, { text = "set ", label = "set", detail = "Change a session option" })
    for _, command in ipairs(commands) do
      local hint = naive.keymap.hint(command.run)
      offer(text, {
        text = command.name, label = command.name, run = command.run,
        detail = command.desc .. (hint and "  " .. hint or ""),
      })
    end
    return items, "Unknown command"
  end

  if not naive.projects.current() then return items, "Open a session first" end
  local options = naive.sessions.options()
  if #options == 0 then return items, "The agent has not listed its options yet" end

  -- Accept both set option=value and set option value.
  local key, value = args:match("^([^%s=]+)%s*=%s*(.*)$")
  if not key then key, value = args:match("^(%S+)%s+(.*)$") end
  for _, option in ipairs(options) do
    local assignment = "set " .. option.id .. "="
    if not key then
      offer(args, { text = assignment, label = option.id, detail = option.value })
    elseif key == option.id then
      for _, choice in ipairs(option.choices) do
        offer(value, {
          text = assignment .. choice.id, label = choice.id,
          detail = choice.label ~= choice.id and choice.label or choice.detail,
          current = choice.id == option.value,
          run = function() naive.sessions.set_option(option.id, choice.id) end,
        })
      end
      return items, "No matching value for " .. key
    end
  end
  return items, "Unknown session option"
end

function M.open()
  naive.ui.command_line(M.complete)
end

return M
