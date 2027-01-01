local github = require("naive.github")
local schema = {
  type = "object", additionalProperties = false,
  properties = { url = { type = "string", description = "Full https://github.com/owner/repo/pull/number URL" } },
  required = { "url" },
}

naive.tools.register("link_pull_request", {
  description = "Link a GitHub pull request to this Naive session. Status is verified separately.",
  instructions = [[After creating or pushing to a GitHub pull request, immediately call link_pull_request with its full URL. Link each PR you worked on. Skip PRs mentioned only as context. Report linking failures.

For dependent GitHub PRs, prefer native stacks. Use gh stack link with the PR URLs from bottom to top, or gh stack submit for a locally tracked stack after checking which branches it will push. Keep independent PRs separate. If stacks are unavailable, chain the bases and report the fallback. Only merge on explicit request.]],
  annotations = { title = "Link pull request", read_only = false, destructive = false, idempotent = true, open_world = false },
  input_schema = schema,
  run = github.link,
})

naive.tools.register("unlink_pull_request", {
  description = "Stop tracking a GitHub pull request in this session when the user requests it.",
  annotations = { title = "Unlink pull request", read_only = false, destructive = true, idempotent = true, open_world = false },
  input_schema = schema,
  run = github.unlink,
})

naive.tools.register("list_links", {
  description = "List the current Naive session's links and their last known states.",
  annotations = { title = "List session links", read_only = true, destructive = false, idempotent = true, open_world = false },
  run = function(ctx, args)
    assert(next(args) == nil, "list_links takes no arguments")
    local links = {}
    for key, state in pairs(ctx.links) do
      if state ~= "unlinked" and key:sub(1, 6) ~= "naive:" then links[key] = state end
    end
    return { links = links }
  end,
})

naive.tools.register("rename_session", {
  description = "Rename this Naive session in the sidebar. Use it when the user asks, or when the work has moved on from what the title says.",
  annotations = { title = "Rename session", read_only = false, destructive = false, idempotent = true, open_world = false },
  input_schema = {
    type = "object", additionalProperties = false, required = { "title" },
    properties = { title = {
      type = "string", description = "A single line of up to 80 characters. Aim for 2 to 4 words in the user's language.",
    } },
  },
  run = function(ctx, args)
    for key in pairs(args) do assert(key == "title", "Only title is accepted") end
    return { title = naive.sessions.set_title(ctx.session, args.title) }
  end,
})

require("naive.defaults.session_tools")
require("naive.defaults.delegation_tools")
require("naive.defaults.import_tools")
require("naive.defaults.github_tools")
require("naive.defaults.panel_tools")
