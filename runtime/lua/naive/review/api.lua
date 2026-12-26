local M = {}
-- A link can target a different repository from the active checkout.
local function run(argv, done, payload, retry)
  naive.system(argv, {
    stdin = payload and naive.json.encode(payload),
    cwd = "/", timeout = 30000, env = { GH_PROMPT_DISABLED = "1", GH_HOST = "github.com" },
  }, function(result)
    if result.error or result.code ~= 0 then
      local reason = result.error or result.stderr
      if retry and reason:find("TLS handshake timeout", 1, true) then
        return naive.defer(1000, function() run(argv, done, payload) end)
      end
      return done(nil, result.error or result.stderr:match("[^\r\n]+") or "GitHub request failed")
    end
    local data = naive.json.decode(result.stdout)
    if type(data) ~= "table" then return done(nil, "Invalid GitHub response") end
    done(data)
  end)
end

-- Only GETs and GraphQL queries can be replayed safely.
local function get(path, done, ...)
  run({ "gh", "api", path, ... }, done, nil, true)
end

local function endpoint(pr, resource)
  return "repos/" .. pr.repo .. "/pulls/" .. pr.number .. "/" .. resource
end

function M.files(pr, done)
  get(endpoint(pr, "files") .. "?per_page=100", function(pages, err)
    if err then return done(nil, err) end
    local items = {}
    for _, page in ipairs(pages) do
      for _, item in ipairs(page) do items[#items + 1] = item end
    end
    done(items)
  end, "--paginate", "--slurp")
end

local function graphql(query, variables, done)
  run({ "gh", "api", "graphql", "--input", "-" }, function(result, err)
    if err then return done(nil, err) end
    if result.errors or type(result.data) ~= "table" then return done(nil, "GitHub query failed") end
    done(result.data)
  end, { query = query, variables = variables }, query:match("^%s*query") ~= nil)
end

local activity = [[
  query PullRequestActivity($owner:String!, $name:String!, $number:Int!) {
    viewer { login }
    repository(owner:$owner, name:$name) {
      pullRequest(number:$number) {
        state mergeable headRefOid
        comments(last:30) { nodes { author { login } authorAssociation createdAt body url } }
        reviews(last:20) { nodes {
          author { login } authorAssociation submittedAt state body url
          comments(first:20) { nodes { path line body } }
        } }
        commits(last:1) { nodes { commit { oid statusCheckRollup { state
          contexts(first:100) { totalCount nodes { ...check } } rest: contexts(last:100) { nodes { ...check } }
        } } } }
      }
    }
  }
  fragment check on StatusCheckRollupContext {
    ... on CheckRun { name conclusion url: detailsUrl }
    ... on StatusContext { name: context conclusion: state url: targetUrl }
  }
]]

---The latest checks, comments and reviews in one small request, to ask often.
---GitHub lists at most 100 checks at once, so take them from both ends. With
---fewer than 200, `contexts` and `rest` share some.
function M.activity(pr, done)
  local owner, name = pr.repo:match("^([^/]+)/(.+)$")
  graphql(activity, { owner = owner, name = name, number = tonumber(pr.number) }, function(data, err)
    if err then return done(nil, err) end
    local pull = type(data.repository) == "table" and data.repository.pullRequest
    if type(pull) ~= "table" or type(pull.headRefOid) ~= "string" then return done(nil, "Incomplete GitHub response") end
    done(pull, nil, type(data.viewer) == "table" and data.viewer.login or nil)
  end)
end

-- Request GitHub's rendered bodies and retain Markdown for bot reports and fallback.
local membership = [[
  stack {
    number baseRefName size
    entries(first:100) { nodes { position pullRequest {
      number title state isDraft mergeable headRefOid baseRefOid baseRefName
    } } }
  }
]]

local overview = [[
  query ReviewOverview($owner:String!, $name:String!, $number:Int!,
    $comments:String, $reviews:String, $checks:String,
    $withComments:Boolean!, $withReviews:Boolean!, $withChecks:Boolean!) {
    repository(owner:$owner, name:$name) {
      pullRequest(number:$number) {
        id viewerCanUpdateBranch
        ]] .. membership .. [[
        title state isDraft author { login } body bodyHTML
        headRefName baseRefName headRefOid baseRefOid additions deletions changedFiles reviewDecision
        mergeable isCrossRepository
        comments(first:100, after:$comments) @include(if:$withComments) {
          pageInfo { hasNextPage endCursor }
          nodes { id author { login } body bodyHTML createdAt }
        }
        reviews(first:100, after:$reviews) @include(if:$withReviews) {
          pageInfo { hasNextPage endCursor }
          nodes { id author { login } body bodyHTML submittedAt state }
        }
        commits(last:1) @include(if:$withChecks) {
          nodes { commit { statusCheckRollup { contexts(first:100, after:$checks) {
            pageInfo { hasNextPage endCursor }
            nodes {
              ... on CheckRun {
                name status conclusion startedAt completedAt detailsUrl
                checkSuite { status conclusion workflowRun { id runNumber workflow { name } } }
              }
              ... on StatusContext { context state }
            }
          } } } }
        }
      }
    }
  }
]]

local function variables(pr)
  local owner, name = pr.repo:match("^([^/]+)/(.+)$")
  return { owner = owner, name = name, number = tonumber(pr.number) }
end

local function valid_page(page)
  if type(page) ~= "table" or type(page.nodes) ~= "table" or type(page.pageInfo) ~= "table" then return false end
  local info = page.pageInfo
  return info.hasNextPage == false or (info.hasNextPage == true and type(info.endCursor) == "string")
end

function M.commits(pr, done)
  local vars, items = variables(pr), {}
  local head, base = pr.data.headRefOid, pr.data.baseRefOid
  local function page()
    graphql([[
      query ReviewCommits($owner:String!, $name:String!, $number:Int!, $after:String) {
        repository(owner:$owner, name:$name) {
          pullRequest(number:$number) {
            headRefOid baseRefOid
            commits(first:100, after:$after) {
              pageInfo { hasNextPage endCursor }
              nodes { commit { oid messageHeadline author { name } } }
            }
          }
        }
      }
    ]], vars, function(data, err)
      if err then return done(nil, err) end
      local pull = type(data.repository) == "table" and data.repository.pullRequest
      if type(pull) ~= "table" or not valid_page(pull.commits) then return done(nil, "Incomplete commit list") end
      if pull.headRefOid ~= head or pull.baseRefOid ~= base then return done(nil, "PR changed · refresh") end
      for _, node in ipairs(pull.commits.nodes) do items[#items + 1] = node.commit end
      if not pull.commits.pageInfo.hasNextPage then return done(items) end
      vars.after = pull.commits.pageInfo.endCursor
      page()
    end)
  end
  page()
end

function M.patch(pr, oid, done)
  local path = "repos/" .. pr.repo .. "/commits/" .. oid .. "?per_page=100"
  get(path, function(pages, err)
    if err then return done(nil, err) end
    local files = {}
    for _, page in ipairs(pages) do
      if page.sha ~= oid or type(page.files) ~= "table" then return done(nil, "Incomplete commit diff") end
      for _, file in ipairs(page.files) do files[#files + 1] = file end
    end
    done(files)
  end, "--paginate", "--slurp")
end

function M.read(pr, done)
  local vars = variables(pr)
  local snapshot
  vars.withComments, vars.withReviews, vars.withChecks = true, true, true
  local function collect(connection, items, cursor, flag)
    if not vars[flag] then return true end
    if not valid_page(connection) then return false end
    for _, item in ipairs(connection.nodes) do
      if type(item) == "table" then items[#items + 1] = item end
    end
    vars[flag] = connection.pageInfo.hasNextPage
    vars[cursor] = vars[flag] and connection.pageInfo.endCursor or nil
    return true
  end
  local function page()
    graphql(overview, vars, function(data, err)
      if err then return done(nil, err) end
      local pull = type(data.repository) == "table" and data.repository.pullRequest
      if type(pull) ~= "table" or type(pull.headRefOid) ~= "string" or not pull.state or not pull.changedFiles then
        return done(nil, "Incomplete GitHub response")
      end
      if snapshot and snapshot.headRefOid ~= pull.headRefOid then return done(nil, "PR changed · refresh") end
      local comments, reviews, commits = pull.comments, pull.reviews, pull.commits
      if not snapshot then
        snapshot = pull
        snapshot.comments, snapshot.reviews, snapshot.commits, snapshot.statusCheckRollup = {}, {}, nil, {}
      end
      if not collect(comments, snapshot.comments, "comments", "withComments")
        or not collect(reviews, snapshot.reviews, "reviews", "withReviews") then
        return done(nil, "Incomplete GitHub response")
      end
      if vars.withChecks then
        if type(commits) ~= "table" or type(commits.nodes) ~= "table" then
          return done(nil, "Incomplete GitHub response")
        end
        local tip = commits.nodes[1]
        local rollup = type(tip) == "table" and type(tip.commit) == "table" and tip.commit.statusCheckRollup
        if type(rollup) == "table" then
          if not collect(rollup.contexts, snapshot.statusCheckRollup, "checks", "withChecks") then
            return done(nil, "Incomplete GitHub response")
          end
        else vars.withChecks = false end
      end
      if vars.withComments or vars.withReviews or vars.withChecks then return page() end
      done(snapshot)
    end)
  end
  page()
end

local comments = [[
  pageInfo { hasNextPage endCursor }
  nodes { id author { login } body bodyHTML createdAt }
]]
local threads = [[
  query($owner:String!, $name:String!, $number:Int!, $after:String) {
    repository(owner:$owner, name:$name) {
      pullRequest(number:$number) {
        headRefOid
        reviewThreads(first:50, after:$after) {
          pageInfo { hasNextPage endCursor }
          nodes {
            id path line startLine originalLine diffSide isResolved isOutdated viewerCanReply
            comments(first:30) { ]] .. comments .. [[ }
          }
        }
      }
    }
  }
]]
local replies = [[
  query($id:ID!, $after:String!) {
    node(id:$id) {
      ... on PullRequestReviewThread { comments(first:100, after:$after) { ]] .. comments .. [[ } }
    }
  }
]]

-- Each nested comments connection has its own cursor. Publish the snapshot
-- only after both levels have finished, keeping the previous one on error.
function M.threads(pr, done)
  local vars = variables(pr)
  local result, sha = {}, pr.data.headRefOid
  local function page(after)
    vars.after = after
    graphql(threads, vars, function(data, err)
      if err then return done(nil, err) end
      local pull = type(data.repository) == "table" and data.repository.pullRequest
      if type(pull) ~= "table" or pull.headRefOid ~= sha then return done(nil, "PR changed · refresh") end
      local batch = pull.reviewThreads
      if not valid_page(batch) then return done(nil, "Incomplete thread list") end
      local function collect(i)
        local thread = batch.nodes[i]
        if not thread then
          if batch.pageInfo.hasNextPage then return page(batch.pageInfo.endCursor) end
          return done(result)
        end
        if type(thread) ~= "table" or not valid_page(thread.comments) then return done(nil, "Incomplete thread") end
        local info = thread.comments.pageInfo
        if info.hasNextPage then
          return graphql(replies, { id = thread.id, after = info.endCursor }, function(next_page, reason)
            if reason then return done(nil, reason) end
            if type(next_page.node) ~= "table" then return done(nil, "Thread no longer available") end
            local more = next_page.node.comments
            if not valid_page(more) then return done(nil, "Incomplete thread") end
            for _, comment in ipairs(more.nodes) do table.insert(thread.comments.nodes, comment) end
            thread.comments.pageInfo = more.pageInfo
            collect(i)
          end)
        end
        result[#result + 1] = thread
        collect(i + 1)
      end
      collect(1)
    end)
  end
  page()
end

-- A branch walk can find siblings, forks and unrelated PRs. Only GitHub
-- membership and positions can authorize a prefix for an atomic merge.
local function native(stack, number)
  if type(stack) ~= "table" then return end
  if type(stack.entries) ~= "table" or type(stack.entries.nodes) ~= "table" or not stack.number then
    return nil, "Incomplete GitHub stack"
  end
  local entries, current = {}, false
  for _, node in ipairs(stack.entries.nodes) do
    local entry = type(node) == "table" and node.pullRequest
    if type(entry) ~= "table" or type(entry.headRefOid) ~= "string" or type(node.position) ~= "number"
      or entries[node.position] then return nil, "Stack member unavailable" end
    entry.current = entry.number == number
    current = current or entry.current
    entries[node.position] = entry
  end
  if not current or #entries ~= stack.size then return nil, "Incomplete GitHub stack" end
  for i = 1, stack.size do
    if not entries[i] then return nil, "Missing stack position" end
  end
  return { number = stack.number, base = stack.baseRefName, entries = entries }
end

function M.update(payload, done)
  graphql([[
    mutation($input:UpdatePullRequestBranchInput!) {
      updatePullRequestBranch(input:$input) { pullRequest { id } }
    }
  ]], { input = payload }, function(data, err)
    if err then return done(err) end
    local update = data.updatePullRequestBranch
    if type(update) ~= "table" or type(update.pullRequest) ~= "table" then return done("Update failed") end
    done()
  end)
end

local function merge_prefix(pr, target, method, done)
  local path = endpoint({ repo = pr.repo, number = target.number }, "merge-async")
  local attempts, uuid = 0, nil
  local function result(reply, err)
    if err then return done(err) end
    if reply.status == "merged" then return done(nil, "Stack merged") end
    if reply.status == "enqueued" then return done(nil, "Stack added to merge queue") end
    local details = type(reply.details) == "table" and reply.details or {}
    if reply.status ~= "pending" then return done(details.message or "Stack merge failed") end
    uuid = uuid or details.uuid
    if attempts >= 90 or type(uuid) ~= "string" or not uuid:match("^[%x%-]+$") then
      return done("Merge pending · check GitHub")
    end
    attempts = attempts + 1
    naive.defer(2000, function() get(path .. "/" .. uuid, result) end)
  end
  run({ "gh", "api", path, "-X", "PUT", "--input", "-" }, result, { sha = target.headRefOid, merge_method = method })
end

function M.merge_stack(pr, payload, done)
  local reviewed, count = payload.stack, payload.count
  local target = reviewed.entries[count]
  local vars = variables(pr)
  vars.number = target.number
  -- GitHub pins the top SHA. Recheck every dependency before submitting.
  graphql([[
    query ReviewMerge($owner:String!, $name:String!, $number:Int!) {
      repository(owner:$owner, name:$name) { pullRequest(number:$number) { ]] .. membership .. [[ } }
    }
  ]], vars, function(data, err)
    if err then return done(err) end
    local pull = type(data.repository) == "table" and data.repository.pullRequest
    local live = type(pull) == "table" and native(pull.stack, target.number)
    local changed = "Stack changed · review it again"
    if not live or live.number ~= reviewed.number or live.base ~= reviewed.base then return done(changed) end
    for i = 1, count do
      local a, b = reviewed.entries[i], live.entries[i]
      if not b or b.number ~= a.number or b.headRefOid ~= a.headRefOid or b.baseRefOid ~= a.baseRefOid
        or b.baseRefName ~= a.baseRefName or b.state ~= "OPEN" or b.isDraft or b.mergeable == "CONFLICTING" then
        return done(changed)
      end
    end
    merge_prefix(pr, target, payload.method, done)
  end)
end

-- Each pull request names the branch it lands on, so a stack is a chain of
-- open pull requests through those branches. GitHub's own stacks use the same
-- chain, and so do the ones made by hand or by another tool.
local member = "number title isDraft mergeable headRefName baseRefName isCrossRepository"
local stack = [[
  query ReviewStack($owner:String!, $name:String!, $below:String!, $above:String!,
    $down:Boolean!, $up:Boolean!) {
    repository(owner:$owner, name:$name) {
      defaultBranchRef { name }
      below: pullRequests(headRefName:$below, states:OPEN, first:10) @include(if:$down) {
        nodes { ]] .. member .. [[ }
      }
      above: pullRequests(baseRefName:$above, states:OPEN, first:20) @include(if:$up) {
        nodes { ]] .. member .. [[ }
      }
    }
  }
]]
local stack_limit = 12

-- Walk down to the pull request that lands first, then up through the ones
-- that depend on this one. `entries` reads in the order they can merge.
function M.stack(pr, done)
  local data = pr.data
  local vars = variables(pr)
  if type(data.stack) == "table" then return done(native(data.stack, vars.number)) end
  local number = vars.number
  vars.number = nil
  local entries, seen = { {
    number = number, title = data.title, isDraft = data.isDraft, mergeable = data.mergeable, current = true,
  } }, { [number] = true }
  local result = { base = data.baseRefName, entries = entries }
  -- A fork keeps its head branch elsewhere, so nothing here can build on it.
  local below, above = data.baseRefName, { not data.isCrossRepository and data.headRefName or nil }
  local function walk()
    local head = table.remove(above, 1)
    if not below and not head then return done(result) end
    if #entries >= stack_limit then
      result.more = true
      return done(result)
    end
    vars.below, vars.down, vars.above, vars.up = below or "", below ~= nil, head or "", head ~= nil
    graphql(stack, vars, function(reply, err)
      if err then return done(nil, err) end
      local repo = reply.repository
      if type(repo) ~= "table" then return done(nil, "Incomplete GitHub response") end
      local trunk = type(repo.defaultBranchRef) == "table" and repo.defaultBranchRef.name
      local function members(connection, branch)
        local found = {}
        -- Stacks end at the default branch, even when it has a pull request of its own.
        if branch == trunk or type(connection) ~= "table" or type(connection.nodes) ~= "table" then return found end
        for _, item in ipairs(connection.nodes) do
          if type(item) == "table" and type(item.number) == "number" and not seen[item.number] then
            found[#found + 1] = item
          end
        end
        table.sort(found, function(a, b) return a.number < b.number end)
        return found
      end
      local parent
      -- A fork's branch can share the name of the base without being it.
      for _, item in ipairs(members(repo.below, below)) do
        if not item.isCrossRepository then parent = item break end
      end
      below = nil
      if parent then
        seen[parent.number] = true
        table.insert(entries, 1, parent)
        result.base = parent.baseRefName
        if parent.baseRefName ~= trunk then below = parent.baseRefName end
      end
      for _, child in ipairs(members(repo.above, head)) do
        if #entries >= stack_limit then
          result.more = true
          break
        end
        seen[child.number] = true
        entries[#entries + 1] = child
        if not child.isCrossRepository then above[#above + 1] = child.headRefName end
      end
      walk()
    end)
  end
  walk()
end

function M.reply(id, body, done)
  graphql([[
    mutation($id:ID!, $body:String!) {
      addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id, body:$body}) {
        comment { id }
      }
    }
  ]], { id = id, body = body }, function(data, err)
    if err then return done(err) end
    local reply = data.addPullRequestReviewThreadReply
    if type(reply) ~= "table" or type(reply.comment) ~= "table" then return done("Reply failed") end
    done()
  end)
end

-- Keep the user's text out of process arguments and gh field expansion.
function M.write(pr, action, payload, done)
  local path = endpoint(pr, action)
  if action == "comments" then
    path = "repos/" .. pr.repo .. "/issues/" .. pr.number .. "/comments"
  end
  local method = action == "merge" and "PUT" or "POST"
  run({ "gh", "api", path, "-X", method, "--input", "-" }, function(result, err)
    if err then return done(err) end
    if action == "merge" and result.merged ~= true then
      return done(result.message or "GitHub declined the merge")
    end
    done()
  end, payload)
end

return M
