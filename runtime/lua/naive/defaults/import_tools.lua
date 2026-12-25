local import = require("naive.import")

-- A tool cannot start programs or attach a conversation itself. Do that in an
-- action of its own and wait for the result.
---@param work fun(done: fun(result: table))
---@param finish fun(result: table): table
local function deferred(work, finish)
  local result
  local deadline = os.time() + 40
  naive.defer(0, function() work(function(value) result = value end) end, true)
  local function check()
    if result then return finish(result) end
    assert(os.time() < deadline, "Other programs took too long to answer")
    return naive.tools.wait(50, check)
  end
  return check()
end

local function check_text(args, name)
  assert(args[name] == nil or type(args[name]) == "string" and args[name]:find("%S"), "Invalid " .. name)
end

local function check_integer(args, name, least, most)
  local value = args[name]
  assert(value == nil or math.type(value) == "integer" and value >= least and value <= most, "Invalid " .. name)
end

local function check_known(args, properties)
  for key in pairs(args) do assert(properties[key], "Unknown argument: " .. key) end
end

local function id(item) return item.backend .. ":" .. item.id end

local function inside(path, root)
  return path ~= nil and (path == root or path:sub(1, #root + 1) == root .. "/")
end

---@param item Naive.Importable
---@param project string Name or absolute path.
local function belongs(item, project)
  if project:sub(1, 1) == "/" then return inside(item.project, project) or inside(item.cwd, project) end
  return (item.project or item.cwd):match("([^/]+)/?$") == project
end

local find = {
  query = { type = "string", description = "Literal text in the title or directory." },
  source = { type = "string", description = "Exact program name, e.g. T3 Code, Codex, Claude Code or OpenCode." },
  project = { type = "string", description = "Project name or absolute path. Omit all_projects when set." },
  all_projects = { type = "boolean", description = "Include other projects. Defaults to the calling session's project." },
  state = {
    type = "string", enum = { "open", "settled" },
    description = "Keep only unfinished or only settled conversations. Only some programs, such as T3 Code, record this. Others count as open.",
  },
  limit = { type = "integer", minimum = 1, maximum = 50, description = "Defaults to 20." },
  offset = { type = "integer", minimum = 0, description = "Skip this many entries. Open ones come first, then the newest." },
}

naive.tools.register("find_external_sessions", {
  description = "List conversations from other programs, such as T3 Code, Codex, Claude Code and OpenCode, that are not in Naive yet. Pass their id to import_sessions.",
  input_schema = { type = "object", properties = find, additionalProperties = false },
  run = function(ctx, args)
    check_known(args, find)
    for _, name in ipairs({ "query", "source", "project" }) do check_text(args, name) end
    check_integer(args, "limit", 1, 50)
    check_integer(args, "offset", 0, math.maxinteger)
    assert(args.all_projects == nil or type(args.all_projects) == "boolean", "Invalid all_projects")
    assert(args.state == nil or args.state == "open" or args.state == "settled", "Invalid state")
    assert(not (args.project and args.all_projects), "Choose project or all_projects")
    local query = args.query and naive.str.lower(args.query)
    return deferred(function(done)
      import.list(function(items, failed) done({ items = items, failed = failed }) end)
    end, function(result)
      local matches = {}
      for _, item in ipairs(result.items) do
        local text = naive.str.lower((item.title or "") .. "\n" .. item.cwd .. "\n" .. (item.project or ""))
        if (not args.source or item.source == args.source)
            and (not args.state or (args.state == "settled") == (item.settled == true))
            and (args.all_projects or belongs(item, args.project or ctx.root))
            and (not query or text:find(query, 1, true)) then
          matches[#matches + 1] = item
        end
      end
      local rows = naive.json.decode("[]")
      local start = math.min(args.offset or 0, #matches)
      local last = math.min(#matches, start + (args.limit or 20))
      for i = start + 1, last do
        local item = matches[i]
        rows[#rows + 1] = {
          id = id(item), title = item.title and import.clean(item.title), source = item.source,
          backend = item.backend, cwd = item.cwd, project = item.project,
          settled = item.settled or nil,
          -- The same unit as list_sessions.
          updated_at = item.updated and math.floor(item.updated) * 1000000,
        }
      end
      return {
        sessions = rows, total = #matches, next_offset = last < #matches and last or nil,
        unavailable = #result.failed > 0 and result.failed or nil,
      }
    end)
  end,
})

local ids = {
  ids = {
    type = "array", items = { type = "string" }, minItems = 1, maxItems = 20,
    description = "IDs from find_external_sessions.",
  },
}

naive.tools.register("import_sessions", {
  description = "Add conversations from other programs to Naive. They keep their history and settled state, and stay in the background. This sends no prompt.",
  instructions = "Use import_sessions only for conversations the user asked to import. If the request is broad, show what find_external_sessions returned and let the user choose. If a result is recently_active, tell the user to stop it in the other program before replying in Naive.",
  input_schema = { type = "object", properties = ids, required = { "ids" }, additionalProperties = false },
  run = function(_, args)
    check_known(args, ids)
    assert(type(args.ids) == "table" and #args.ids >= 1 and #args.ids <= 20, "Expected 1 to 20 ids")
    local wanted = {}
    for _, value in ipairs(args.ids) do
      assert(type(value) == "string", "Invalid ids")
      wanted[value] = true
    end
    return deferred(function(done)
      import.list(function(items)
        local chosen = {}
        for _, item in ipairs(items) do
          if wanted[id(item)] then
            wanted[id(item)] = nil
            -- The last one created leads the sidebar, so finish with the most recent.
            table.insert(chosen, 1, item)
          end
        end
        import.attach_all(chosen, { background = true }, done)
      end)
    end, function(results)
      local imported, failed = naive.json.decode("[]"), naive.json.decode("[]")
      for _, result in ipairs(results) do
        if result.session then
          imported[#imported + 1] = {
            id = id(result.item), session_id = result.session.uuid, title = result.session.title,
            project = result.session.project, recently_active = result.active,
          }
        else
          failed[#failed + 1] = { id = id(result.item), reason = result.reason }
        end
      end
      for value in pairs(wanted) do
        failed[#failed + 1] = { id = value, reason = "Not found, or already in Naive" }
      end
      return { imported = imported, failed = failed }
    end)
  end,
})
