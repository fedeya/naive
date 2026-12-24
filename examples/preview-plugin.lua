-- Try this with scripts/preview --plugin examples/preview-plugin.lua filter beta
local preview = require("naive.preview")
preview.register("filter", { "query" }, "Filter the open picker.", function(app, args)
  app:type(args.query)
end)
