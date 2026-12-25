local t = require("test")

t.describe("Lua assertions", function()
  t.it("reports the path and values of a nested difference", function()
    local ok, err = pcall(t.eq, { ids = { 1, 2 } }, { ids = { 1, 3 } })
    assert(not ok and err:find("value[ids][2]: expected 2, got 3", 1, true), err)
  end)

  t.it("distinguishes false from a missing field in either table", function()
    assert(not pcall(t.eq, { active = false }, {}))
    assert(not pcall(t.eq, {}, { active = false }))
  end)
end)

t.it("refreshes the sidebar when opening another project", function(app)
  app:open("/a")
  t.eq({ "project:/a", "section:/a:Idle", 1 }, app:list_ids("sessions"))
  app:open("/b")
  -- The project that you left folds away.
  t.eq({ "project:/a", "project:/b", "section:/b:Idle", 2 }, app:list_ids("sessions"))
end)
