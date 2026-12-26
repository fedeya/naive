local t = require("test")
local checkouts = require("naive.checkouts")
local titles = require("naive.titles")

local queue = {}
naive.defer = function(ms, fn)
  if ms == 0 then queue[#queue + 1] = fn end
end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)

local function create(session, opts)
  opts = opts or {}
  local tree = {}
  naive.system = function(args, _, callback)
    if callback then return end -- Ignore background status checks.
    local out = ""
    if args[2] == "rev-parse" then
      out = "\n/project\n/project/.git\n1234\n"
    elseif args[2] == "remote" then
      out = "origin\n"
    elseif args[2] == "fetch" then
      opts.fetch()
    elseif args[2] == "for-each-ref" then
      out = opts.refs or ""
    elseif args[2] == "worktree" and args[3] == "add" then
      tree.branch, tree.path = args[6], args[8]
    elseif args[1] == "wt" then
      tree.branch, tree.path = args[4], "/wt/" .. args[4]:gsub("/", "-")
    elseif args[2] == "worktree" and args[3] == "list" then
      out = "worktree " .. tree.path .. "\nbranch refs/heads/" .. tree.branch .. "\n"
    else
      error(table.concat(args, " "))
    end
    return { code = 0, stdout = out }
  end
  local source = (opts.wt and checkouts.worktrunk or checkouts.git)({
    directory = "/trees", remote = opts.fetch and "origin", base = "main",
  })
  source("/project", function(checkout) tree.cwd = checkout.cwd end, function(step) tree.step = step end, session)
  return tree
end

t.it("asks for an English branch from an existing title and suffixes collisions", function()
  local session = { id = 1, provider = "codex", title = "Reparar sesión" }
  local question
  naive.agent.providers.codex = function(q)
    question = q
    return { branch = "fix-session" }
  end
  naive.task._invoke(function()
    local tree = create(session)
    t.eq("naive/fix-session", tree.branch)
    t.eq("/trees/project/naive-fix-session", tree.cwd)
    assert(question.text:find("in English", 1, true))
    t.eq("Reparar sesión", naive.json.decode(question.text:match("[^\n]+$")).title)
    t.eq({ "branch" }, naive.json.decode(question.schema).required)
    session.queued = true
    local other = create(session, { refs = "refs/remotes/origin/" .. tree.branch .. "\n" })
    assert(other.branch:match("^naive/fix%-session%-%x%x%x%x$"))
    t.eq("/trees/project/" .. other.branch:gsub("/", "-"), other.cwd)
    t.eq("Reparar sesión", session.title)
  end)
end)

t.it("never falls back to a localized title when naming is unavailable", function()
  local session = { id = 1, provider = "codex", title = "Reparar sesión" }
  naive.task._invoke(function()
    naive.agent.providers.codex = function() return { branch = "Reparar sesión" } end
    assert(create(session, { wt = true }).branch:match("^naive/%x+$"))
    naive.agent.providers.codex = nil
    assert(create(session).branch:match("^naive/%x+$"))
  end)
end)

local function queued()
  naive.sessions.turns = function() return { { prompt = "Arreglar scroll" } } end
  return { id = 42, queued = true, provider = "codex", project = "project" }
end

t.it("skips generation for custom branches, early setup and disabled titles", function()
  local session = queued()
  local calls = 0
  naive.agent.providers.codex = function() calls = calls + 1 end
  naive.g.titles = false
  assert(create(session).branch:match("^naive/%x+$"))
  naive.g.titles = true
  session.queued = false
  assert(create(session).branch:match("^naive/%x+$"))
  session.queued = true
  checkouts.branch = function(s, root)
    t.eq("/project", root)
    return "topic/" .. s.id
  end
  t.eq("topic/42", create(session).branch)
  t.eq(0, calls)
end)

t.it("starts naming before fetch finishes and gives Worktrunk the final branch", function()
  local session = queued()
  local finish
  naive.agent.providers.codex = function()
    return naive.task.wait(function(done) finish = done end)
  end
  naive.task._invoke(function()
    local tree = create(session, { wt = true, fetch = function()
      assert(finish)
      finish({ title = "Scroll", branch = "fix-scroll" })
    end })
    t.eq("naive/fix-scroll", tree.branch)
    t.eq("/wt/naive-fix-scroll", tree.cwd)
  end)
end)

t.it("uses one request for Git, the directory and the accepted title", function(app)
  app:open("/tree")
  local session, asked = app:current(), 0
  session.queued, session.provider = true, ""
  naive.agent.providers[""] = function(question)
    asked = asked + 1
    t.eq("branch", naive.json.decode(question.schema).required[3])
    return { language = "es", title = "Desplazamiento", branch = "fix-scroll" }
  end
  app:turn("Arreglar scroll", "Listo")
  -- Run setup before the queued session.start listener.
  table.insert(queue, 1, function()
    local tree = create(session)
    t.eq("naive/fix-scroll", tree.branch)
    t.eq("/trees/project/naive-fix-scroll", tree.cwd)
  end)
  app:feed("Z")
  t.eq(1, asked)
  t.eq("Desplazamiento", app:current().title)
end)

t.it("keeps matching IDs on timeout while the sidebar can still use a late answer", function()
  local session = queued()
  local finish, wake, tree, title
  naive.agent.providers.codex = function()
    return naive.task.wait(function(done) finish = done end)
  end
  naive.sleep = function(ms)
    t.eq(titles.branch_wait, ms)
    naive.task.wait(function(done) wake = done end)
  end
  naive.task._invoke(function() tree = create(session) end)
  t.eq(nil, tree)
  naive.task._invoke(wake)
  assert(tree.branch:match("^naive/%x%x%x%x%x%x%x%x$"))
  t.eq("/trees/project/" .. tree.branch:gsub("/", "-"), tree.cwd)
  session.title, session.conversation_provider = "Arreglar scroll", "codex"
  naive.sessions.list = function() return { session } end
  naive.sessions.set_title = function(_, name) title = name end
  naive.task._invoke(function() titles.suggest(session) end)
  naive.task._invoke(finish, { title = "Desplazamiento", branch = "late" })
  t.eq("Desplazamiento", title)
end)

t.it("rejects unsafe names and never reuses a different queued prompt", function()
  local session = queued()
  naive.task._invoke(function()
    for _, name in ipairs({ "", "../escape", "bad--slug", "-bad", "bad-", "Bad", "a/b", string.rep("x", 49), 7, "valid" }) do
      naive.sessions.turns = function() return { { prompt = tostring(name) } } end
      naive.agent.providers.codex = function() return { branch = name } end
      local tree = create(session)
      if name == "valid" then t.eq("naive/valid", tree.branch)
      else assert(tree.branch:match("^naive/%x+$")) end
    end
  end)
end)

t.it("does not send a second question on retry or reuse an answer across agents", function()
  local session = queued()
  local questions, title = 0
  naive.agent.providers.codex = function()
    questions = questions + 1
    return { title = "First", branch = "fix-scroll" }
  end
  naive.agent.providers.claude = function() return { title = "Second" } end
  naive.sessions.list = function() return { session } end
  naive.sessions.set_title = function(_, name) title = name end
  naive.task._invoke(function()
    t.eq("naive/fix-scroll", create(session).branch)
    t.eq("naive/fix-scroll", create(session).branch)
    t.eq(1, questions)
    session.title, session.conversation_provider = "Arreglar scroll", "claude"
    titles.suggest(session)
    t.eq("Second", title)
  end)
end)

t.it("still creates a worktree if the selected provider fails", function()
  local session = queued()
  naive.agent.providers.codex = function() error("unavailable") end
  naive.task._invoke(function()
    local tree = create(session)
    assert(tree.branch:match("^naive/%x+$"))
    t.eq("/trees/project/" .. tree.branch:gsub("/", "-"), tree.cwd)
  end)
end)
