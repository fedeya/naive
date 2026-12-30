local graphql = require("naive.github.http").graphql
local M = {}
M.merged = naive.stream.new({ name = "github.merged", deferred = true })

M.pull_url = "^https://github%.com/([%w_.-]+/[%w_.-]+)/pull/(%d+)$"

function M.repository(remote)
  local url = remote:lower():gsub("/$", ""):gsub("%.git$", "")
  local path = url:match("^https://github%.com/(.+)$")
    or url:match("^git@github%.com:(.+)$")
    or url:match("^ssh://git@github%.com/(.+)$")
  return path and path:match("^[%w_.-]+/[%w_.-]+$")
end

local function query(repo, document, vars, done)
  vars.owner, vars.name = repo:match("^([^/]+)/(.+)$")
  graphql(document, vars, function(data, err)
    if err then return done(nil, err) end
    if type(data.repository) ~= "table" then return done(nil, "GitHub repository unavailable") end
    done(data.repository)
  end)
end

function M.pull(url, done)
  local repo, number = url:match(M.pull_url)
  if not repo then return done(nil, "Invalid pull request") end
  query(repo, [[
    query LinkedPullRequest($owner:String!, $name:String!, $number:Int!) {
      repository(owner:$owner, name:$name) {
        pullRequest(number:$number) { state mergeable }
      }
    }
  ]], { number = tonumber(number) }, function(result, err)
    local pull = result and result.pullRequest
    local state = type(pull) == "table" and pull.state
    if state ~= "OPEN" and state ~= "MERGED" and state ~= "CLOSED" then
      return done(nil, err or "Pull request unavailable")
    end
    done(pull)
  end)
end

local function list(repo, document, vars, done)
  query(repo, document, vars, function(result, err)
    local items = result and result.items
    if type(items) ~= "table" or type(items.nodes) ~= "table" then
      return done(nil, err or "Incomplete GitHub response")
    end
    for _, node in ipairs(items.nodes) do
      if type(node) ~= "table" or type(node.url) ~= "string" then
        return done(nil, "Incomplete GitHub response")
      end
    end
    done(items.nodes)
  end)
end

function M.branch(repo, branch, done)
  list(repo, [[
    query BranchPullRequests($owner:String!, $name:String!, $branch:String!) {
      repository(owner:$owner, name:$name) {
        items:pullRequests(headRefName:$branch, first:50, orderBy:{field:CREATED_AT, direction:DESC}) {
          nodes { url state headRefName isCrossRepository mergeable }
        }
      }
    }
  ]], { branch = branch }, done)
end

function M.references(repo, kind, done)
  local field = kind == "pr" and "pullRequests" or "issues"
  list(repo, [[
    query OpenReferences($owner:String!, $name:String!) {
      repository(owner:$owner, name:$name) {
        items:]] .. field .. [[(states:OPEN, first:100, orderBy:{field:CREATED_AT, direction:DESC}) {
          nodes { number title url }
        }
      }
    }
  ]], {}, done)
end

return M
