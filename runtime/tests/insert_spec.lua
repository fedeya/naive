local t = require("test")

naive.keymap.set("n", "jk", function() naive.notify("normal") end)
naive.keymap.set("i", "jk", "<Esc>")
naive.keymap.set("i", "j", function() end)
naive.keymap.del("i", "j")

t.it("keeps insert mappings separate from normal mappings", function(app)
  app:open("/work")
  app:feed("jk")
  t.eq("normal", app:notice())
end)
