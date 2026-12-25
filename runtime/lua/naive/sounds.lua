-- Each sound is a tone name, an argument vector for naive.system, or false to
-- mute it.
---@class Naive.Sounds
---@field request string|string[]|false
---@field completed string|string[]|false
---@field bell string|string[]|false
---@field tones table<string, Naive.Tone>
local M = {}

local bell = { { 1, 1, 1.1 }, { 2, 0.3, 0.7 }, { 3, 0.1, 0.35 }, { 5.4, 0.04, 0.12 } }
local wood = { { 1, 1, 0.45 }, { 3.9, 0.25, 0.12 }, { 9.2, 0.06, 0.04 } }

M.tones = {
  -- D5 up to G5 sounds resolved. D5 down to G4 sounds like a question.
  chime = { partials = { { 1, 1, 0.55 }, { 2, 0.05, 0.3 } }, attack = 0.015, level = 0.35, notes = { { 587.33, 0, 1 }, { 783.99, 0.09, 0.8 } } },
  ask = { partials = { { 1, 1, 1.05 }, { 2, 0.09, 0.8 } }, attack = 0.012, level = 0.35, notes = { { 587.33, 0, 1 }, { 392, 0.1, 1 } } },
  -- Two dry knocks.
  tap = { partials = { { 1, 1, 0.09 }, { 1.42, 0.35, 0.05 }, { 3.9, 0.15, 0.025 } }, attack = 0.001, notes = { { 830.61, 0, 0.7 }, { 1174.66, 0.08, 1 } } },
  -- C5, E5, G5 and C6.
  rise = { partials = bell, notes = { { 523.25, 0, 0.7 }, { 659.26, 0.08, 0.75 }, { 783.99, 0.16, 0.85 }, { 1046.5, 0.24, 1 } } },
  -- G4, D5 and G5.
  marimba = { partials = wood, notes = { { 392, 0, 1 }, { 587.33, 0.11, 0.9 }, { 783.99, 0.22, 0.9 } } },
  -- Two close fundamentals beat slowly.
  bowl = {
    partials = { { 1, 1, 2 }, { 1.004, 0.6, 2 }, { 2.71, 0.25, 1.1 }, { 5.15, 0.06, 0.5 } },
    notes = { { 392, 0, 1 } },
  },
}

local function exists(path)
  local file <close> = io.open(path, "rb")
  return file ~= nil
end

local mac = exists("/usr/bin/afplay")

local function system_sound(name, theme)
  if mac then return { "/usr/bin/afplay", "-v", "0.4", "/System/Library/Sounds/" .. name .. ".aiff" } end
  return { "canberra-gtk-play", "-i", theme }
end

M.request = "ask"
M.completed = "chime"
M.bell = "tap"

local fallbacks = {
  request = system_sound("Glass", "dialog-question"),
  completed = system_sound("Tink", "complete"),
  bell = system_sound("Pop", "bell"),
}
local files = {}

-- Write each tone on first use. Renaming keeps another workspace from playing
-- a partial file.
local function render(name)
  local tone = assert(M.tones[name], "Unknown sound: " .. name)
  local saved = files[name]
  if saved and saved.tone == tone and exists(saved.path) then return saved.path end
  local path = require("naive.paths").data() .. "/sound-" .. name:gsub("[^%w_-]", "_") .. ".wav"
  local partial = path .. "." .. tostring(tone):match("%w+$")
  local file = io.open(partial, "wb")
  if not file then return end
  local written = file:write(require("naive.synth").wav(tone))
  local closed = file:close()
  if not (written and closed and os.rename(partial, path)) then
    os.remove(partial)
    return
  end
  files[name] = { tone = tone, path = path }
  return path
end

-- Several agents can finish together. Players that overlap only get louder, and
-- a runaway plugin could queue hundreds of them.
local playing = {}

---@param kind string
local function play(kind, sound)
  if naive.g.sounds == false or not sound or playing[kind] then return end
  if type(sound) == "string" then
    local path = render(sound)
    if not path then
      sound = fallbacks[kind]
    elseif mac then
      sound = { "/usr/bin/afplay", path }
    else
      sound = { "canberra-gtk-play", "-f", path }
    end
  end
  playing[kind] = true
  local ok, err = pcall(naive.system, sound, { cwd = "/", timeout = 3000 }, function() playing[kind] = nil end)
  if not ok then
    playing[kind] = nil
    error(err, 0)
  end
end

local group = naive.group("sounds", { clear = true })
group:on("session.request", function()
  play("request", M.request)
end, { desc = "Play input alert" })

group:on("session.idle", function(event)
  if event.outcome == "completed" and not event.delegated then play("completed", M.completed) end
end, { desc = "Play completion alert" })

-- Shells ring on every failed completion. Only a program that the user is not
-- typing in needs a sound to be noticed.
group:on("terminal.bell", function(event)
  if not event.terminal.focused then play("bell", M.bell) end
end, { desc = "Play terminal bell" })

function M.toggle()
  naive.g.sounds = naive.g.sounds == false
  naive.notify(naive.g.sounds and "Agent sounds on" or "Agent sounds off")
end

-- Toggle without a name. Otherwise use that tone for completions and play it.
---@param name? string
function M.command(name)
  if not name or name == "" then return M.toggle() end
  if not M.tones[name] then
    local names = {}
    for tone in pairs(M.tones) do names[#names + 1] = tone end
    table.sort(names)
    return naive.notify("Choose a sound: " .. table.concat(names, ", "), { kind = "error" })
  end
  M.completed = name
  naive.g.sounds = true
  play("completed", name)
  naive.notify("Completion sound: " .. name)
end

return M
