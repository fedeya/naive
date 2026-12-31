local t = require("test")

local function setup_text(app)
  for _, pane in ipairs(app:panes(90, 20)) do
    if pane.rows then
      for _, row in ipairs(pane.rows) do
        if row.item == "setup" then
          local lines = {}
          for _, entry in ipairs(pane.rows) do
            lines[#lines + 1] = entry.text
          end
          return table.concat(lines, "\n")
        end
      end
    end
  end
  return nil
end

t.describe("Session setup view in Lua", function()
  t.it("renders deferred, running, and failed setup states and retries failed setup on Enter", function(app)
    local checkouts = require("naive.checkouts")
    local attempts = 0
    checkouts.create = function(_, _, report)
      attempts = attempts + 1
      report("Preparing checkout " .. attempts)
    end

    app:open_deferred("/work")
    local deferred = setup_text(app)
    assert(deferred and deferred:find("This session has no working directory yet.", 1, true), tostring(deferred))
    assert(deferred:find("Run :here to work in the project directory instead.", 1, true), tostring(deferred))
    t.eq("deferred", app:current().setup.state)
    t.eq("new", app:current().status)

    app:focus_transcript()
    app:draft("Fix the bug")
    app:doc_enter()
    t.eq("deferred", app:current().setup.state)
    t.eq(0, attempts)

    assert(app:begin_setup("Creating\tworktree"))
    local running = setup_text(app)
    assert(running and running:find("◌ Preparing this session · ", 1, true), tostring(running))
    assert(running:find("Creating worktree", 1, true), tostring(running))
    assert(running:find("You can write your message meanwhile.", 1, true), tostring(running))
    t.eq("running", app:current().setup.state)
    t.eq("preparing", app:current().status)

    app:fail_setup("branch already exists")
    local failed = setup_text(app)
    assert(failed and failed:find("! Could not prepare this session", 1, true), tostring(failed))
    assert(failed:find("branch already exists", 1, true), tostring(failed))
    assert(failed:find("Press Enter to try again", 1, true), tostring(failed))
    t.eq("failed", app:current().setup.state)
    t.eq("error", app:current().status)

    app:focus_transcript()
    app:doc_enter()
    t.eq("running", app:current().setup.state)
    t.eq("preparing", app:current().status)
    t.eq(1, attempts)
  end)
end)
