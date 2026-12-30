local M = {}
local defaults = { conceallevel = 1, concealcursor = "" }
local buffers = {}

local function validate(key, value)
  if key == "conceallevel" then
    assert(value == 0 or value == 1, "Expected conceallevel 0 or 1")
  elseif key == "concealcursor" then
    assert(value == "" or value == "n" or value == "i" or value == "ni" or value == "in",
      "Expected concealcursor '', 'n', 'i' or 'ni'")
    if value == "in" then return "ni" end
  else
    error("Unknown draft option: " .. tostring(key))
  end
  return value
end

M.global = setmetatable({}, {
  __index = defaults,
  __newindex = function(_, key, value) defaults[key] = validate(key, value) end,
})

local function buffer(id)
  assert(math.type(id) == "integer" and id > 0, "Open a session first")
  if not buffers[id] then
    local values = setmetatable({}, { __index = defaults })
    buffers[id] = setmetatable({}, {
      __index = values,
      __newindex = function(_, key, value)
        if value == nil then values[key] = nil
        else values[key] = validate(key, value) end
      end,
    })
  end
  return buffers[id]
end

M.buffer = setmetatable({}, {
  __index = function(_, key)
    if type(key) == "number" then return buffer(key) end
    return buffer(naive.windows.session())[key]
  end,
  __newindex = function(_, key, value) buffer(naive.windows.session())[key] = value end,
})

local levels = {
  { id = "0", label = "Show the original text", value = 0 },
  { id = "1", label = "Show display labels", value = 1 },
}
local modes = {
  { id = "none", label = "Reveal at the cursor", value = "" },
  { id = "n", label = "Keep labels in Normal mode", value = "n" },
  { id = "i", label = "Keep labels in Insert mode", value = "i" },
  { id = "ni", label = "Keep labels in both modes", value = "ni" },
}

function M.settings(scope, id, setting)
  local local_only = scope == "setlocal"
  if local_only and not id then return "Open a session first" end
  local options = scope ~= "setglobal" and id and buffer(id) or defaults
  local function option(key, choices)
    local current = options[key]
    if local_only then
      choices = { table.unpack(choices) }
      choices[#choices + 1] = { id = "inherit", label = "Follow the global value" }
    end
    return setting(key, current == "" and "none" or tostring(current), choices, function(choice)
      if not local_only then M.global[key] = choice.value end
      if local_only then buffer(id)[key] = choice.value
      elseif scope == "set" and id then buffer(id)[key] = nil end
    end)
  end
  if option("conceallevel", levels) then return "No matching value for conceallevel" end
  if option("concealcursor", modes) then return "No matching value for concealcursor" end
end

function M._bind()
  local scope = naive.scope("options", { clear = true })
  scope:on(naive.sessions.events.deleted, function(event)
    buffers[event.session_id] = nil
  end)
end

return M
