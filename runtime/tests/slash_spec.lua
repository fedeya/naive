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

    t.eq("consume", naive.slash.submit(7, "/deploy prod"))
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

    t.eq(true, naive.slash.submit(1, "/env"))
    t.eq("", kept)
    t.eq("consume", naive.slash.submit(1, "/env prod"))
    t.eq("prod", kept)
  end)

  t.it("merges provider and session agent commands and lets them pass through on submit", function(app)
    app:open("/work")
    local session = assert(app:current())
    local provider = session.provider

    t.host.route("backend.signal", {
      backend = provider,
      data = {
        kind = "slash_commands",
        commands = {
          { name = "/compact", description = "Summarize\n  the conversation", argumentHint = "<focus>" },
          { name = "side", description = "Agent side should be shadowed by local /side" },
          { name = "review", description = "Review uncommitted changes" },
        },
      },
    })
    app:timers()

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
      source = provider,
    }, by_name.compact)
    t.eq("agent", by_name.review.kind)

    local engine = require("naive.completion").new { sources = { naive.slash.source } }
    local compact = engine:complete { text = "/comp", session = session }
    t.eq({
      label = "/compact",
      insert = "/compact ",
      detail = "Summarize the conversation",
      source = "slash",
    }, compact.items[1])
    local review = engine:complete { text = "/rev", session = session }
    t.eq({
      label = "/review",
      insert = "/review",
      detail = "Review uncommitted changes",
      source = "slash",
    }, review.items[1])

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

    local other = { id = session.id, uuid = session.uuid, provider = "other-agent" }
    local switched = {}
    for _, entry in ipairs(naive.slash.list(other)) do
      switched[entry.name] = entry
    end
    t.eq(nil, switched["project-check"])
    t.eq("local", switched.side.kind)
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
    t.eq("consume", naive.slash.submit(1, "/ping"))
    t.eq(1, calls)
    t.eq("consume", naive.slash.submit(1, "/ping   "))
    t.eq(2, calls)
  end)
end)
