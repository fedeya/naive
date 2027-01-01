local agent_panels = require("naive.agent_panels")
local github = require("naive.github")
local pull_url = require("naive.github.api").pull_url

local function diff_uri(target)
  if not target or target == "unstaged" then
    return "diff://unstaged"
  end
  if target == "--staged" or target == "staged" then
    return "diff://staged"
  end
  assert(not target:find("%c"), "Invalid diff target")
  local encoded = target:gsub("([^%w%-%._~])", function(ch)
    return ("%%%02X"):format(ch:byte())
  end)
  return "diff://base/" .. encoded
end

local function pull_request_uri(ctx, target)
  assert(naive.g.github ~= false, "GitHub integration is disabled")
  local url = target
  if not url then
    local session = assert(naive.sessions.list({ id = ctx.session })[1], "Unknown session")
    local pulls = github.pull_requests(session)
    local active = {}
    for _, pull in ipairs(pulls) do
      if pull.state == "open" or pull.state == "linked" then
        active[#active + 1] = pull
      end
    end
    local candidates = #active > 0 and active or pulls
    assert(#candidates > 0, "No pull request is linked to this session. Pass the full GitHub PR URL as target.")
    assert(
      #candidates == 1,
      "Multiple pull requests are linked to this session. Pass the full GitHub PR URL as target."
    )
    url = candidates[1].url
  end
  local repo, number = url:gsub("/$", ""):match(pull_url)
  assert(repo and number, "Expected a full https://github.com/owner/repo/pull/number URL")
  return ("github://%s/pull/%s"):format(repo, number)
end

agent_panels.register("diff", {
  scheme = "diff",
  description = "Local Git diff for this session.",
  target = "Optional Git base ref (for example main) or --staged. Omit for uncommitted changes.",
  resolve = function(_, target)
    return diff_uri(target)
  end,
})

agent_panels.register("pull_request", {
  scheme = "github",
  description = "GitHub pull request review panel.",
  target = "Full https://github.com/owner/repo/pull/number URL. Optional when one PR is linked.",
  resolve = pull_request_uri,
})
