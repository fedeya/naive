local completion = require("naive.completion")
local references = require("naive.sources.references")
local github = require("naive.sources.github")

local M = { sources = { table.unpack(github.entries) } }
M.source = references("references", function() return M.sources end)

-- Keep the whole-draft helper available for custom composers.
local engine = completion.new({ sources = { M.source } })
function M.complete(text, session)
  return engine:provider({ session = session })(text)
end

return M
