local t = require("test")
require("naive.backfill")

t.it("gives every available session a page before retrying missing Claude transcripts", function()
  local now, timer, delay, attempts = 0, nil, nil, {}
  os.time = function()
    return now
  end
  naive.defer = function(ms, fn)
    delay, timer = ms, fn
  end
  local rows = {
    { id = 1, provider = "codex", updated_at = 100 },
    { id = 2, provider = "claude", updated_at = 101, offline = true },
  }
  for id = 3, 34 do
    rows[id] = { id = id, provider = "claude", updated_at = id }
  end
  naive.sessions.list = t.session_list(rows)
  naive.sessions.incomplete = function(done)
    done(rows)
  end
  naive.sessions.backfill = function(id, done)
    attempts[#attempts + 1] = id
    if id == 1 then
      return done(true)
    end
    done(nil, "Missing JSONL")
  end

  t.host.route("storage.ready", {})
  t.eq(0, delay)
  timer()
  for i = 1, 33 do
    t.eq(2000, delay)
    timer()
    t.eq(i == 33 and 1 or 35 - i, attempts[i])
    now = now + 2
  end
  for i = 34, 37 do
    timer()
  end
  t.eq({ 34, 33, 32, 31 }, { table.unpack(attempts, 34) })
  timer()
  t.eq(1, attempts[38])
  now = 126
  timer()
  t.eq(30, attempts[39])
end)
