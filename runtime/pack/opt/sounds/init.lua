-- Play request, completion and bell alerts
---@class Naive.Sounds
---@field request string|string[]|false
---@field completed string|string[]|false
---@field bell string|string[]|false
---@field tones table<string, Naive.Tone>
local M = {}

local bell = { { 1, 1, 1.1 }, { 2, 0.3, 0.7 }, { 3, 0.1, 0.35 }, { 5.4, 0.04, 0.12 } }
local wood = { { 1, 1, 0.45 }, { 3.9, 0.25, 0.12 }, { 9.2, 0.06, 0.04 } }

M.tones = {
  chime = {
    partials = { { 1, 1, 0.55 }, { 2, 0.05, 0.3 } },
    attack = 0.015,
    level = 0.35,
    notes = { { 587.33, 0, 1 }, { 783.99, 0.09, 0.8 } },
  },
  ask = {
    partials = { { 1, 1, 1.05 }, { 2, 0.09, 0.8 } },
    attack = 0.012,
    level = 0.35,
    notes = { { 587.33, 0, 1 }, { 392, 0.1, 1 } },
  },
  tap = {
    partials = { { 1, 1, 0.09 }, { 1.42, 0.35, 0.05 }, { 3.9, 0.15, 0.025 } },
    attack = 0.001,
    notes = { { 830.61, 0, 0.7 }, { 1174.66, 0.08, 1 } },
  },
  rise = {
    partials = bell,
    notes = { { 523.25, 0, 0.7 }, { 659.26, 0.08, 0.75 }, { 783.99, 0.16, 0.85 }, { 1046.5, 0.24, 1 } },
  },
  marimba = { partials = wood, notes = { { 392, 0, 1 }, { 587.33, 0.11, 0.9 }, { 783.99, 0.22, 0.9 } } },
  bowl = {
    partials = { { 1, 1, 2 }, { 1.004, 0.6, 2 }, { 2.71, 0.25, 1.1 }, { 5.15, 0.06, 0.5 } },
    notes = { { 392, 0, 1 } },
  },
}

local function exists(path)
  return naive.fs.stat(path) ~= nil
end

local mac

local function system_sound(name, theme)
  if mac then
    return { "/usr/bin/afplay", "-v", "0.4", "/System/Library/Sounds/" .. name .. ".aiff" }
  end
  return { "canberra-gtk-play", "-i", theme }
end

M.request = "ask"
M.completed = "chime"
M.bell = "tap"

local fallbacks = {
  request = { "Glass", "dialog-question" },
  completed = { "Tink", "complete" },
  bell = { "Pop", "bell" },
}
local files = {}

local function render(name)
  local tone = assert(M.tones[name], "Unknown sound: " .. name)
  local saved = files[name]
  if saved and saved.tone == tone and exists(saved.path) then
    return saved.path
  end
  local path = require("naive.paths").data() .. "/sound-" .. name:gsub("[^%w_-]", "_") .. ".wav"
  if not naive.fs.write(path, require("naive.synth").wav(tone)) then
    return
  end
  files[name] = { tone = tone, path = path }
  return path
end

local playing = {}
local scope

---@param kind string
local function play(kind, sound)
  if naive.g.sounds == false or not sound or playing[kind] then
    return
  end
  if type(sound) == "string" then
    local path = render(sound)
    if not path then
      sound = system_sound(table.unpack(fallbacks[kind]))
    elseif mac then
      sound = { "/usr/bin/afplay", path }
    else
      sound = { "canberra-gtk-play", "-f", path }
    end
  end
  playing[kind] = true
  local ok, err = pcall(naive.system, sound, { cwd = "/", timeout = 3000 }, function()
    playing[kind] = nil
  end)
  if not ok then
    playing[kind] = nil
    error(err, 0)
  end
end

function M.toggle()
  naive.g.sounds = naive.g.sounds == false
  naive.notify(naive.g.sounds and "Agent sounds on" or "Agent sounds off")
end

---@param name? string
function M.command(name)
  if not name or name == "" then
    return M.toggle()
  end
  if not M.tones[name] then
    local names = {}
    for tone in pairs(M.tones) do
      names[#names + 1] = tone
    end
    table.sort(names)
    return naive.notify("Choose a sound: " .. table.concat(names, ", "), { kind = "error" })
  end
  M.completed = name
  naive.g.sounds = true
  play("completed", name)
  naive.notify("Completion sound: " .. name)
end

function M.is_enabled()
  return scope ~= nil and not scope.closed
end

function M.setup()
  if naive.role == "daemon" then
    return
  end
  mac = exists("/usr/bin/afplay")
  scope = naive.scope("sounds", { clear = true, role = "client" })
  scope:on(naive.sessions.events.request, function()
    play("request", M.request)
  end, { desc = "Play input alert" })

  scope:on(naive.sessions.events.idle, function(event)
    if event.announce then
      play("completed", M.completed)
    end
  end, { desc = "Play completion alert" })

  scope:on(naive.terminals.bell, function(event)
    if not event.terminal.focused then
      play("bell", M.bell)
    end
  end, { desc = "Play terminal bell" })
  scope:defer(naive.commands.add("sounds", M.command, {
    desc = "Toggle agent sounds or choose one [name]",
    args = "optional",
  }))
end

return M
