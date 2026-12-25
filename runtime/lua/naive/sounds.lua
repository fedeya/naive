-- Each sound is an argument vector for naive.system, or false to mute it.
---@class Naive.Sounds
---@field request string[]|false
---@field completed string[]|false
local M = {}

local function sound(mac, linux)
  local player <close> = io.open("/usr/bin/afplay", "rb")
  if player then
    return { "/usr/bin/afplay", "-v", "0.4", "/System/Library/Sounds/" .. mac .. ".aiff" }
  end
  return { "canberra-gtk-play", "-i", linux }
end

M.request = sound("Glass", "dialog-question")
M.completed = sound("Tink", "complete")

local function play(command)
  if naive.g.sounds == false or not command then return end
  naive.system(command, { cwd = "/", timeout = 3000 }, function() end)
end

local group = naive.group("sounds", { clear = true })
group:on("session.request", function()
  play(M.request)
end, { desc = "Play input alert" })

group:on("session.finish", function(event)
  if event.outcome == "completed" then play(M.completed) end
end, { desc = "Play completion alert" })

function M.toggle()
  naive.g.sounds = naive.g.sounds == false
  naive.notify(naive.g.sounds and "Agent sounds on" or "Agent sounds off")
end

return M
