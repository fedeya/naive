local t = require("test")
local editor = require("naive.editor")
local links = require("naive.links")

-- Run the real actions with synthetic processes. `files` maps a path to its
-- first bytes, or to false for a directory.
local function setup(app, files)
  app:open("/work/project")
  local seen = { terminals = {}, remote = {}, external = {}, shown = {} }
  naive.terminals.list = function() return seen.terminals end
  naive.terminals.open = function(opts)
    if opts.resource then
      seen.shown[#seen.shown + 1] = opts
      return
    end
    table.insert(seen.terminals, 1, {
      cwd = opts.cwd or "/work/project", command = opts.command, resource = {}, split = opts.split,
    })
  end
  links.external = function(link) seen.external[#seen.external + 1] = link end
  naive.system = function(argv)
    if argv[1] == "sh" then
      local file = files[argv[#argv]]
      if file == nil then return { code = 3, stdout = "", stderr = "" } end
      if not file then return { code = 4, stdout = "", stderr = "" } end
      return { code = 0, stdout = file, stderr = "" }
    end
    seen.remote[#seen.remote + 1] = argv
    return seen.reply or { code = 0, stdout = "", stderr = "" }
  end
  return seen
end

local text
naive.keymap.set("n", "Q", function()
  for _, action in ipairs(links.actions("message", text)) do links.open(action.value) end
end)

-- Click every link in a reply, from an action as the transcript does.
local function click(app, reply)
  text = reply
  app:feed("Q")
end

t.it("opens code at its line and keeps later files in the same Neovim", function(app)
  editor.command = "nvim"
  local seen = setup(app, { ["/work/project/src/main.rs"] = "fn main", ["/work/project/it's.lua"] = "x" })
  click(app, "See `src/main.rs:42:7`.")
  t.eq(1, #seen.terminals)
  local command = seen.terminals[1].command
  t.eq("right", seen.terminals[1].split)
  t.eq({ "nvim", "--listen", command[3], "+call cursor(42, 7) | normal! zvzz", "/work/project/src/main.rs" }, command)

  click(app, "[it](<it's.lua>) and src/main.rs#L9")
  t.eq(1, #seen.terminals)
  t.eq({
    "nvim", "--server", command[3], "--remote-expr",
    "execute(['stopinsert', 'drop ' . fnameescape('/work/project/it''s.lua')])",
  }, seen.remote[1])
  t.eq("execute(['stopinsert', 'drop ' . fnameescape('/work/project/src/main.rs'), 'call cursor(9, 1) | normal! zvzz'])",
    seen.remote[2][5])
  t.eq({ resource = seen.terminals[1].resource, split = "right" }, seen.shown[1])
end)

t.it("shares the project's Neovim with its shortcuts and starts another after it exits", function(app)
  editor.command = "nvim"
  local seen = setup(app, { ["/work/project/a.lua"] = "x" })
  app:feed(" we")
  t.eq(".", seen.terminals[1].command[4])
  t.eq(true, editor.shared(seen.terminals[1]))
  click(app, "./a.lua and ./a.lua:2")
  app:feed(" e")
  t.eq(1, #seen.terminals)
  t.eq(2, #seen.remote)
  local socket = seen.terminals[1].command[3]
  table.remove(seen.terminals)
  click(app, "./a.lua")
  t.eq(1, #seen.terminals)
  t.eq(2, #seen.remote)
  assert(seen.terminals[1].command[3] ~= socket)
end)

t.it("reports a missing file and a Neovim that does not answer", function(app)
  editor.command = "nvim"
  local seen = setup(app, { ["/work/project/a.lua"] = "x" })
  click(app, "`lua/harpoon.lua:3`")
  t.eq("File not found · lua/harpoon.lua", app:notice())
  t.eq(0, #seen.terminals + #seen.external)
  click(app, "./a.lua")
  seen.reply = { stdout = "", stderr = "", error = "timed out" }
  click(app, "./a.lua")
  t.eq("Neovim did not open a.lua · timed out", app:notice())
  seen.reply = { code = 1, stdout = "", stderr = "Error: Vim(drop):E11: Invalid in window\nstack\n" }
  click(app, "./a.lua")
  t.eq("Neovim did not open a.lua · E11: Invalid in window", app:notice())
end)

t.it("leaves binaries, pages, folders and URLs to the default app", function(app)
  editor.command = "nvim"
  local seen = setup(app, {
    ["/work/project/a.png"] = "\137PNG\0", ["/work/project/a.html"] = "<p>", ["/work/project/src/"] = false,
  })
  click(app, "./a.png ./a.html ./src/ https://example.org/a.lua")
  t.eq({ "./a.png", "./a.html", "./src/", "https://example.org/a.lua" }, seen.external)
  t.eq(0, #seen.terminals)
  click(app, "./a.html:99999999999999999999")
  t.eq(0, #seen.terminals)
  click(app, "./a.html:12")
  t.eq(1, #seen.terminals)
end)

t.it("passes the line to other editors and keeps the arguments of $EDITOR", function(app)
  local seen = setup(app, { ["/work/project/a.lua"] = "x" })
  local cases = {
    { "vi", { "vi", "+4", "/work/project/a.lua" } },
    { "/usr/bin/hx", { "/usr/bin/hx", "/work/project/a.lua:4" } },
    { "code --wait", { "sh", "-c", 'code --wait "$@"', "code", "-g", "/work/project/a.lua:4" } },
    { "ed", { "ed", "/work/project/a.lua" } },
  }
  for _, case in ipairs(cases) do
    editor.command = case[1]
    click(app, "./a.lua:4")
    t.eq(case[2], seen.terminals[1].command)
  end
end)

t.it("lets a plugin replace the editor and receive the line", function(app)
  local seen = setup(app, { ["/work/project/a.lua"] = "x" })
  local got
  local remove = links.register(function(link, position)
    got = { link, position.line, position.column }
    return true
  end)
  click(app, "./a.lua:4:2")
  t.eq({ "./a.lua", 4, 2 }, got)
  t.eq(0, #seen.terminals)
  remove()
  editor.accepts = function() return false end
  click(app, "./a.lua:4")
  t.eq({ "./a.lua" }, seen.external)
end)
