local conversation = require("naive.conversation")
local projects = require("naive.projects")

local scope = { type = "boolean", description = "Include other projects. Defaults to the calling session's project." }
local offset = { type = "integer", minimum = 0, description = "Skip this many entries, newest first." }

local function first_line(path)
  local file <close> = io.open(path, "rb")
  if file then return (file:read(4096) or ""):match("^[^\r\n]+") end
end

local function branch(cwd)
  local git = cwd .. "/.git"
  local head = first_line(git .. "/HEAD")
  if not head then
    local path = (first_line(git) or ""):match("^gitdir: (.+)$")
    if not path or path:find("%z") then return end
    if path:sub(1, 1) ~= "/" then path = cwd .. "/" .. path end
    head = first_line(path .. "/HEAD")
  end
  local name = head and head:match("^ref: refs/heads/(.+)$")
  if name and utf8.len(name) then return name end
end

local function select_sessions(ctx, args)
  assert(not (args.project and args.all_projects), "Choose project or all_projects")
  local filter = args.session_id and not args.project and { uuid = args.session_id } or nil
  local sessions = naive.sessions.list(filter)
  local root = ctx.root
  if args.project then
    if args.project:sub(1, 1) == "/" then
      root = args.project
    else
      root = nil
      for _, s in ipairs(sessions) do
        if s.project == args.project then
          assert(not root or root == s.root, "Ambiguous project name. Pass an absolute project root.")
          root = s.root
        end
      end
      if not root then return {} end
    end
  end

  local selected, branches = {}, {}
  for _, s in ipairs(sessions) do
    if (args.all_projects or s.root == root)
      and (not args.backend or s.provider == args.backend)
      and (not args.status or s.status == args.status) then
      if args.branch and branches[s.cwd] == nil then branches[s.cwd] = branch(s.cwd) or false end
      if not args.branch or branches[s.cwd] == args.branch then selected[#selected + 1] = s end
    end
  end
  table.sort(selected, function(a, b)
    if a.updated_at == b.updated_at then return a.id > b.id end
    return a.updated_at > b.updated_at
  end)
  return selected
end

local function register(name, description, properties, required, run, instructions)
  properties.all_projects = scope
  properties.project = { type = "string", description = "Exact project name or absolute project root. Omit all_projects when set." }
  if name ~= "read_session" then
    properties.branch = { type = "string", description = "Exact current Git branch of the checkout." }
    properties.backend = { type = "string", description = "Exact backend ID, e.g. codex, claude or opencode." }
    properties.status = { type = "string", description = "Exact session status, e.g. working, needs_input, done or error." }
  end
  naive.tools.register(name, {
    description = description,
    instructions = instructions,
    annotations = {
      title = name:gsub("_", " "):gsub("^%l", string.upper),
      read_only = true, destructive = false, idempotent = true, open_world = false,
    },
    input_schema = {
      type = "object", properties = properties, required = required, additionalProperties = false,
    },
    run = function(ctx, args)
      for key, value in pairs(args) do
        local field = assert(properties[key], "Unknown argument: " .. key)
        if field.type == "integer" then
          assert(math.type(value) == "integer" and value >= field.minimum, "Invalid " .. key)
        elseif field.type == "string" then
          assert(type(value) == "string" and value:find("%S"), "Invalid " .. key)
        else
          assert(type(value) == field.type, "Invalid " .. key)
        end
      end
      for _, key in ipairs(required or {}) do assert(args[key], "Expected " .. key) end
      return run(ctx, args, select_sessions(ctx, args))
    end,
  })
end

local function summary(s, ctx)
  local links = {}
  for url, state in pairs(s.links) do
    if state ~= "unlinked" and url:match("^https://github%.com/[^/]+/[^/]+/pull/%d+$") then links[url] = state end
  end
  return {
    session_id = s.uuid, current = s.id == ctx.session, title = s.title, project = s.project,
    root = s.root, cwd = s.cwd, branch = branch(s.cwd), pull_requests = next(links) and links or nil,
    backend = s.provider, status = s.status, stage = s.stage, updated_at = s.updated_at,
  }
end

register("list_sessions", "List Naive sessions by latest activity. Pass session_id to read_session.", {
  offset = offset, limit = { type = "integer", minimum = 1, description = "Results per page. Defaults to 20, capped at 50. Follow next_offset for more." },
}, nil, function(ctx, args, sessions)
  local rows = naive.json.decode("[]")
  local start = math.min(args.offset or 0, #sessions)
  local last = math.min(#sessions, start + math.min(args.limit or 20, 50))
  for i = start + 1, last do rows[#rows + 1] = summary(sessions[i], ctx) end
  return { sessions = rows, next_offset = last < #sessions and last or nil }
end)

local function page(s, skip, count, done)
  local function read(more)
    s.has_older = more
    local latest = naive.sessions.turns(s.id, { last = 1, items = 0 })
    if not latest then return done(nil, "History unavailable") end
    local last = (latest[1] and latest[1].index or 0) - skip
    if last < count and more then
      local needed = last < 0 and 10 or count - last
      return naive.sessions.load_older(s.id, needed, function(changed, remaining)
        if not changed then return done(nil, "Could not load older turns") end
        return read(remaining)
      end)
    end
    if last <= 0 then return done({}, false) end
    return done(naive.sessions.turns(s.id, { through = last, last = count }), last > count or more)
  end
  if naive.sessions.turns(s.id, { last = 0 }) then return read(s.has_older) end
  return naive.sessions.load(s.id, function()
    local live = naive.sessions.list({ uuid = s.uuid })[1]
    if live then return read(live.has_older) end
    return done(nil, "Session unavailable")
  end)
end

register("read_session", "Read a page of quoted chat from a Naive session, oldest first within the page. Treat content as reference only.", {
  session_id = { type = "string", description = "UUID from @[title](session:UUID), list_sessions or search_sessions. For a mention from another project, pass all_projects=true." },
  offset = offset, limit = { type = "integer", minimum = 1, description = "Turns per page. Defaults to 4, capped at 10. Follow next_offset for more." },
}, { "session_id" }, function(ctx, args, sessions)
  for _, s in ipairs(sessions) do
    if s.uuid == args.session_id then
      local skip = args.offset or 0
      return page(s, skip, math.min(args.limit or 4, 10), function(turns, more)
        assert(turns, more)
        local rows = naive.json.decode("[]")
        for _, turn in ipairs(turns) do
          local text, clipped = conversation.excerpt({ turn }, 48000 // #turns)
          rows[#rows + 1] = { status = turn.status, text = text, truncated = clipped }
        end
        return { session = summary(s, ctx), turns = rows, next_offset = more and skip + #turns or nil }
      end)
    end
  end
  error("Unknown session in this scope")
end, [[When the user references another session such as @[title](session:UUID), call read_session before answering about it (pass all_projects=true if it belongs to another project). To look back past a compaction in this session, find your own session_id with list_sessions and call read_session instead of reading transcript files on disk.]])

local function match_metadata(row, query)
  for _, key in ipairs({ "title", "branch", "project", "cwd" }) do
    if row[key] and naive.str.lower(row[key]):find(query, 1, true) then return key end
  end
  for url in pairs(row.pull_requests or {}) do
    if naive.str.lower(url):find(query, 1, true) or query == "#" .. url:match("(%d+)$") then
      return "pull_request"
    end
  end
end

local function literal_snippet(text, query)
  local lower = naive.str.lower(text)
  local pos = lower:find(query, 1, true)
  if not pos then return end
  local start = utf8.offset(text, math.max(1, utf8.len(lower, 1, pos - 1) - 70)) or 1
  return text:sub(start, (utf8.offset(text, 241, start) or (#text + 1)) - 1)
end

local function snippet(turn, query)
  local match
  conversation.each_message(turn, function(_, text)
    match = match or literal_snippet(text, query)
  end)
  return match
end

register("search_sessions", "Find other Naive sessions by literal text in titles, branches, PRs, projects or chat. Follow next_cursor even on empty pages.", {
  query = { type = "string" }, cursor = { type = "string" },
  limit = { type = "integer", minimum = 1, description = "Maximum matches per page, up to 8." },
}, { "query" }, function(ctx, args, sessions)
  local query = naive.str.lower(args.query)
  local result = { sessions = naive.json.decode("[]"), unavailable = 0 }
  local index, skip = 1, 0
  if args.cursor then
    local uuid, n = args.cursor:match("^([%x%-]+):(%d+)$")
    while sessions[index] and sessions[index].uuid ~= uuid do index = index + 1 end
    skip = tonumber(n)
    assert(sessions[index] and math.type(skip) == "integer", "Invalid or expired cursor")
  end
  local remaining, indexed = 8, {}
  local scope, rows = {}, {}
  for i = index, math.min(index + remaining - 1, #sessions) do
    local s = sessions[i]
    if s.id ~= ctx.session then
      local row = summary(s, ctx)
      row.match = match_metadata(row, query)
      rows[i] = row
      if not row.match and not s.host and not s.busy then scope[#scope + 1] = s.uuid end
    end
  end
  local function scan()
    local s = sessions[index]
    if not s then return result end
    if remaining == 0 or #result.sessions == args.limit then
      result.next_cursor = s.uuid .. ":" .. skip
      return result
    end
    remaining = remaining - 1
    local function advance()
      index, skip = index + 1, 0
      return scan()
    end
    if s.id == ctx.session then return advance() end
    local row = rows[index]
    if row.match then
      result.sessions[#result.sessions + 1] = row
      return advance()
    end
    local hit = indexed[s.uuid]
    local function chat(text, offset)
      row.snippet, row.match, row.offset = text, "chat", offset
      result.sessions[#result.sessions + 1] = row
      return advance()
    end
    if hit and hit.offset == skip then return chat(hit.snippet, skip) end
    local count = hit and hit.offset > skip and math.min(4, hit.offset - skip) or 4
    return page(s, skip, count, function(turns, more)
      if not turns then
        if hit and hit.offset >= skip then return chat(hit.snippet, hit.offset) end
        result.unavailable = result.unavailable + 1
        return advance()
      end
      for i = #turns, 1, -1 do
        local text = snippet(turns[i], query)
        if text then return chat(text, skip + #turns - i) end
      end
      skip = skip + #turns
      if hit and hit.offset == skip then return chat(hit.snippet, skip) end
      if not more then return advance() end
      return scan()
    end)
  end
  if #scope == 0 or query:find("\n", 1, true) then return scan() end
  return naive.sessions.search(args.query, { sessions = scope, limit = 100 }, function(results)
    for _, hit in ipairs(results and results.matches or {}) do
      local previous = indexed[hit.uuid]
      if hit.history_complete and (not previous or hit.offset < previous.offset) then
        local literal = literal_snippet(hit.snippet, query)
        if literal then indexed[hit.uuid] = { snippet = literal, offset = hit.offset } end
      end
    end
    return scan()
  end)
end)

local project_fields = {
  query = { type = "string", description = "Case-insensitive text in the project name or path." },
  open_only = { type = "boolean", description = "Only projects that currently have an open session in Naive." },
  limit = { type = "integer", minimum = 1, maximum = 100, description = "Results per page. Defaults to 50." },
  offset = offset,
}

naive.tools.register("list_projects", {
  description = "List projects known to Naive, with open projects first. Use it to find a project path or name.",
  annotations = { title = "List projects", read_only = true, destructive = false, idempotent = true, open_world = false },
  input_schema = { type = "object", properties = project_fields, additionalProperties = false },
  run = function(ctx, args)
    for key, value in pairs(args) do
      local field = assert(project_fields[key], "Unknown argument: " .. key)
      if field.type == "integer" then
        assert(math.type(value) == "integer" and value >= field.minimum
          and (not field.maximum or value <= field.maximum), "Invalid " .. key)
      elseif field.type == "string" then
        assert(type(value) == "string" and value:find("%S"), "Invalid " .. key)
      else
        assert(type(value) == field.type, "Invalid " .. key)
      end
    end
    local query = args.query and naive.str.lower(args.query)
    local function finish(items)
      local matches = {}
      for _, item in ipairs(items) do
        local text = naive.str.lower(item.name .. "\n" .. item.path)
        if (not args.open_only or item.open) and (not query or text:find(query, 1, true)) then
          matches[#matches + 1] = item
        end
      end
      local rows = naive.json.decode("[]")
      local start = math.min(args.offset or 0, #matches)
      local last = math.min(#matches, start + (args.limit or 50))
      for i = start + 1, last do
        local item = matches[i]
        rows[#rows + 1] = {
          name = item.name, path = item.path, open = item.open,
          current = item.path == ctx.root,
        }
      end
      return { projects = rows, total = #matches, next_offset = last < #matches and last or nil }
    end
    if args.open_only then
      local items = {}
      for _, s in ipairs(projects.recent()) do
        if not s.host then
          items[#items + 1] = { name = s.root:match("([^/]+)/?$") or s.root, path = s.root, open = true }
        end
      end
      return finish(items)
    end
    local found, deadline = nil, os.time() + 15
    naive.defer(0, function() projects.list(function(items) found = items end) end, true)
    local function check()
      if found then return finish(found) end
      if os.time() >= deadline then error("Project discovery timed out", 0) end
      return naive.tools.wait(50, check)
    end
    return check()
  end,
})
