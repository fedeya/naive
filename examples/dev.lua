-- Start with scripts/dev --config examples/dev.lua in a trusted checkout.
local root = assert(os.getenv("NAIVE_DEV_ROOT"), "Launch with scripts/dev")
require("naive.dev").setup(root, nil, { lua = os.getenv("NAIVE_DEV_LUA") == "1" })
require("naive.projects").sources = { function(done) done({ root }) end }
