local t = require("test")

naive.commands.add("greet", function() naive.notify("hello") end)
naive.commands.add("broken", function() error("command failed") end)
naive.commands.add("s", function() end)

local function completions(app, text)
  if text then app:draft(text) end
  for _, pane in ipairs(app:panes(100, 24)) do
    if pane.prompt then return pane.completions end
  end
  error("missing composer")
end

t.describe("Slash commands", function()
  t.it("suggests side questions first and prefers exact command names", function(app)
    app:open("/work")
    t.eq("/side ", completions(app, "/")[1])
    t.eq("/s", completions(app, "/s")[1])
    t.eq({ "/side " }, completions(app, "/si"))
    t.eq({ "/greet" }, completions(app, "/gre"))
    for _, text in ipairs { "/side question", "see /si", "/tmp/file", "/sideways", "/si\nmore" } do
      t.eq({}, completions(app, text))
    end
  end)

  t.it("clears the draft after a registered command succeeds", function(app)
    app:open("/work")
    app:draft("/greet")
    app:submit()
    t.eq("hello", app:notice())
    t.eq(false, app:current().has_draft)
  end)

  t.it("preserves the draft when the command fails", function(app)
    app:open("/work")
    app:draft("/broken")
    local ok, err = pcall(function() app:submit() end)
    assert(not ok and tostring(err):find("command failed"), tostring(err))
    t.eq("/broken", app:current().preview)
  end)

  t.it("completes settings and applies verbosity without an agent catalog", function(app)
    app:open("/work")
    t.eq("/set ", completions(app, "/set")[1])
    app:submit()
    t.eq({ "/set verbosity=" }, completions(app))
    t.eq({ "/set verbosity=compact" }, completions(app, "/set verbosity=c"))
    app:draft("/set verbosity=compact")
    app:submit()
    t.eq(naive.transcript.views.compact, naive.transcript.render)
    t.eq(false, app:current().has_draft)
  end)
end)
