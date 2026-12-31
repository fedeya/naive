local t = require("test")
local paths = require("naive.paths")
local sounds = require("naive.sounds")
local synth = require("naive.synth")

local queue = {}
naive.defer = function(_, callback) table.insert(queue, callback) end
local function finish()
  t.host.route("session.finish", { session = { id = 1 }, outcome = "completed" })
  while #queue > 0 do table.remove(queue, 1)() end
end

local function record()
  naive.sessions.list = function() return {} end
  naive.scope("github", { clear = true }):close()
  naive.scope("delegation", { clear = true }):close()
  naive.scope("schedules", { clear = true }):close()
  naive.scope("notifications", { clear = true }):close()
  local commands, notices = {}, {}
  naive.system = function(command, _, done)
    commands[#commands + 1] = command
    done()
  end
  naive.notify = function(text) notices[#notices + 1] = text end
  return commands, notices
end

t.describe("Agent sounds", function()
  t.it("renders every bundled tone as an audible WAV that fits the player timeout", function()
    for name, tone in pairs(sounds.tones) do
      local wav = synth.wav(tone)
      local riff, size, wave, _, _, format, channels, rate, _, _, bits, _, length =
        string.unpack("<c4I4c4c4I4I2I2I4I4I2I2c4I4", wav)
      t.eq({ "RIFF", #wav - 8, "WAVE", 1, 1, 16, #wav - 44 }, { riff, size, wave, format, channels, bits, length })
      assert(length / 2 / rate < 2.5, name)
      local peak = 0
      for at = 45, #wav, 2 do peak = math.max(peak, math.abs((string.unpack("<i2", wav, at)))) end
      assert(math.abs(peak - (tone.level or 0.25) * 32767) <= 1, name .. " peak " .. peak)
      assert(math.abs((string.unpack("<i2", wav, 45))) < 100, name .. " clicks at the start")
      assert(math.abs((string.unpack("<i2", wav, #wav - 1))) < 100, name .. " clicks at the end")
    end
  end)

  t.it("writes a named tone once and renders it again after a plugin replaces it", function()
    local commands = record()
    local temporary = os.tmpname()
    paths.data = function() return temporary:match("^(.*)/") end
    local name = "spec-" .. temporary:match("[^/]+$"):gsub("%W", "")
    local rendered, wav = 0, synth.wav
    synth.wav = function(tone)
      rendered = rendered + 1
      return wav(tone)
    end
    local function tone(hz) return { partials = { { 1, 1, 0.05 } }, notes = { { hz, 0, 1 } } } end
    sounds.tones[name] = tone(440)
    sounds.completed = name
    finish()
    finish()
    t.eq(1, rendered)
    local path = commands[1][#commands[1]]
    t.eq(path, commands[2][#commands[2]])
    local file <close> = assert(io.open(path, "rb"))
    t.eq(wav(sounds.tones[name]), file:read("a"))
    sounds.tones[name] = tone(880)
    finish()
    t.eq(2, rendered)
    os.remove(path)
    os.remove(temporary)
  end)

  t.it("only plays the final result after delegation and a scheduled wait", function()
    local commands = record()
    sounds.completed = { "player", "done.wav" }
    local parent = { id = 1, links = {} }
    local child = { id = 2, parent = 1, links = { ["naive:subagent"] = "spawn", ["naive:report"] = "pending" } }
    naive.sessions.list = function() return { parent, child } end
    local function complete(session)
      t.host.route("session.finish", { session = session, outcome = "completed" })
      while #queue > 0 do table.remove(queue, 1)() end
    end
    complete(parent)
    complete(child)
    child.links["naive:report"] = "sent"
    complete(child)
    child.links["naive:report"] = nil
    complete(child)
    parent.links["naive:schedule:1"] = '{"action":"prompt","wait":{"on":"pull_request","key":"pr"}}'
    complete(parent)
    t.eq(0, #commands)
    parent.links = {}
    complete(parent)
    t.eq({ { "player", "done.wav" } }, commands)
  end)

  t.it("waits for background work and stays quiet when a new prompt replaces it", function()
    local commands = record()
    paths.data = function() return "/dev/null" end
    local function emit(name, background, busy)
      t.host.route(name, {
        session = { id = 7, title = "Review", background = background, busy = busy }, outcome = "completed",
      })
      while #queue > 0 do table.remove(queue, 1)() end
    end
    emit("session.finish", 2)
    emit("session.background", 1)
    t.eq(0, #commands)
    emit("session.background", 0)
    t.eq(1, #commands)
    emit("session.background", 0)
    t.eq(1, #commands)
    emit("session.finish", 1)
    emit("session.background", 0, true)
    t.eq(1, #commands)
    emit("session.finish", 0)
    t.eq(2, #commands)
  end)

  t.it("plays a sound once while many agents finish", function()
    record()
    paths.data = function() return "/dev/null" end
    local exits = {}
    naive.system = function(_, _, done) exits[#exits + 1] = done end
    for _ = 1, 50 do finish() end
    t.eq(1, #exits)
    t.host.route("session.request", { session = { id = 1 }, request_id = "approve" })
    while #queue > 0 do table.remove(queue, 1)() end
    t.eq(2, #exits)
    exits[1]()
    finish()
    t.eq(3, #exits)
  end)

  t.it("falls back to a system sound when the data directory is not writable", function()
    local commands = record()
    paths.data = function() return "/dev/null" end
    finish()
    t.eq(1, #commands)
    assert(not table.concat(commands[1], " "):find("/dev/null", 1, true))
  end)

  t.it("rings for programs in the background only", function()
    local commands = record()
    paths.data = function() return "/dev/null" end
    for _, focused in ipairs({ true, false }) do
      t.host.route("terminal.bell", { terminal = { id = 1, visible = true, focused = focused } })
      while #queue > 0 do table.remove(queue, 1)() end
      t.eq(focused and 0 or 1, #commands)
    end
    sounds.bell = false
    t.host.route("terminal.bell", { terminal = { id = 1, visible = false, focused = false } })
    while #queue > 0 do table.remove(queue, 1)() end
    t.eq(1, #commands)
  end)

  t.it("chooses and plays a tone from the command line", function(app)
    local commands, notices = record()
    paths.data = function() return "/dev/null" end
    naive.g.sounds = false
    app:feed(":")
    app:filter("sounds marimba")
    app:feed("<CR>")
    t.eq("marimba", sounds.completed)
    t.eq(true, naive.g.sounds)
    t.eq(1, #commands)
    app:feed(":")
    app:filter("sounds nope")
    app:feed("<CR>")
    t.eq("marimba", sounds.completed)
    t.eq({ "Completion sound: marimba", "Choose a sound: ask, bowl, chime, marimba, rise, tap" }, notices)
  end)
end)
