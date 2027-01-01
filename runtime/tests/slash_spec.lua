local t = require("test")

t.describe("naive.slash", function()
  t.it("registers, lists, completes and removes local slash commands", function()
    local ran
    local remove = naive.slash.add("deploy", function(ctx)
      ran = ctx
    end, { desc = "Deploy current branch", args = "optional" })

    local found
    for _, entry in ipairs(naive.slash.list()) do
      if entry.name == "deploy" then
        found = entry
      end
    end
    t.eq({ name = "deploy", desc = "Deploy current branch", kind = "local" }, found)

    t.eq(false, pcall(naive.slash.add, "deploy", function() end))
    t.eq(false, pcall(naive.slash.add, "bad name", function() end))

    local handled, clear = naive.slash.submit(7, "/deploy prod")
    t.eq({ true, true }, { handled, clear })
    t.eq({ session = 7, args = "prod", text = "/deploy prod" }, ran)

    remove()
    t.eq(false, naive.slash.submit(7, "/deploy prod"))
    t.eq(false, naive.slash.remove("deploy"))
  end)

  t.it("supports custom argument completion and draft-keeping handlers", function()
    local kept
    local remove <close> = setmetatable({}, {
      __close = naive.slash.add("env", function(ctx)
        kept = ctx.args
        if ctx.args == "" then
          return false
        end
      end, {
        desc = "Switch environment",
        args = true,
        complete = function(ctx)
          local out = {}
          for _, env in ipairs { "staging", "prod" } do
            if env:sub(1, #ctx.query) == ctx.query then
              out[#out + 1] = { label = env, insert = ctx.trigger .. env .. " " }
            end
          end
          return out
        end,
      }),
    })

    local engine = require("naive.completion").new { sources = { naive.slash.source } }
    local top = engine:complete { text = "/en" }
    t.eq({ label = "/env", insert = "/env ", detail = "Switch environment", source = "slash" }, top.items[1])

    local args = engine:complete { text = "/env st" }
    t.eq({ label = "staging", insert = "/env staging ", source = "slash" }, args.items[1])

    t.eq({ true, false }, { naive.slash.submit(1, "/env") })
    t.eq("", kept)
    t.eq({ true, true }, { naive.slash.submit(1, "/env prod") })
    t.eq("prod", kept)
  end)

  t.it("warms Claude commands on demand per cwd and merges with session signals", function(app)
    local calls = 0
    local system_stub <close> = t.stub(naive.host, {
      system = function(argv, opts, done)
        calls = calls + 1
        t.eq("claude", argv[1])
        t.eq("/work/repo", opts.cwd)
        assert(opts.stdin:find('"initialize"', 1, true))
        done {
          code = 0,
          stdout = naive.json.encode {
            type = "control_response",
            response = {
              subtype = "success",
              request_id = "init",
              response = {
                commands = {
                  { name = "/compact", description = "Summarize\n  the conversation", argumentHint = "<focus>" },
                  { name = "side", description = "Agent side should be shadowed by local /side" },
                  { name = "review", description = "Review uncommitted changes" },
                },
              },
            },
          } .. "\n",
        }
      end,
    })

    app:open("/work/repo")
    local session = assert(app:current())
    session.provider = "claude"

    local engine = require("naive.completion").new { sources = { naive.slash.source } }
    local refreshed
    local initial = engine:complete({ text = "/comp", session = session, cwd = "/work/repo" }, function(r)
      refreshed = r
    end)
    t.eq(true, initial.pending)
    for _ = 1, 5 do
      app:timers()
    end
    t.eq(1, calls)
    assert(refreshed and not refreshed.pending)
    t.eq({
      label = "/compact",
      insert = "/compact ",
      detail = "Summarize the conversation",
      source = "slash",
    }, refreshed.items[1])

    local list = naive.slash.list(session)
    local by_name = {}
    for _, entry in ipairs(list) do
      by_name[entry.name] = entry
    end
    t.eq("local", by_name.side.kind)
    t.eq({
      name = "compact",
      desc = "Summarize the conversation",
      hint = "<focus>",
      kind = "agent",
      source = "claude",
    }, by_name.compact)
    t.eq("agent", by_name.review.kind)

    local review = engine:complete { text = "/rev", session = session, cwd = "/work/repo" }
    t.eq({
      label = "/review",
      insert = "/review",
      detail = "Review uncommitted changes",
      source = "slash",
    }, review.items[1])
    t.eq(1, calls)

    t.eq(false, naive.slash.submit(session.id, "/compact"))
    t.eq(false, naive.slash.submit(session.id, "/review"))

    naive.sessions.events.signal:emit {
      session = session,
      data = {
        kind = "slash_commands",
        commands = { "compact", { name = "project-check", description = "Run local checks" } },
      },
    }
    for _ = 1, 10 do
      app:timers()
    end
    local updated = naive.slash.list(session)
    local after = {}
    for _, entry in ipairs(updated) do
      after[entry.name] = entry
    end
    t.eq("Summarize the conversation", after.compact.desc)
    t.eq("<focus>", after.compact.hint)
    t.eq("Run local checks", after["project-check"].desc)
    t.eq(nil, after.review)

    local other = { id = session.id, uuid = session.uuid, provider = "other-agent", cwd = "/work/repo", ready = true }
    local switched = {}
    for _, entry in ipairs(naive.slash.list(other)) do
      switched[entry.name] = entry
    end
    t.eq(nil, switched["project-check"])
    t.eq("local", switched.side.kind)
  end)

  t.it("caches live session commands by provider and cwd for new sessions in the same project", function(app)
    app:open("/work/acp")
    local first = assert(app:current())
    first.provider = "opencode"
    naive.sessions.events.signal:emit {
      session = first,
      data = {
        kind = "slash_commands",
        commands = {
          { name = "goal", description = "Track a long-running goal" },
          { name = "review", description = "Review branch changes", input = { hint = "[branch]" } },
        },
      },
    }
    for _ = 1, 10 do
      app:timers()
    end

    local fresh = { id = 99, uuid = "fresh-uuid", provider = "opencode", cwd = "/work/acp", ready = true }
    local by_name = {}
    for _, entry in ipairs(naive.slash.list(fresh)) do
      by_name[entry.name] = entry
    end
    t.eq("Track a long-running goal", by_name.goal.desc)
    t.eq("[branch]", by_name.review.hint)
    t.eq("opencode", by_name.review.source)

    local different_dir = { id = 100, uuid = "other-uuid", provider = "opencode", cwd = "/work/other", ready = true }
    local other_dir = {}
    for _, entry in ipairs(naive.slash.list(different_dir)) do
      other_dir[entry.name] = entry
    end
    t.eq(nil, other_dir.goal)
  end)

  t.it("invalidates cached discovery when a provider is replaced, disabled or removed", function(app)
    app:open("/work/swap")
    local session = assert(app:current())
    session.provider = "custom_agent"
    local engine = require("naive.completion").new { sources = { naive.slash.source } }

    local remove_first = naive.slash.provider("custom_agent", function(_, done)
      done { { name = "alpha", desc = "First version" } }
    end)
    engine:complete { text = "/al", session = session, cwd = "/work/swap" }
    for _ = 1, 5 do
      app:timers()
    end
    t.eq("/alpha", engine:complete({ text = "/al", session = session, cwd = "/work/swap" }).items[1].label)

    local remove_second = naive.slash.provider("custom_agent", function(_, done)
      done { { name = "beta", desc = "Second version" } }
    end)
    t.eq({}, engine:complete({ text = "/al", session = session, cwd = "/work/swap" }).items)
    engine:complete { text = "/be", session = session, cwd = "/work/swap" }
    for _ = 1, 5 do
      app:timers()
    end
    t.eq("/beta", engine:complete({ text = "/be", session = session, cwd = "/work/swap" }).items[1].label)

    remove_second()
    t.eq({}, engine:complete({ text = "/be", session = session, cwd = "/work/swap" }).items)
    engine:complete { text = "/al", session = session, cwd = "/work/swap" }
    for _ = 1, 5 do
      app:timers()
    end
    t.eq("/alpha", engine:complete({ text = "/al", session = session, cwd = "/work/swap" }).items[1].label)

    remove_first()
    t.eq({}, engine:complete({ text = "/al", session = session, cwd = "/work/swap" }).items)

    local stale_done
    local stale_refreshes = 0
    local stop_slow = naive.slash.provider("custom_agent", function(_, done)
      stale_done = done
    end)
    engine:complete({ text = "/st", session = session, cwd = "/work/swap" }, function()
      stale_refreshes = stale_refreshes + 1
    end)
    for _ = 1, 5 do
      app:timers()
    end
    assert(stale_done)
    local stop_fast = naive.slash.provider("custom_agent", function(_, done)
      done { { name = "steady", desc = "Current provider" } }
    end)
    stale_done { { name = "stale", desc = "Outdated result" } }
    t.eq(0, stale_refreshes)
    t.eq({}, engine:complete({ text = "/stale", session = session, cwd = "/work/swap" }).items)
    engine:complete { text = "/st", session = session, cwd = "/work/swap" }
    for _ = 1, 5 do
      app:timers()
    end
    t.eq("/steady", engine:complete({ text = "/st", session = session, cwd = "/work/swap" }).items[1].label)
    stop_fast()
    stop_slow()
  end)

  t.it("never leaks : commands into / completion or intercepts them on submit", function(app)
    local ran = false
    local remove <close> = setmetatable({}, {
      __close = naive.commands.add("only_colon", function()
        ran = true
      end, "Colon only"),
    })
    app:open("/work")
    local engine = require("naive.completion").new { sources = { naive.slash.source } }
    t.eq({}, engine:complete({ text = "/only_colon" }).items)
    t.eq({}, engine:complete({ text = "/quit" }).items)
    t.eq({}, engine:complete({ text = "/set" }).items)
    t.eq(false, naive.slash.submit(1, "/only_colon"))
    t.eq(false, naive.slash.submit(1, "/quit"))
    t.eq(false, naive.slash.submit(1, "/set verbosity=compact"))
    t.eq(false, ran)
  end)

  t.it("requires no extra arguments for no-arg slash commands", function()
    local calls = 0
    local remove <close> = setmetatable({}, {
      __close = naive.slash.add("ping", function()
        calls = calls + 1
      end, "Ping"),
    })
    t.eq(false, naive.slash.submit(1, "/ping extra"))
    t.eq(0, calls)
    t.eq({ true, true }, { naive.slash.submit(1, "/ping") })
    t.eq(1, calls)
    t.eq({ true, true }, { naive.slash.submit(1, "/ping   ") })
    t.eq(2, calls)
  end)
end)
