-- Render short struck tones as WAV audio. Bundled Lua lives inside the binary,
-- so generating tones avoids shipping audio files next to it.
local M = {}
local rate = 44100

---@class Naive.Tone
---@field partials number[][] Frequency ratio, gain and seconds to fade by 60 dB.
---@field notes number[][] Frequency in Hz, start in seconds and gain.
---@field attack? number Fade-in in seconds. Defaults to 0.004.
---@field level? number Peak amplitude from 0 to 1. Defaults to 0.25.

---@param tone Naive.Tone
---@return string
function M.wav(tone)
  local samples, length, peak = {}, 0, 0
  local attack = (tone.attack or 0.004) * rate
  for _, note in ipairs(tone.notes) do
    local hz, start, gain = note[1], math.floor(note[2] * rate), note[3]
    for _, partial in ipairs(tone.partials) do
      -- A damped resonator needs no sine or exponential for each sample.
      local count = math.floor(partial[3] * rate)
      local decay = 10 ^ (-3 / count)
      local angle = 2 * math.pi * hz * partial[1] / rate
      local a, b = 2 * decay * math.cos(angle), decay * decay
      local before, now = 0, gain * partial[2] * decay * math.sin(angle)
      for i = length + 1, start + count do samples[i] = 0 end
      length = math.max(length, start + count)
      for i = 1, count do
        local ramp = i < attack and i / attack or 1
        samples[start + i] = samples[start + i] + now * ramp
        before, now = now, a * now - b * before
      end
    end
  end
  for i = 1, length do peak = math.max(peak, math.abs(samples[i])) end
  local scale = peak > 0 and (tone.level or 0.25) * 32767 / peak or 0
  for i = 1, length do samples[i] = math.floor(samples[i] * scale + 0.5) end
  local chunks = {}
  for i = 1, length, 100 do
    local last = math.min(i + 99, length)
    chunks[#chunks + 1] = string.pack("<" .. ("i2"):rep(last - i + 1), table.unpack(samples, i, last))
  end
  local data = table.concat(chunks)
  return string.pack("<c4I4c4c4I4I2I2I4I4I2I2c4I4", "RIFF", 36 + #data, "WAVE", "fmt ", 16,
    1, 1, rate, rate * 2, 2, 16, "data", #data) .. data
end

return M
