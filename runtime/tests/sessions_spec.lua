local t = require("test")

t.describe("Session navigation", function()
  t.it("keeps the only session focused", function(app)
    app:open("/a")
    app:feed("]s")
    t.eq("/a", app:current().cwd)
    app:feed("[s")
    t.eq("/a", app:current().cwd)
  end)

  t.it("follows sidebar activity and nesting in both directions", function(app)
    app:restore { { updated_at = 10 }, {}, { parent = 1 }, {} }
    t.eq({ 1, 3, 4, 2 }, app:list_ids("sessions"))
    t.eq(4, app:current().id)

    for _, step in ipairs { { "[s", 3 }, { "[s", 1 }, { "[s", 2 }, { "]s", 1 }, { "]s", 3 } } do
      app:feed(step[1])
      t.eq(step[2], app:current().id)
    end
  end)

  t.it("leaves an active settled session and skips it on wraparound", function(app)
    app:restore { {}, {}, { stage = "settled" } }
    t.eq({ 2, 1, 0, 3 }, app:list_ids("sessions"))
    app:feed("[s")
    t.eq(1, app:current().id)
    app:feed("]s")
    t.eq(2, app:current().id)
  end)
end)
