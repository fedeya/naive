local t = require("test")
local calls = {}
naive.system = function(argv, opts, finish)
  local process = { argv = argv, opts = opts, finish = finish, killed = false, writes = {} }
  function process:write(text)
    assert(self.opts.stdin == true and not self.closed)
    self.writes[#self.writes + 1] = text
  end
  function process:close_stdin() self.closed = true end
  function process:kill() self.killed = true end
  calls[argv[1]] = process
  return process
end

local function content(app)
  return table.concat(app:dialog().preview, "\n")
end

t.describe("Agent usage", function()
  t.it("loads independent account limits and today's local stats without a session", function(app)
    app:feed(":")
    app:filter("usage")
    app:feed("<CR>")
    assert(content(app):find("Loading"))
    t.eq(1, #calls.codex.writes)
    t.eq("initialize", naive.json.decode(calls.codex.writes[1]).method)
    calls.codex.opts.on_stdout({ [[{"id":1,"result":{}}]] })
    assert(calls.codex.writes[2]:find("account/rateLimits/read"))
    assert(not calls.codex.closed)
    assert(calls.claude.opts.stdin:find("get_usage"))
    calls.claude.opts.on_stdout({
      [[{"type":"control_response","response":{"request_id":"init"}}]],
      [[{"type":"control_response","response":{"request_id":"usage","response":{"rate_limits":{
        "five_hour":{"utilization":0,"resets_at":"2025-01-01T02:00:00+02:00"},
        "seven_day":{"utilization":92},"seven_day_opus":null}}}}]],
    })
    calls.claude.finish({ code = 0 })
    local partial = content(app)
    assert(partial:find("Loading") and partial:find(" 8%% left") and partial:find("100%% left"), partial)
    assert(partial:find(os.date("%a %H:%M", 1735689600), 1, true))
    calls.codex.opts.on_stdout({
      "unexpected output",
      [[{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":34,"windowDurationMins":300},
        "secondary":null},"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":34}},
        "other":{"primary":{"usedPercent":77,"windowDurationMins":10080}}}}}]],
    })
    assert(calls.codex.closed and not calls.codex.killed)
    calls.codex.finish({ code = 0 })
    t.eq("agy usage --json", table.concat(calls.agy.argv, " "))
    calls.agy.finish({ code = 0, stdout = [[{"command":{"data":{"groups":[
      {"name":"Gemini Models","buckets":[
        {"window":"weekly","remaining_fraction":0.73,"reset_time":"2025-01-02T03:00:00Z"},
        {"window":"5h","remaining_fraction":0}]},
      {"name":"Claude and GPT models","buckets":[{"window":"5h","remaining_fraction":1}]}
    ]}}}]] })
    calls.opencode.finish({ code = 0, stdout = [[{
      "tokens":{"input":100,"output":30,"reasoning":5,"cache":{"read":50,"write":1}},"cost":0.1251
    }]] })
    local text = content(app)
    assert(text:find("5h") and text:find("other Weekly") and text:find("23%% left"), text)
    t.eq(1, select(2, text:gsub("66%% left", "")))
    assert(text:find("Antigravity.-Gemini Models.-Weekly.-73%% left.-5h.- 0%% left"), text)
    assert(text:find(os.date("%a %H:%M", 1735786800), 1, true), text)
    assert(text:find("Claude and GPT models.-5h.-100%% left"), text)
    assert(text:find("186 tokens") and text:find("$0.13", 1, true), text)
    assert(not text:find("Loading"))
    app:feed("q")
    t.eq(nil, app:dialog())
  end)

  t.it("closes stdin when limits are unavailable and keeps error details private", function(app)
    app:feed("gau")
    calls.codex.opts.on_stdout({ [[{"id":2,"error":{"message":"private details"}}]] })
    assert(calls.codex.closed and not calls.codex.killed)
    calls.claude.opts.on_stdout({
      [[{"type":"control_response","response":{"request_id":"usage","response":{"rate_limits":null}}}]],
    })
    calls.agy.finish({ code = 0, stdout = [[{"command":{"data":{"groups":[
      {"name":"private","buckets":[{"window":"weekly","remaining_fraction":null}]}
    ]}}}]] })
    local text = content(app)
    t.eq(3, select(2, text:gsub("No limits reported", "")))
    assert(not text:find("private"), text)
    app:close()
    assert(calls.opencode.killed)
  end)

  t.it("isolates failures, retries and ignores replies after refresh and close", function(app)
    app:open("/work/app")
    app:feed("gau")
    calls.codex.finish({ error = "private error" })
    calls.opencode.finish({ code = 0, stdout = "bad json" })
    local text = content(app)
    assert(text:find("Unavailable") and not text:find("private"), text)
    local old = calls.claude
    app:feed("r")
    assert(old.killed)
    old.finish({ code = 1 })
    assert(not content(app):find("Unavailable"))
    app:feed("<Esc>")
    for _, process in pairs(calls) do
      assert(process.killed)
      process.finish({ code = 1 })
    end
    t.eq(nil, app:dialog())
    t.eq("/work/app", app:current().cwd)
  end)
end)
