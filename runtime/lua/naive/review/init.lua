local ui = require("naive.ui")
local api = require("naive.review.api")
local checks = require("naive.review.checks")
local document = require("naive.review.document")
local drafts = require("naive.review.drafts")
local bind
local diff = require("naive.review.diff")
local dialogs = require("naive.review.dialogs")
local images = require("naive.review.images")
local markdown = require("naive.markdown")
local order = require("naive.review.order")
local render = require("naive.diff.render")
local sections = require("naive.review.sections")
local M = {}
M.register_section = sections.register
M.invalidate_section = sections.invalidate
local resources, windows = naive.resources, naive.windows
local tabs = {
  { name = "Overview", key = "gb", short = "PR" },
  { name = "Diff", key = "gd", short = "Diff" },
  { name = "Comments", key = "gc", short = "Chat" },
  { name = "Checks", key = "gs", short = "CI" },
  { name = "Commits", key = "gh", short = "Log" },
}

local review_kind = {}

local function current()
  local first
  for _, win in ipairs(windows.list()) do
    if win.visible and win.state and win.state.kind == review_kind then
      if win.focused then return win.state end
      first = first or win.state
    end
  end
  return first
end

local function active(view)
  return windows.visible(view.id) and resources.states(view.resource)[view.id] == view
end

local function overview_active(model)
  if not model.resource then return false end
  for id, view in pairs(resources.states(model.resource)) do
    if windows.visible(id) and (view.tab or model.tab) == "Overview" then return true end
  end
  return false
end

local function conflicting(pr)
  return pr.data and pr.data.state == "OPEN" and pr.data.mergeable == "CONFLICTING"
end

local function branch_action(pr)
  if not pr.data or pr.data.state ~= "OPEN" or pr.error or pr.writing then return end
  if conflicting(pr) then return "fix" end
  if pr.data.viewerCanUpdateBranch then return "update" end
end

local function equal_values(a, b)
  if a == b then return true end
  if type(a) ~= "table" or type(b) ~= "table" then return false end
  for k, v in pairs(a) do if not equal_values(v, b[k]) then return false end end
  for k in pairs(b) do if a[k] == nil then return false end end
  return true
end

local function load(pr, resource)
  if not pr.data or pr.pending[resource] then return end
  if pr[resource] and not pr.due[resource] then return end
  local request = {}
  pr.pending[resource] = request
  api[resource](pr, function(items, err)
    if pr.scope.closed or pr.pending[resource] ~= request then return end
    pr.pending[resource], pr.due[resource] = nil, nil
    if resource == "stack" then pr.stack_at = os.time() end
    local unchanged = equal_values(items or pr[resource], pr[resource])
    if pr.errors[resource] == err and unchanged then
      if request.resume then request.resume() end
      return
    end
    if resource == "threads" and items then
      local count = 0
      for _, thread in ipairs(items) do
        if not thread.isResolved and not thread.isOutdated then count = count + 1 end
      end
      pr.open_threads = count
    end
    if resource == "files" and items then
      diff.index(items, pr.previous_files)
      pr.previous_files = nil
    end
    pr[resource], pr.errors[resource] = items or pr[resource], err
    if overview_active(pr) then sections.sync(pr, load) end
    pr.publish()
    if request.resume then request.resume() end
  end)
end

local function details(pr)
  if pr.tab == "Comments" or pr.tab == "Diff" then load(pr.model, "files") end
  if pr.tab == "Commits" then load(pr.model, "commits") end
  if pr.tab == "Overview" then
    load(pr.model, "stack")
    sections.sync(pr.model, load)
  end
  load(pr.model, "threads")
end

local overview_fields = {
  "createdAt", "updatedAt", "mergedAt", "closedAt",
  "title", "author", "body", "bodyHTML", "state", "viewerCanUpdateBranch", "mergeable",
  "reviewDecision", "changedFiles", "additions", "deletions", "stack",
}

local function projections(model)
  local snapshot = naive.state.atom({})
  local function select_fields(fields, sources)
    return naive.state.computed(function()
      local source = snapshot:get()
      local data = source.data
      if not data then return source.error end
      local values = {
        head = data.headRefOid, base = data.baseRefOid, from = data.headRefName, to = data.baseRefName,
      }
      for _, key in ipairs(fields) do values[key] = data[key] end
      for _, key in ipairs(sources) do values[key] = source[key] end
      return values
    end, { equals = equal_values })
  end
  local stats = { "changedFiles", "additions", "deletions" }
  local inputs = {
    Overview = select_fields(overview_fields, { "stack", "stack_error", "branch_action", "section_version" }),
    Comments = select_fields({ "comments", "reviews", "reviewDecision" }, { "threads", "threads_error" }),
    Diff = select_fields(stats, { "files", "files_error", "inline" }),
    Reading = select_fields(stats, { "files", "files_error", "inline", "steps" }),
    Commits = select_fields({}, { "commits", "commits_error", "patch_version" }),
    Checks = select_fields({ "statusCheckRollup", "checkState" }, {}),
  }
  model.inputs = inputs
  model.snapshot = snapshot
  model.publish = function()
    if model.scope.closed then return end
    model.branch_action = branch_action(model)
    snapshot:set {
      data = model.data, error = model.error, branch_action = model.branch_action,
      stack = model.stack, stack_error = model.errors.stack,
      section_version = model.section_version,
      files = model.files, files_error = model.errors.files,
      threads = model.threads, threads_error = model.errors.threads,
      inline = model.threads and #model.threads > 0 and model.threads or nil,
      steps = model.guide and model.guide.steps,
      commits = model.commits, commits_error = model.errors.commits, patch_version = model.patch_version,
    }
  end
  model.scope:watch(snapshot, function()
    for key, doc in pairs(model.documents) do
      if doc.input ~= inputs[key]:get() then model.documents[key] = nil end
    end
    document.get(model)
    for _, view in pairs(resources.states(model.resource)) do
      if view.model then document.get(view) end
    end
  end)
end

local function mergeable(pr)
  local data = pr.data
  return data and data.state == "OPEN" and not data.isDraft and not pr.error
    and not pr.writing and type(data.headRefOid) == "string" and data.headRefOid ~= ""
end

local sign_in = "Sign in to GitHub with gh auth login"

local function post(view, draft)
  local pr = view.model
  if pr.scope.closed or not active(view) or pr.writing or pr.loading or pr.error or not drafts.valid(view, draft) then
    return drafts.reject(draft, "PR refreshing or destination changed")
  end
  pr.writing, pr.message = draft.thread and "reply" or "comments", nil
  pr.publish()
  local owner = setmetatable({ model = pr, view = view }, { __mode = "v" })
  local finished = false
  local function finish(err, cancelled)
    if finished then return end
    finished = true
    if err then
      local reason = err == sign_in and sign_in or "Delivery unconfirmed · check GitHub"
      drafts.reject(draft, cancelled and "Thread unavailable" or reason)
    else
      drafts.posted(draft)
      naive.notify(draft.repo .. " #" .. draft.number .. " · " .. draft.kind .. " posted")
    end
    local model, origin = owner.model, owner.view
    if not model or model.scope.closed then return end
    model.writing = nil
    model.publish()
    if not err and draft.thread and origin and active(origin) then
      origin.navigation[model.buffers[draft.projection]] = { folds = { [draft.fold] = false } }
    end
    if not cancelled or model.expired then model.expire() end
  end
  if not draft.thread then return api.write(pr, "comments", { body = draft.body }, finish) end
  local pending = pr.pending.threads
  if not pending then return api.reply(draft.thread.id, draft.body, finish) end
  naive.notify("Validating reply against incoming threads…")
  pending.resume = function()
    pending.resume = nil
    if pr.scope.closed then return finish(true, true) end
    naive.defer(0, function()
      if pr.scope.closed or not active(view) or not drafts.valid(view, draft) then return finish(true, true) end
      api.reply(draft.thread.id, draft.body, finish)
    end)
  end
end

local function perform(pr, action, payload)
  pr.writing, pr.message = action, nil
  pr.publish()
  local function finish(err, status)
    pr.writing = nil
    local success = {
      update = "Branch update requested", merge = "Merged", reviews = "Approved",
    }
    pr.message = err
    naive.notify(pr.repo .. " #" .. pr.number .. " · " .. (err or status or success[action]))
    if not err and action == "merge" then
      pr.data.state = "MERGED"
      require("naive.github").refresh_link(pr.session, pr.url)
    end
    if not err and action == "merge_stack" then
      for i = 1, payload.count do
        local url = "https://github.com/" .. pr.repo .. "/pull/" .. payload.stack.entries[i].number
        require("naive.github").refresh_link(pr.session, url)
      end
    end
    pr.publish()
    pr.expire()
  end
  if action == "update" then api.update(payload, finish)
  elseif action == "merge_stack" then api.merge_stack(pr, payload, finish)
  else api.write(pr, action, payload, finish) end
end

local function cancel_merge(pr, reason)
  pr.waiting = nil
  pr.message = "Merge canceled" .. (reason and " · " .. reason or "")
  naive.notify(pr.repo .. " #" .. pr.number .. " · " .. pr.message)
  pr.publish()
end

local function waiting(pr)
  if pr.waiting and not next(resources.states(pr.resource)) then pr.waiting = nil end
  return pr.waiting
end

local function refresh(pr)
  if pr.scope.closed or pr.loading or pr.writing then return end
  if not pr.visible:get() and not waiting(pr) then return end
  pr.loading, pr.expired = true, false
  api.read(pr, function(data, err)
    if pr.scope.closed then return end
    pr.loading, pr.error = false, err
    if data then
      local old = pr.data
      local changed = not old or old.headRefOid ~= data.headRefOid or old.baseRefOid ~= data.baseRefOid
      if changed then
        pr.previous_files = pr.files
        pr.files, pr.threads, pr.pending, pr.errors = nil, nil, {}, {}
        pr.commits, pr.patches = nil, {}
        order.cancel(pr)
        sections.reset(pr)
        pr.open_threads, pr.guide = nil, nil
        for _, view in pairs(resources.states(pr.resource)) do
          view.last_thread, view.navigation = nil, {}
          for _, key in ipairs({ "Reading", "Commits", "Diff" }) do
            view.navigation[pr.buffers[key]] = { reset = true, folds = {} }
          end
        end
      end
      local moved = changed or old.state ~= data.state or old.baseRefName ~= data.baseRefName
      local native = type(data.stack) == "table"
      if moved or not equal_values(old.stack, data.stack) then
        pr.pending.stack, pr.stack, pr.stack_at, pr.errors.stack = nil, nil, nil, nil
      end
      if moved or os.time() - (pr.stack_at or 0) >= 120 then pr.due.stack = true end
      pr.data, pr.due.threads = data, true
      pr.checks = checks.collect(data)
      if native then load(pr, "stack") end
      for _, view in pairs(resources.states(pr.resource)) do
        if view.model and active(view) then details(view) end
      end
      if overview_active(pr) then sections.sync(pr, load) end
      if not pr.visible:get() then pr.expired = true end
    end
    local queued = waiting(pr)
    if queued then
      if err then cancel_merge(pr, "refresh failed")
      elseif not api.same_revision(data, queued.reviewed) or not mergeable(pr) or conflicting(pr)
        or type(data.stack) == "table" then cancel_merge(pr, "PR changed")
      elseif pr.checks.failed then cancel_merge(pr, "checks failed")
      elseif pr.checks.passed then
        pr.waiting = nil
        return perform(pr, "merge", queued.payload)
      end
    end
    pr.publish()
    pr.schedule:emit(err and 60000 or 20000)
  end)
end

local function resolve(pr)
  local session = pr.session and naive.sessions.list({ id = pr.session, writable = true, active = true })[1]
  if session and not session.busy then
    naive.sessions.follow_up(pr.session, ("Resolve merge conflicts for %s (expected head %s). " ..
      "Verify the repository, PR head and base before editing. Stop if the head changed or the checkout is unsafe. " ..
      "Merge the current PR base into its head, preserve unrelated work, run relevant tests and push the resolution " ..
      "to the PR branch without force. Do not merge the PR."):format(pr.url, pr.data.headRefOid))
    return
  end
  naive.notify("Wait for an idle, writable session")
end

local function submit(view, reviewed, action, payload, wait)
  local pr = view.model
  if not active(view) or pr.writing or pr.loading or pr.error or not api.same_revision(pr.data, reviewed)
    or (action == "merge" and (pr.waiting or conflicting(pr) or type(pr.data.stack) == "table"))
    or ((action == "merge" or action == "reviews") and not mergeable(pr))
    or ((action == "fix" or action == "update") and branch_action(pr) ~= action)
    or (action == "merge_stack" and (not pr.stack or pr.stack.number ~= payload.stack.number)) then
    naive.notify("PR changed or refreshing · review it again")
    return
  end
  if action == "fix" then return resolve(pr) end
  if action == "merge" and wait then
    pr.waiting = { reviewed = reviewed, payload = payload }
    pr.message = nil
    pr.publish()
    return refresh(pr)
  end
  perform(pr, action, payload)
end

local function write(pr, action, item)
  if action == "merge" and pr.waiting and active(pr) then return cancel_merge(pr.model) end
  if not active(pr) or not pr.data or pr.loading or pr.error or pr.writing then
    naive.notify("Wait for a successful PR refresh")
    return
  end
  local reviewed = pr.data
  if action == "merge" and type(reviewed.stack) == "table" then action = "merge_stack" end
  local function send(payload, wait) submit(pr, reviewed, action, payload, wait) end
  if action == "reply" then
    if not item then return naive.notify("Select a review thread to reply") end
    drafts.write(pr, item, post)
  elseif action == "comments" then
    drafts.write(pr, nil, post)
  elseif action == "fix" or action == "update" then
    if branch_action(pr) ~= action then return naive.notify("Branch action unavailable") end
    dialogs.branch(pr, action, send)
  elseif action == "merge_stack" then
    if not pr.stack or not pr.stack.number or reviewed.state ~= "OPEN" then
      return naive.notify(pr.errors.stack or "Open a native GitHub stack first")
    end
    dialogs.stack(pr, send)
  elseif not mergeable(pr) then
    naive.notify("Open a non-draft pull request first")
  elseif action == "merge" then
    if conflicting(pr) then
      naive.notify("Resolve the conflicts with " .. reviewed.baseRefName .. " first")
      return
    end
    dialogs.merge(pr, reviewed, send)
  else
    dialogs.approve(pr, reviewed, send)
  end
end

local function parse(uri)
  local repo, number = uri:match("^github://([%w_.-]+/[%w_.-]+)/pull/(%d+)$")
  if repo and not repo:match("^%.+/") and not repo:match("/%.+$") then return repo, number end
end

local function enabled()
  return naive.g.github ~= false and naive.g.github_review ~= false
end

local function review(uri)
  local repo, number = parse(uri)
  assert(repo and enabled(), "Invalid or disabled GitHub review")
  local model = {
    tab = "Overview", documents = {}, buffers = {}, repo = repo, number = number, url = "https://github.com/" .. repo .. "/pull/" .. number,
    kind = review_kind, session = windows.session(), pending = {}, errors = {}, due = {}, expired = true,
  }
  model.gallery = images.new(function(key)
    for tab, doc in pairs(model.documents) do
      if doc.images[key] then model.documents[tab] = nil end
    end
    model.publish()
  end)
  model.prepare = ui.loader(function(_, view)
    if not model.scope.closed and active(view) then document.get(view) end
  end)
  model.refresh = function() refresh(model) end
  model.reload = function()
    model.stack_at = nil
    sections.reset(model)
    refresh(model)
  end
  model.schedule = naive.stream.new()
  model.expire = function() model.schedule:emit(0) end
  return {
    title = "PR #" .. number,
    on_close = function() waiting(model) end,
    setup = function(resource)
      model.resource = resource
      local scope = resources.scope(resource)
      model.scope, model.visible = scope, resources.visibility(resource)
      projections(model)
      local demand, request = ui.demand()
      model.request_clock, model.clock = request, naive.state.atom(0)
      scope:latest(function()
        return model.visible:get() and naive.workspace.attached:get() and demand:get()
      end, function(running)
        if not running then return end
        while true do
          naive.sleep(1000)
          model.clock:update(function(n) return n + 1 end)
        end
      end)
      scope:latest(model.schedule, function(delay)
        naive.sleep(delay)
        model.expired = true
        refresh(model)
      end)
      for _, key in ipairs({ "Overview", "Diff", "Reading", "Comments", "Commits", "Checks" }) do
        local buffer = naive.buffers.get_or_create(resource, key)
        model.buffers[key] = buffer
        bind(model, buffer, key)
      end
      document.get(model)
      scope:defer(markdown.on_change(function(language)
        local dirty = false
        for tab, doc in pairs(model.documents) do
          if not language or doc.fences[language] then
            model.documents[tab] = nil
            dirty = true
          end
        end
        if dirty then model.publish() end
      end))
      scope:defer(sections.on_change(function(name)
        sections.reset(model, name)
        if overview_active(model) then sections.sync(model, load) end
        model.publish()
      end))
      scope:watch(model.visible, function(visible)
        if visible and model.expired then refresh(model) end
      end)
      scope:defer(function()
        model.waiting = nil
        local pending = model.pending.threads
        if pending and pending.resume then pending.resume() end
        order.cancel(model)
        sections.close(model)
        model.gallery.close()
      end)
    end,
    render = function(win)
      local view = win.state
      if not view.model then
        setmetatable(view, { __index = model })
        view.model, view.id, view.navigation = model, win.id, {}
        view.reader = win:key("review")
        view.tab = view.tab or model.tab
        view.reports = {}
      end
      return M.view(view, win.width, win.height)
    end,
  }
end

resources.register("github", {
  open = review,
  save = function(view) return view.tab end,
  restore = function(uri, name)
    if not enabled() or not parse(uri) then return end
    for _, tab in ipairs(tabs) do
      if name == tab.name then
        return { split = "right", state = { tab = name } }
      end
    end
  end,
})

function M.open(url)
  if not enabled() then return false end
  local path = url:match("^https://github%.com/(.+)$")
  local uri = path and "github://" .. path:gsub("/$", "")
  if not uri or not parse(uri) or windows.session() == 0 then return false end
  local previous = current()
  local resource = resources.get_or_create { uri = uri }
  windows.open(resource, {
    split = "right", reuse = true, replace = previous and previous.id,
  })
  return true
end

local function close(pr)
  if active(pr) then windows.close(pr.id) end
end
local function browser(pr) require("naive.links").external(pr.url) end

local function switch(pr, name)
  pr.tab = name
  details(pr)
  document.get(pr)
end

local function select_tab(pr, name)
  if not active(pr) then return end
  windows.focus(pr.id)
  switch(pr, name)
end

local function cycle(pr, step)
  for i, tab in ipairs(tabs) do
    if tab.name == pr.tab then return switch(pr, tabs[(i - 1 + step) % #tabs + 1].name) end
  end
end

local function jump_step(pr, item, step)
  if not order.shown(pr) then
    naive.notify("Press gK for a reading order")
    return
  end
  pr.expanded.Changes = true
  return order.jump(pr, item, step)
end

local function reading_order(pr)
  local guide = pr.guide
  if not pr.files or not pr.data then
    if pr.data then load(pr.model, "files") end
    naive.notify(pr.errors.files or "Loading files · retry gK in a moment")
    return
  end
  if guide and guide.status == "ready" then
    pr.patch_order = not pr.patch_order
    document.get(pr)
    return
  end
  if order.cancel(pr.model) then pr.model.publish() return end
  if #pr.files == 0 then return end
  pr.patch_order = false
  local model = pr.model
  order.find(model, function()
    if model.guide and model.guide.status == "ready" then
      for _, view in pairs(resources.states(model.resource)) do
        if view.model and not view.patch_order then
          view.navigation[model.buffers.Reading] = { from = model.buffers.Diff }
        end
      end
    end
    model.publish()
  end)
end

function M.menu()
  local pr = current()
  if not pr or not active(pr) then
    local links = {}
    local session = naive.sessions.list({ active = true })[1]
    if session then links = require("naive.github").pull_requests(session) end
    if #links == 0 then return naive.notify("No linked pull requests · try :pr or :links") end
    local link = #links == 1 and links[1] or ui.select(links, {
      preset = "dropdown", prompt = "Pull requests", format_item = function(item) return item.url end,
    })
    if link then require("naive.links").open(link.url) end
    return
  end
  local reviewed, guide = pr.data, pr.guide
  local items = {}
  for _, tab in ipairs(tabs) do
    items[#items + 1] = { tab.name, function() select_tab(pr, tab.name) end, tab.key }
  end
  if pr.tab == "Diff" then
    local asking = pr.guide and pr.guide.status == "loading"
    local label = asking and "Cancel reading order" or order.shown(pr) and "Patch order" or "Reading order"
    items[#items + 1] = { label, reading_order, "gK" }
  end
  drafts.menu(pr, items, post)
  items[#items + 1] = { "Refresh", pr.reload, "R" }
  items[#items + 1] = { "Open PR on GitHub", browser, "go" }
  items[#items + 1] = { "Close", close, "q" }
  items[#items + 1] = { "Post comment…", function() write(pr, "comments") end, "c" }
  if mergeable(pr) then
    items[#items + 1] = { "Approve…", function() write(pr, "reviews") end, "a" }
    if type(pr.data.stack) ~= "table" and not conflicting(pr) then
      items[#items + 1] = { pr.waiting and "Cancel merge" or "Merge…", function() write(pr, "merge") end, "m" }
    end
  end
  local branch = branch_action(pr)
  if branch then
    local fix = branch == "fix"
    items[#items + 1] = { fix and "Resolve with agent…" or "Update branch…", function() write(pr, branch) end, fix and "gf" or "u" }
  end
  if pr.stack and pr.stack.number and pr.data.state == "OPEN" then
    items[#items + 1] = { "Merge stack…", function() write(pr, "merge_stack") end, "M" }
  end
  local item = ui.select(items, {
    preset = "dropdown", prompt = pr.repo .. " #" .. pr.number,
    format_item = function(entry) return entry[1], entry[3] end,
  })
  if item then
    naive.defer(0, function()
      if not active(pr) or not document.same_revision(pr, reviewed) then return end
      if item[2] == reading_order and pr.guide ~= guide then return end
      item[2](pr)
    end)
  end
end

local function go_diff(pr, item)
  local thread = item and item.thread
  if not thread then return switch(pr, "Diff") end
  if not pr.files then
    load(pr.model, "files")
    if not pr.files then
      naive.notify(pr.errors.files or "Loading files · retry gd in a moment")
      return
    end
  end
  local target, err = diff.reveal_thread(pr, thread)
  if not target then
    naive.notify(err)
    return
  end
  switch(pr, "Diff")
  local id = document.get(pr).rows:resolve(thread.id)
  if id then
    pr.last_thread = thread.id
    return id
  end
  naive.notify("Line unavailable · showing the hunk")
  return target
end

local function go_comments(pr, item)
  local thread = item and item.thread
  if item and item.discussions then
    thread = item.discussions[1]
    for _, attached in ipairs(item.discussions) do
      if attached.id == pr.last_thread then thread = attached break end
    end
  end
  if not thread then return switch(pr, "Comments") end
  local key = diff.thread_key(thread)
  pr.expanded[key] = true
  switch(pr, "Comments")
  return key
end

local function commit_patch(pr, oid, reader)
  local key = "commit:" .. oid
  local opening = reader:folded(key)
  for _, commit in ipairs(pr.commits) do
    pr.expanded["commit:" .. commit.oid] = opening and commit.oid == oid
  end
  local model, patches = pr.model, pr.patches
  if not opening or (patches[oid] and not patches[oid].error) then return end
  patches[oid] = {}
  model.patch_version = (model.patch_version or 0) + 1
  model.publish()
  api.patch(pr, oid, function(files, err)
    if model.scope.closed or patches ~= model.patches then return end
    patches[oid] = { files = files, error = err }
    model.patch_version = model.patch_version + 1
    model.publish()
  end)
end

local function open_file(pr, path)
  if not pr.files then
    load(pr.model, "files")
    if not pr.files then
      naive.notify(pr.errors.files or "Loading files · retry in a moment")
      return
    end
  end
  local target, err = diff.reveal_file(pr, path)
  if not target then
    naive.notify(err)
    return
  end
  switch(pr, "Diff")
  return target
end

local function activate(pr, item, ctx)
  if item.commit then commit_patch(pr, item.commit, ctx.reader)
  elseif item.action then write(pr, item.action)
  elseif item.open_image then item.open_image(ctx.column)
  elseif item.file_path then return open_file(pr, item.file_path)
  elseif item.url then require("naive.links").open(item.url)
  elseif item.reply then write(pr, "reply", item)
  elseif item.report then
    pr.reports[item.parent] = not item.full
    pr.report_filter = nil
    return item.parent
  elseif item.fold then pr.expanded[item.fold] = ctx.reader:folded(item.fold)
  end
end

local function toggle(pr, item, ctx)
  if item.commit then commit_patch(pr, item.commit, ctx.reader) return item.id end
  local key = item.fold or item.parent
  if key then pr.expanded[key] = ctx.reader:folded(key) return key end
end

bind = function(model, buffer, key)
  local function map(lhs, desc, action)
    naive.keymap.set("n", lhs, function(ctx)
      local pr = ctx.window.state
      local doc = pr.document
      if not doc or doc.buffer ~= buffer or document.key(pr) ~= key or not active(pr) then return ctx:no_target() end
      local item = doc.targets[ctx.target.item]
      if not document.current(pr, doc, item) then return ctx:no_target() end
      pr.expanded = {}
      local id = action(pr, item, ctx)
      if id or next(pr.expanded) then
        local folds = {}
        for k, open in pairs(pr.expanded) do folds[k] = not open end
        pr.navigation[pr.buffers[document.key(pr)]] = { item = id, folds = folds }
      end
    end, { buffer = buffer, target = "item", desc = desc })
  end
  map("go", "Open PR on GitHub", browser)
  map("gh", "Commits", function(pr) switch(pr, "Commits") end)
  map("gd", "Diff or thread location", go_diff)
  map("gc", "Comments or attached thread", go_comments)
  map("gs", "Checks", function(pr) switch(pr, "Checks") end)
  map("gb", "Overview", function(pr) switch(pr, "Overview") end)
  map("[[", "Previous review tab", function(pr) cycle(pr, -1) end)
  map("]]", "Next review tab", function(pr) cycle(pr, 1) end)
  map("<Tab>", "Toggle fold", toggle)
  if key == "Comments" then map("za", "Toggle thread, comment or review", toggle) end
  map("<CR>", "Open or toggle fold", activate)
  map("g?", "Review keys", dialogs.help)
  map("R", "Refresh review", model.reload)
  map("q", "Close review", close)
  local function request(action)
    return function(pr, item) write(pr, action, item) end
  end
  map("m", "Merge…", request("merge"))
  map("M", "Merge stack…", request("merge_stack"))
  map("gf", "Resolve conflicts with agent…", request("fix"))
  map("u", "Update branch…", request("update"))
  map("c", "Post comment…", request("comments"))
  map("r", "Reply to thread…", request("reply"))
  map("a", "Approve…", request("reviews"))
  local patch = key == "Diff" or key == "Reading"
  if patch or key == "Commits" then
    naive.keymap.set({ "x", "o" }, "ih", function(ctx)
      return document.hunk(ctx, model.documents[key])
    end, { buffer = buffer, desc = "Patch hunk" })
  end
  if not patch then return end
  map("s", "Toggle side-by-side / unified view", function(pr)
    if render.toggle_layout(pr, "review") then
      document.get(pr)
      ui.redraw()
    end
  end)
  map("F", "Toggle file sidebar", render.toggle_rail)
  map("gK", "Request, cancel or toggle reading order", reading_order)
  map("]k", "Next step", function(pr, item) return jump_step(pr, item, 1) end)
  map("[k", "Previous step", function(pr, item) return jump_step(pr, item, -1) end)
  map("]h", "Next hunk", function(pr, item) return diff.jump(pr, item, 1) end)
  map("[h", "Previous hunk", function(pr, item) return diff.jump(pr, item, -1) end)
  map("]c", "Next hunk", function(pr, item) return diff.jump(pr, item, 1) end)
  map("[c", "Previous hunk", function(pr, item) return diff.jump(pr, item, -1) end)
  for level, label in ipairs({ "Summary", "Files", "Hunks", "Full patch" }) do
    map("z" .. level, label, function(pr) return diff.level(pr, level) end)
  end
end

local function link(label, style, action)
  local part = ui.span(label, style, true)
  part.on_click = action
  return part
end

local function bar(pr, line, key)
  return ui.text({ line }, { key = "review-" .. key, height = 1, dim_with = pr.reader })
end

local function header(pr, width)
  local state = pr.data and pr.data.state or ""
  if conflicting(pr) then state = "CONFLICTS"
  elseif state == "OPEN" and pr.data.isDraft then state = "DRAFT" end
  local style = ({ OPEN = "accent", MERGED = "special", CLOSED = "removed", CONFLICTS = "removed" })[state] or "muted"
  local room = math.max(0, width - #state - #pr.number - 16)
  local repo = naive.str.truncate(pr.repo, room)
  return bar(pr, {
    ui.span("  #" .. pr.number .. "  ", "text", true),
    link(repo .. " ↗", "muted", function() browser(pr) end),
    ui.span(string.rep(" ", room - naive.str.width(repo) + 2)),
    ui.span("● " .. state, style, true), link("   ×  ", "text", function() close(pr) end),
    background = "statusline.git",
  }, "header")
end

local function tab_bar(pr, width)
  local badges = {}
  if width >= 52 then
    badges.Checks = pr.checks and pr.checks.badge
    if (pr.open_threads or 0) > 0 then
      local count = pr.open_threads > 99 and "99+" or tostring(pr.open_threads)
      badges.Comments = ui.span(" " .. count, "warning")
    end
  end
  local labels, remaining = {}, width
  for i, tab in ipairs(tabs) do
    local name = width < 21 and tab.short:sub(1, 1) or width < 38 and tab.short or tab.name
    labels[i] = width > 82 and (name .. " (" .. tab.key .. ")") or name
    local badge = badges[tab.name]
    remaining = remaining - #labels[i] - (badge and naive.str.width(badge.text) or 0)
  end
  local buttons = { height = 1 }
  for i, tab in ipairs(tabs) do
    local extra = math.max(0, remaining // (#tabs - i + 1))
    remaining = remaining - extra
    local selected = tab.name == pr.tab
    local click = function() select_tab(pr, tab.name) end
    local line = { background = selected and "review.tab" or "prompt" }
    local size = 0
    local function append(part)
      part.on_click = click
      line[#line + 1] = part
      size = size + naive.str.width(part.text)
    end
    append(ui.span(string.rep(" ", extra // 2) .. labels[i], selected and "accent" or "muted", selected))
    local badge = badges[tab.name]
    if badge then append(ui.span(badge.text, badge.style)) end
    append(ui.span(string.rep(" ", extra - extra // 2)))
    buttons[i] = ui.text({ line }, { key = "review-tab-" .. tab.name, width = size, dim_with = pr.reader })
  end
  return ui.row(buttons)
end

local function footer(pr, width)
  local reviewed = pr.data
  local hint = width >= 44 and "  [[ ]] tabs  " or "  "
  if width >= 55 and (pr.tab == "Diff" or pr.tab == "Comments") then hint = hint .. "Tab fold   " end
  local action = pr.loading and "Updating" or "Refresh"
  local merge = ""
  if pr.writing then merge = "Saving…"
  elseif pr.waiting then merge = "Cancel merge"
  elseif pr.stack and pr.stack.number and pr.data.state == "OPEN" then merge = "Merge stack…"
  elseif mergeable(pr) and type(pr.data.stack) ~= "table" and not conflicting(pr) then merge = "Merge…" end
  local gap = math.max(1, width - naive.str.width(hint .. "g? keys" .. action .. merge) - 5)
  local line = {
    ui.span(hint, "muted"), link("g? keys", "info", dialogs.help), ui.span(string.rep(" ", gap)),
    link(action, "muted", pr.reload), background = "prompt",
  }
  if merge ~= "" then
    local label = "   " .. merge
    line[#line + 1] = pr.writing and ui.span(label, "muted") or link(label, "accent", function()
      if document.same_revision(pr, reviewed) then write(pr, "merge") end
    end)
  end
  return bar(pr, line, "footer")
end

local function rail_entries(pr)
  local open, entries = {}, {}
  for _, thread in ipairs(pr.threads or {}) do
    if not thread.isResolved and not thread.isOutdated then open[thread.path] = true end
  end
  for i, file in ipairs(pr.files or {}) do
    entries[i] = {
      path = file.filename, status = file.status, has_comment = open[file.filename] == true,
      additions = file.additions, deletions = file.deletions,
    }
  end
  return entries
end

function M.view(pr, width, height)
  pr.snapshot:get()
  if (pr.tab == "Checks" and pr.checks and pr.checks.pending)
    or (pr.tab == "Diff" and pr.guide and pr.guide.status == "loading") then
    pr.request_clock(true)
    pr.clock:get()
  end
  local layout = render.layout(pr, width, pr.tab == "Diff" and #(pr.files or {}) or 0)
  if pr.tab == "Diff" then
    local cached = pr.documents[document.key(pr)]
    if cached and (cached.layout ~= layout.effective_layout or (layout.effective_layout == "split" and cached.width ~= layout.doc_width)) then
      pr.prepare(document.key(pr) .. ":" .. layout.effective_layout .. ":" .. layout.doc_width, pr)
    end
  end

  local body = document.mount(pr)
  if layout.show_rail then
    local state = naive.ui.document_state(pr.id)
    local row = state and state.cursor and pr.document and pr.document.targets[state.cursor.item]
    body = render.wrap_rail(layout, rail_entries(pr), body, {
      key = "review-rail",
      dim_with = pr.reader,
      active_index = (row and row.file) or 1,
      on_select = function(index)
        local file = pr.files and pr.files[index]
        if not file or not active(pr) then return end
        local folds = { Changes = false, [file.key] = false }
        for _, hunk in ipairs(file.hunks or {}) do folds[hunk.key] = false end
        pr.navigation[pr.buffers[document.key(pr)]] = { item = file.key, folds = folds }
        ui.redraw()
      end,
    })
  end

  local panel = {
    width = width,
    header(pr, width),
    tab_bar(pr, width),
    body,
  }
  local threads = pr.tab == "Diff" or pr.tab == "Comments"
  local message, style = pr.error or (threads and pr.errors.threads), "warning"
  if not message and pr.tab == "Diff" then message, style = order.status(pr) end
  if pr.waiting then
    message = "Waiting for checks · " .. pr.waiting.payload.merge_method .. " · m cancels"
  end
  message = message or pr.message
  if message and height >= 5 then
    local text = naive.str.truncate(" " .. message:gsub("%c", " "), width)
    panel[#panel + 1] = bar(pr, { ui.span(text, style or "warning") }, "status")
  end
  panel[#panel + 1] = footer(pr, width)
  return ui.column(panel)
end

return M
