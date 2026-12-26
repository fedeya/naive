local ui = require("naive.ui")
local api = require("naive.review.api")
local checks = require("naive.review.checks")
local rows = require("naive.review.rows")
local diff = require("naive.review.diff")
local dialogs = require("naive.review.dialogs")
local images = require("naive.review.images")
local order = require("naive.review.order")
local M = {}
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

local function invalidate(model)
  for _, view in pairs(resources.states(model.resource)) do view.rows = nil end
  if resources.visible(model.resource) then ui.redraw() end
end

-- The files endpoint returns a patch per file. Cache it across check updates,
-- but never carry patches or line comments across revisions.
local function load(pr, resource)
  if not pr.data or pr.pending[resource] then return end
  if pr[resource] and not pr.due[resource] then return end
  local request = {}
  pr.pending[resource] = request
  api[resource](pr, function(items, err)
    if pr.closed or pr.pending[resource] ~= request then return end
    pr.pending[resource], pr.due[resource] = nil, nil
    if resource == "stack" then pr.stack_at = os.time() end
    if resource == "threads" then
      if items then
        local count = 0
        for _, thread in ipairs(items) do
          if not thread.isResolved and not thread.isOutdated then count = count + 1 end
        end
        pr.open_threads = count
      end
    end
    if resource == "files" and items then diff.index(items) end
    pr[resource], pr.errors[resource] = items or pr[resource], err
    invalidate(pr)
  end)
end

-- Tick the elapsed labels locally between GitHub snapshots.
local function tick(pr)
  if not pr.checks or not pr.checks.pending or pr.ticking then return end
  pr.ticking = true
  naive.defer(1000, function()
    pr.ticking = nil
    if pr.closed then return end
    for _, view in pairs(resources.states(pr.resource)) do
      if view.tab == "Checks" and active(view) then
        view.rows = nil
        ui.redraw()
        tick(pr)
      end
    end
  end)
end

local function details(pr)
  if pr.tab == "Checks" then tick(pr.model) end
  if pr.tab == "Comments" or (pr.tab == "Diff" and pr.expanded.Changes) then load(pr.model, "files") end
  if pr.tab == "Commits" then load(pr.model, "commits") end
  if pr.tab == "Overview" then load(pr.model, "stack") end
  load(pr.model, "threads")
end

local function mergeable(pr)
  local data = pr.data
  return data and data.state == "OPEN" and not data.isDraft and not pr.error
    and not pr.writing and type(data.headRefOid) == "string" and data.headRefOid ~= ""
end

local function conflicting(pr)
  return pr.data and pr.data.state == "OPEN" and pr.data.mergeable == "CONFLICTING"
end

local function perform(pr, action, payload, view)
  pr.writing, pr.message = action, nil
  invalidate(pr)
  local function finish(err, status)
    pr.writing = nil
    invalidate(pr)
    local success = {
      update = "Branch update requested", merge = "Merged", reviews = "Approved",
      comments = "Comment posted", reply = "Reply posted",
    }
    pr.message = err
    naive.notify(pr.repo .. " #" .. pr.number .. " · " .. (err or status or success[action]))
    if not err and action == "reply" then
      -- Discard any in-flight snapshot that predates the reply.
      pr.pending.threads = nil
      view.expanded[payload.fold] = true
      invalidate(pr)
    end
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
    pr.expire()
  end
  if action == "update" then api.update(payload, finish)
  elseif action == "merge_stack" then api.merge_stack(pr, payload, finish)
  elseif action == "reply" then api.reply(payload.id, payload.body, finish)
  else api.write(pr, action, payload, finish) end
end

local function cancel_merge(pr, reason)
  pr.waiting = nil
  pr.message = "Merge canceled" .. (reason and " · " .. reason or "")
  naive.notify(pr.repo .. " #" .. pr.number .. " · " .. pr.message)
  invalidate(pr)
end

-- A session can retain the resource after the last review window closes.
-- Hidden windows still own their state and can keep a confirmed merge alive.
local function waiting(pr)
  if pr.waiting and not next(resources.states(pr.resource)) then pr.waiting = nil end
  return pr.waiting
end

local function refresh(pr)
  if pr.closed or pr.loading or pr.writing then return end
  if not resources.visible(pr.resource) and not waiting(pr) then return end
  pr.loading, pr.expired = true, false
  api.read(pr, function(data, err)
    if pr.closed then return end
    pr.loading, pr.error = false, err
    if data then
      local old = pr.data
      local changed = not old or old.headRefOid ~= data.headRefOid or old.baseRefOid ~= data.baseRefOid
      if changed then
        pr.files, pr.threads, pr.pending, pr.errors = nil, nil, {}, {}
        pr.commits, pr.patches = nil, {}
        order.cancel(pr)
        pr.open_threads, pr.guide = nil, nil
        for _, view in pairs(resources.states(pr.resource)) do
          if view.cursors then
            view.cursors.Diff, view.cursors.Commits, view.last_thread, view.commit = nil, nil, nil, nil
          end
          for key in pairs(view.expanded or {}) do
            if key:match("^hunk:") or key:match("^step:") then view.expanded[key] = nil end
          end
        end
      end
      -- Other pull requests change the stack without touching this one, so ask
      -- again after a while. A walk costs one request per level.
      local moved = changed or old.state ~= data.state or old.baseRefName ~= data.baseRefName
      local native = type(data.stack) == "table"
      if moved or native or (old and type(old.stack) == "table") then
        pr.pending.stack, pr.stack, pr.stack_at, pr.errors.stack = nil, nil, nil, nil
      end
      if moved or os.time() - (pr.stack_at or 0) >= 120 then pr.due.stack = true end
      pr.data, pr.checks, pr.due.threads = data, checks.collect(data), true
      if native then load(pr, "stack") end
      for _, view in pairs(resources.states(pr.resource)) do
        if view.model and active(view) then details(view) end
      end
      if not resources.visible(pr.resource) then pr.expired = true end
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
    invalidate(pr)
    naive.defer(err and 60000 or 20000, pr.expire)
  end)
end

local function branch_action(pr)
  if not pr.data or pr.data.state ~= "OPEN" or pr.error or pr.writing then return end
  if conflicting(pr) then return "fix" end
  if pr.data.viewerCanUpdateBranch then return "update" end
end

local function resolve(pr)
  for _, session in ipairs(naive.sessions.list({ writable = true })) do
    if session.id == pr.session and session.active and not session.busy then
      naive.sessions.follow_up(pr.session, ("Resolve merge conflicts for %s (expected head %s). " ..
        "Verify the repository, PR head and base before editing. Stop if the head changed or the checkout is unsafe. " ..
        "Merge the current PR base into its head, preserve unrelated work, run relevant tests and push the resolution " ..
        "to the PR branch without force. Do not merge the PR."):format(pr.url, pr.data.headRefOid))
      return
    end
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
  if action == "reply" then
    local available = false
    for _, thread in ipairs(pr.threads or {}) do
      if thread.id == payload.id then available = thread.viewerCanReply break end
    end
    if not available or pr.errors.threads then
      naive.notify("Thread unavailable · refresh and try again")
      return
    end
  end
  if action == "merge" and wait then
    pr.waiting = { reviewed = reviewed, payload = payload }
    pr.message = nil
    invalidate(pr)
    return refresh(pr)
  end
  perform(pr, action, payload, view)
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
    local thread = item and item.thread
    if not thread then
      naive.notify("Select a review thread to reply")
      return
    end
    if not thread.viewerCanReply then
      naive.notify("Replies are unavailable on this thread")
      return
    end
    local line = tonumber(thread.line) or tonumber(thread.originalLine)
    local target = thread.path:gsub("%c", " ") .. (line and ":" .. line or "")
    local body = ui.input("Reply #" .. pr.number .. " · Enter sends · " .. target)
    if body and body:find("%S") then send({ id = thread.id, body = body, fold = item.parent }) end
  elseif action == "comments" then
    local body = ui.input("Post to " .. pr.repo .. " #" .. pr.number .. " · Enter sends")
    if body and body:find("%S") then send({ body = body }) end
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
    repo = repo, number = number, url = "https://github.com/" .. repo .. "/pull/" .. number,
    kind = review_kind, session = windows.session(), pending = {}, errors = {}, due = {}, expired = true,
  }
  model.gallery = images.new(function() invalidate(model) end)
  model.refresh = function() refresh(model) end
  model.reload = function()
    model.stack_at = nil
    refresh(model)
  end
  model.expire = function()
    model.expired = true
    if not model.closed and (model.waiting or resources.visible(model.resource)) then naive.defer(0, model.refresh) end
  end
  return {
    title = "PR #" .. number,
    on_close = function() waiting(model) end,
    setup = function(resource)
      model.resource = resource
      resource:on("visible", function() if model.expired then refresh(model) end end)
      resource:on("dispose", function()
        model.closed, model.waiting = true, nil
        -- Stopping a task needs an action.
        naive.defer(0, function() order.cancel(model) end)
        model.gallery.close()
      end)
    end,
    render = function(win)
      local view = win.state
      if not view.model then
        setmetatable(view, { __index = model })
        view.model, view.id, view.list = model, win.id, win:key("review")
        view.tab, view.cursors, view.level, view.expanded = view.tab or "Overview", {}, 2, { Changes = true }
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
        return { split = "right", collapse_below = 76, state = { tab = name } }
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
    split = "right", collapse_below = 76, reuse = true, replace = previous and previous.id,
  })
  return true
end

local function toggle(pr, buffer, key)
  buffer:toggle(key)
  pr.rows = nil
  details(pr)
end

local function close(pr)
  if active(pr) then windows.close(pr.id) end
end
local function browser(pr) require("naive.links").external(pr.url) end

-- Keep one focusable list mounted so switching tabs never moves focus to
-- the conversation. Save the row ID, which survives inserts on refresh.
local function switch(pr, name)
  local cursor = ui.cursor(pr.list)
  if cursor then pr.cursors[pr.tab] = cursor.id end
  pr.tab, pr.rows = name, nil
  details(pr)
  return pr.cursors[name] or (name == "Diff" and "Changes" or name)
end

local function select_tab(pr, name)
  if active(pr) then ui.set_cursor(pr.list, switch(pr, name)) end
end

local function cycle(pr, step)
  for i, tab in ipairs(tabs) do
    if tab.name == pr.tab then return switch(pr, tabs[(i - 1 + step) % #tabs + 1].name) end
  end
end

-- Motions never ask. A question sends the diff and can consume quota.
local function jump_step(pr, item, step)
  if not order.shown(pr) then
    naive.notify("Press gk for a reading order")
    return
  end
  pr.expanded.Changes, pr.rows = true, nil
  return order.jump(pr, item, step)
end

-- Ask once per revision. Afterwards, switch this view between both orders.
local function reading_order(pr, item)
  local guide = pr.guide
  if not pr.files or not pr.data then
    if pr.data then load(pr.model, "files") end
    naive.notify(pr.errors.files or "Loading files · retry gk in a moment")
    return
  end
  if guide and guide.status == "ready" then
    pr.patch_order, pr.rows = not pr.patch_order, nil
    -- Titles only exist in one of them.
    return item and item.step and pr.files[item.file].key or nil
  end
  if order.cancel(pr.model) then return invalidate(pr.model) end
  if #pr.files == 0 then return end
  pr.patch_order = false
  local model = pr.model
  order.find(model, function() invalidate(model) end)
end

function M.menu()
  local pr = current()
  if not pr or not active(pr) then
    local links = {}
    for _, session in ipairs(naive.sessions.list()) do
      if session.active then links = require("naive.github").pull_requests(session) end
    end
    if #links == 0 then return naive.notify("No linked pull requests · try :pr or :links") end
    local link = #links == 1 and links[1] or ui.select(links, {
      prompt = "Pull requests", format_item = function(item) return item.url end,
    })
    if link then require("naive.links").open(link.url) end
    return
  end
  local items = {}
  for _, tab in ipairs(tabs) do
    items[#items + 1] = { tab.name, function() select_tab(pr, tab.name) end, tab.key }
  end
  if pr.tab == "Diff" then
    local asking = pr.guide and pr.guide.status == "loading"
    local label = asking and "Cancel reading order" or order.shown(pr) and "Patch order" or "Reading order"
    items[#items + 1] = { label, reading_order, "gk" }
  end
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
    items[#items + 1] = { fix and "Resolve with agent…" or "Update branch…", function() write(pr, branch) end, fix and "f" or "u" }
  end
  if pr.stack and pr.stack.number and pr.data.state == "OPEN" then
    items[#items + 1] = { "Merge stack…", function() write(pr, "merge_stack") end, "M" }
  end
  local item = ui.select(items, {
    prompt = pr.repo .. " #" .. pr.number,
    format_item = function(entry) return entry[1], entry[3] end,
  })
  if item then
    naive.defer(0, function()
      if not active(pr) then return end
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
  pr.rows = rows(pr, pr.width)
  local id = pr.rows:resolve(thread.id)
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

local function commit_patch(pr, oid)
  pr.commit, pr.rows = pr.commit ~= oid and oid or nil, nil
  local model, patches = pr.model, pr.patches
  if not pr.commit or (patches[oid] and not patches[oid].error) then return end
  patches[oid] = {}
  api.patch(pr, oid, function(files, err)
    if model.closed or patches ~= model.patches then return end
    patches[oid] = { files = files, error = err }
    invalidate(model)
  end)
end

local function shortcuts(pr, buffer)
  local keys = {
    go = function() browser(pr) end,
    gh = function() return switch(pr, "Commits") end,
    gd = function(item) return go_diff(pr, item) end,
    gc = function(item) return go_comments(pr, item) end,
    gs = function() return switch(pr, "Checks") end,
    gb = function() return switch(pr, "Overview") end,
    h = function() return cycle(pr, -1) end,
    l = function() return cycle(pr, 1) end,
    ["<Tab>"] = function(item)
      local key = item and (item.fold or item.parent)
      if key then toggle(pr, buffer, key) return key end
    end,
    ["?"] = dialogs.help,
    R = pr.reload, q = function() close(pr) end,
    m = function() write(pr, "merge") end,
    M = function() write(pr, "merge_stack") end,
    f = function() write(pr, "fix") end,
    u = function() write(pr, "update") end,
    c = function() write(pr, "comments") end,
    r = function(item) write(pr, "reply", item) end,
    a = function() write(pr, "reviews") end,
  }
  if pr.tab ~= "Diff" then return keys end
  keys.gk = function(item) return reading_order(pr, item) end
  keys["]k"] = function(item) return jump_step(pr, item, 1) end
  keys["[k"] = function(item) return jump_step(pr, item, -1) end
  keys["]c"] = function(item) return diff.jump(pr, item, 1) end
  keys["[c"] = function(item) return diff.jump(pr, item, -1) end
  for level = 1, 4 do
    keys[tostring(level)] = function()
      local key = diff.level(pr, level)
      details(pr)
      return key
    end
  end
  return keys
end

local function link(label, style, action)
  local part = ui.span(label, style, true)
  part.on_click = action
  return part
end

local function bar(line, key)
  return ui.text({ line }, { key = "review-" .. key, height = 1 })
end

local function header(pr, width)
  local state = pr.data and pr.data.state or ""
  if conflicting(pr) then state = "CONFLICTS"
  elseif state == "OPEN" and pr.data.isDraft then state = "DRAFT" end
  local style = ({ OPEN = "accent", MERGED = "special", CLOSED = "removed", CONFLICTS = "removed" })[state] or "muted"
  local room = math.max(0, width - #state - #pr.number - 16)
  local repo = naive.str.truncate(pr.repo, room)
  return bar({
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
    local line = { background = selected and "selected" or "prompt" }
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
    buttons[i] = ui.text({ line }, { key = "review-tab-" .. tab.name, width = size })
  end
  return ui.row(buttons)
end

local function footer(pr, width)
  local hint = width >= 44 and "  h/l tabs   " or "  "
  if width >= 55 and (pr.tab == "Diff" or pr.tab == "Comments") then hint = hint .. "Tab fold   " end
  local action = pr.loading and "Updating" or "Refresh"
  local merge = ""
  if pr.writing then merge = "Saving…"
  elseif pr.waiting then merge = "Cancel merge"
  elseif pr.stack and pr.stack.number and pr.data.state == "OPEN" then merge = "Merge stack…"
  elseif mergeable(pr) and type(pr.data.stack) ~= "table" and not conflicting(pr) then merge = "Merge…" end
  local gap = math.max(1, width - naive.str.width(hint .. "? keys" .. action .. merge) - 5)
  local line = {
    ui.span(hint, "muted"), link("? keys", "info", dialogs.help), ui.span(string.rep(" ", gap)),
    link(action, "muted", pr.reload), background = "prompt",
  }
  if merge ~= "" then
    local label = "   " .. merge
    line[#line + 1] = pr.writing and ui.span(label, "muted") or link(label, "accent", function() write(pr, "merge") end)
  end
  return bar(line, "footer")
end

function M.view(pr, width, height)
  pr.branch_action = branch_action(pr)
  if not pr.rows or pr.width ~= width then pr.rows, pr.width = rows(pr, width), width end
  local buffer = pr.rows
  for key, action in pairs(shortcuts(pr, buffer)) do buffer:map(key, action) end
  local panel = {
    width = width,
    header(pr, width),
    tab_bar(pr, width),
    buffer:view {
      key = "review", title = "Pull request",
      render = function(item)
        if item.line.images then pr.gallery.load(item) end
        return { item.line }
      end,
      on_activate = function(item, column)
        if item.commit then commit_patch(pr, item.commit) return item.id end
        if item.action then write(pr, item.action) return item.id end
        if item.open_image then item.open_image(column) return item.id end
        if item.url then require("naive.links").open(item.url) return item.id end
        if item.reply then write(pr, "reply", item) end
        if item.fold then toggle(pr, buffer, item.fold) end
        return item.id
      end,
    },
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
    panel[#panel + 1] = ui.text({ { ui.span(text, style or "warning") } }, { key = "review-status", height = 1 })
  end
  panel[#panel + 1] = footer(pr, width)
  return ui.column(panel)
end

return M
