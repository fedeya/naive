local t = require("test")
require("naive.dev").setup("/work/naive", nil, { lua = true })

t.it("passes code as one argument only in the opted-in checkout", function(app)
  app:open("/work/other")
  local args = { code = "--config unexpected\nreturn 1" }
  assert(not pcall(naive.tools.call, app:current(), nil, "dev_lua", args))
  app:open("/work/naive")
  t.eq({ "lua", "--", args.code }, naive.tools.call(app:current(), nil, "dev_lua", args))
  assert(not pcall(naive.tools.call, app:current(), nil, "dev_lua", { code = 1 }))
end)
