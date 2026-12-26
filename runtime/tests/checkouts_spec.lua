local t = require("test")
local checkouts = require("naive.checkouts")
require("naive.titles")

local queue = {}
naive.defer = function(ms, fn)
  if ms == 0 then queue[#queue + 1] = fn end
end
naive.keymap.set("n", "Z", function()
  while #queue > 0 do table.remove(queue, 1)() end
end)

-- Model the Git checkout and let each case change refs before the title arrives.
local function create(session, existing)
  local tree = { refs = existing or "" }
  naive.system = function(args, opts, callback)
    if callback then return end -- Ignore background status checks.
    local out = ""
    if args[2] == "rev-parse" then
      out = "\n/project\n/project/.git\n1234\n"
    elseif args[2] == "for-each-ref" then
      out = tree.refs
    elseif args[2] == "worktree" and args[3] == "add" then
      tree.branch = args[6]
      tree.refs = "* refs/heads/" .. tree.branch .. "\n"
    elseif args[2] == "worktree" and args[3] == "list" then
      out = "worktree /tree\nbranch refs/heads/" .. tree.branch .. "\n"
    elseif args[2] == "branch" then
      t.eq("/tree", opts.cwd)
      t.eq({ "git", "branch", "-m", tree.branch, args[5] }, args)
      tree.renamed = args[5]
    else
      error(table.concat(args, " "))
    end
    return { code = 0, stdout = out }
  end
  local source = checkouts.git({ directory = "/trees" })
  source("/project", function(checkout) session.cwd = checkout.cwd end, function() end, session)
  return tree
end

t.it("names a task immediately and adds a suffix only on collision", function()
  local session = { id = 1, title = "  ¡Reparar sesión / UI..lock! " }
  local name = create(session).branch
  t.eq("naive/reparar-sesion-ui-lock", name)
  t.eq(nil, checkouts.take_rename(session))
  local other = create(session, "  refs/remotes/origin/" .. name .. "\n")
  assert(other.branch:match("^naive/reparar%-sesion%-ui%-lock%-%x%x%x%x$"))
end)

t.it("passes the session to a custom branch function and keeps its choice", function()
  checkouts.branch = function(session, root)
    t.eq("/project", root)
    return "topic/" .. session.id
  end
  local session = { id = 42 }
  t.eq("topic/42", create(session).branch)
  t.eq(nil, checkouts.take_rename(session))
end)

t.it("asks once for the title and branch and keeps the worktree directory", function(app)
  app:open("/tree")
  local session = app:current()
  local tree = create(session)
  assert(tree.branch:match("^naive/%x%x%x%x%x%x%x%x$"))
  local asked = 0
  naive.agent.providers[""] = function(question)
    asked = asked + 1
    t.eq("branch", naive.json.decode(question.schema).required[3])
    return { language = "es", title = "Arreglar scroll", branch = "fix-scroll" }
  end
  app:turn("Arreglar scroll", "Listo")
  app:feed("Z")
  t.eq(1, asked)
  t.eq("naive/fix-scroll", tree.renamed)
  t.eq("/tree", app:current().cwd)
  t.eq(nil, checkouts.take_rename(session))
end)

t.it("leaves invalid suggestions, switched branches and published work alone", function()
  local session = { id = 3 }
  for _, name in ipairs({ "", "../escape", "bad--slug", "a/b", string.rep("x", 49), 7 }) do
    local tree = create(session)
    checkouts.take_rename(session)(name)
    t.eq(nil, tree.renamed)
  end
  for _, refs in ipairs({ "", "  refs/heads/", "*refs/remotes/origin/topic refs/heads/", "* refs/heads/%s\n  refs/remotes/origin/" }) do
    local tree = create(session)
    tree.refs = refs:format(tree.branch) .. tree.branch .. "\n"
    checkouts.take_rename(session)("fix-scroll")
    t.eq(nil, tree.renamed)
  end
  create(session)
  session.cwd = "/elsewhere"
  t.eq(nil, checkouts.take_rename(session))
end)
