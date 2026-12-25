local github = require("naive.github")
local schema = {
  type = "object", additionalProperties = false,
  properties = { url = { type = "string", description = "Full https://github.com/owner/repo/pull/number URL" } },
  required = { "url" },
}

naive.tools.register("link_pull_request", {
  description = "Link a GitHub pull request to this Naive session. Status is verified separately.",
  instructions = [[After creating or pushing to a GitHub pull request, immediately call link_pull_request with its full URL. Link each PR you worked on. Skip PRs mentioned only as context. Report linking failures.]],
  input_schema = schema,
  run = github.link,
})

naive.tools.register("unlink_pull_request", {
  description = "Stop tracking a GitHub pull request in this session when the user requests it.",
  input_schema = schema,
  run = github.unlink,
})

naive.tools.register("list_links", {
  description = "List the current Naive session's links and their last known states.",
  run = function(ctx, args)
    assert(next(args) == nil, "list_links takes no arguments")
    local links = {}
    for key, state in pairs(ctx.links) do
      -- Bundled plugins keep their own state under naive:.
      if state ~= "unlinked" and key:sub(1, 6) ~= "naive:" then links[key] = state end
    end
    return { links = links }
  end,
})

require("naive.defaults.session_tools")
require("naive.defaults.delegation_tools")
require("naive.defaults.import_tools")
require("naive.defaults.help_tools")
