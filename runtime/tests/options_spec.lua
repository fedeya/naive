local t = require("test")

local function command(app, text)
  app:feed(":")
  app:filter(text)
  app:feed("<CR>")
  t.eq(nil, app:dialog())
end

t.describe("Draft display options", function()
  t.it("inherits each setting independently and restores inheritance on demand", function(app)
    command(app, "setglobal conceallevel=0")
    app:open("/one")
    local first = naive.bo[app:current().id]
    t.eq(0, first.conceallevel)
    command(app, "setlocal conceallevel=1")
    command(app, "setlocal concealcursor=ni")
    app:open("/two")
    local second = naive.bo[app:current().id]
    t.eq(0, second.conceallevel)
    t.eq("", second.concealcursor)
    command(app, "setglobal concealcursor=i")
    t.eq("ni", first.concealcursor)
    t.eq("i", second.concealcursor)
    command(app, "setlocal conceallevel=0")
    command(app, "setglobal conceallevel=1")
    t.eq(0, second.conceallevel)
    command(app, "setlocal conceallevel<")
    t.eq(1, second.conceallevel)
    command(app, "setglobal conceallevel=0")
    t.eq(0, second.conceallevel)
    t.eq(1, first.conceallevel)
    command(app, "setlocal concealcursor=n")
    command(app, "set concealcursor=none")
    t.eq("", naive.o.concealcursor)
    t.eq("", second.concealcursor)
    t.eq("ni", first.concealcursor)
  end)

  t.it("validates Lua writes and completes the same commands from the prompt", function(app)
    app:open("/one")
    local options = naive.bo[app:current().id]
    naive.o.conceallevel = 0
    options.conceallevel = 1
    t.eq(false, pcall(function() options.conceallevel = 3 end))
    t.eq(false, pcall(function() naive.o.concealcursor = "x" end))
    t.eq(1, options.conceallevel)
    options.conceallevel = nil
    t.eq(0, options.conceallevel)
    app:draft("/setlocal conceallevel=1")
    app:submit()
    t.eq(1, options.conceallevel)
    t.eq(false, app:current().has_draft)
    app:draft("/setlocal conceallevel<")
    app:submit()
    t.eq(0, options.conceallevel)
    t.eq(false, app:current().has_draft)
    app:feed(":")
    app:filter("setlocal conceallevel=2")
    app:feed("<CR>")
    assert(app:dialog().rows[1]:find("No matching value"))
  end)

  t.it("cleans buffer options when a session is deleted", function(app)
    local queue, real_defer = {}, naive.defer
    naive.defer = function(ms, fn, ...)
      if ms == 0 then
        queue[#queue + 1] = fn
        return
      end
      return real_defer(ms, fn, ...)
    end
    local ok, err = pcall(function()
      app:open("/one")
      local id = app:current().id
      naive.bo[id].conceallevel = 0
      t.eq(0, naive.bo[id].conceallevel)
      local deleted = {}
      local stop = naive.sessions.events.deleted:on(function(event)
        deleted[#deleted + 1] = event.session_id
      end)
      app:open("/two")
      naive.commands.add("delete_first", function()
        naive.sessions.delete(id)
      end)
      command(app, "delete_first")
      while #queue > 0 do
        table.remove(queue, 1)()
      end
      stop()
      t.eq({ id }, deleted)
      t.eq(1, naive.bo[id].conceallevel)
    end)
    naive.defer = real_defer
    assert(ok, err)
  end)
end)
