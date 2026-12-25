local t = require("test")
local help = require("naive.help")
local index = require("naive.help.index")

local function ask(query, line)
  return naive.tools.call({ id = 1, cwd = "/a", links = {} }, nil, "naive_help", { query = query, line = line })
end

local function has(text, part) assert(text:find(part, 1, true), "missing " .. part .. " in:\n" .. text:sub(1, 2000)) end

t.describe("Help", function()
  t.it("splits a page at its headings and keeps code blocks whole", function()
    local topics = index.markdown("board", table.concat({
      "# My board", "Intro.", "## Set `up`", "See [colors](#colors).", "```sh", "# not a heading", "```",
      "### Keys", "Text", "## Colors", "One", "## Colors", "Two",
    }, "\n"), "/p/doc/board.md")
    local tags = {}
    for i, topic in ipairs(topics) do tags[i] = topic.tag end
    t.eq({ "board", "board#set-up", "board#keys", "board#colors", "board#colors-1" }, tags)
    t.eq("My board", topics[1].title)
    t.eq("Intro.", topics[1].text)
    t.eq(topics[3], topics[2].children[1])
    has(topics[2].text, "# not a heading")
    has(topics[2].text, "](board.md#colors)")
  end)

  t.it("resolves every link between bundled pages", function()
    local topics, broken = help.topics(), {}
    for _, topic in ipairs(topics) do
      if topic.kind ~= "api" then
        for target in topic.text:gsub("```.-```", ""):gmatch("%]%(([^)%s]+%.md[^)%s]*)%)") do
          local page = not target:find("spikes/", 1, true) and target:match("([^/#]+)%.md")
          local bundled = page == "README" or page and require("naive.source")["docs/" .. page .. ".md"]
          if bundled and not target:match("^%a+:") and page ~= "vision" and #help.get(target, topics) == 0 then
            broken[#broken + 1] = topic.tag .. " → " .. target
          end
        end
      end
    end
    t.eq("", table.concat(broken, "\n"))
  end)

  t.it("answers an exact name with its signature and the sections that explain it", function()
    local text = ask("naive.runtimepath.find")
    has(text, "naive.runtimepath.find: fun(pattern: string)")
    has(text, "`ui#plugin-directories`")
    has(ask("naive.commands.add"), "naive.commands.add(name, run, opts)")
    has(ask('require("naive.checkouts").worktrunk'), 'require("naive.checkouts").worktrunk(')
    has(ask("Naive.Session"), "`Naive.Session.cwd: string` · Where the agent runs.")
    has(ask("naive.runtimepath"), "`naive.runtimepath.list: fun(): string[]` · Directories in search order.")
    has(ask("naive.g.mapleader"), "Printable character for <leader>")
  end)

  t.it("follows links and reads bundled code by path or module", function()
    has(ask("../docs/projects.md#project-sources"), "# Project sources")
    has(ask("ui.md#open-a-resource-from-a-link"), "Restoring named resources")
    has(ask("../runtime/lua/naive/components/header.lua"), "return function(ctx)")
    has(ask("naive.components.header"), "return function(ctx)")
    assert(not ask("docs/vision.md"):find("^# "))
  end)

  t.it("finds a topic from words that people use", function()
    for query, tag in pairs({
      ["how do I change a keybinding"] = "readme#lua-keybindings",
      ["worktree for each session"] = "readme#a-worktree-for-each-session",
      ["register tools"] = "agent-tools#register-a-tool",
      ["play a sound"] = "readme#agent-sounds",
      ["ssh"] = "server#connect-over-ssh",
    }) do
      t.eq(tag, help.search(query, 1)[1].tag)
    end
    has(ask("play a sound"), "`readme#agent-sounds`")
    has(ask("zzxqy"), "Nothing matches")
    has(ask("[%"), "Nothing matches")
    has(ask(), "`ui#plugin-directories`")
  end)

  t.it("continues a long file without losing lines", function()
    local source, parts, line = require("naive.source")["runtime/types/naive.lua"], {}, 1
    repeat
      local text = ask("runtime/types/naive.lua", line)
      assert(#text < 26000)
      local next_line = text:match("Pass line=(%d+) to continue%.%]$")
      parts[#parts + 1] = next_line and text:gsub("\n\n%[Line [^\n]+$", "") or text
      line = tonumber(next_line)
    until not line
    t.eq("`runtime/types/naive.lua`\n\n" .. source, table.concat(parts, "\n"))
    assert(not pcall(ask, "ui", 100000))
    assert(not pcall(ask, "ui", 0))
  end)

  t.it("includes the pages of plugins in the runtimepath", function()
    local dir = os.tmpname()
    os.remove(dir)
    assert(os.execute(("mkdir -p '%s/doc'"):format(dir)))
    local file = assert(io.open(dir .. "/doc/board.md", "w"))
    file:write("# Board\n\n## Move a card\n\nPress `m` on a kanban card.\n")
    file:close()
    naive.runtimepath.add(dir)
    has(ask("board#move-a-card"), "Press `m`")
    t.eq("board#move-a-card", help.search("kanban", 1)[1].tag)
    has(ask(), "**`board`** Board")
    os.execute(("rm -r '%s'"):format(dir))
  end)

  t.it("opens a topic beside the conversation and follows topics with Enter", function(app)
    app:open("/a")
    app:feed(":")
    app:filter("help naive.runtimepath")
    app:feed("<CR>")
    app:panes(160, 40)
    local list = assert(app:focused())
    local function top() return app:list_ids(list)[1] end
    t.eq("naive.runtimepath:1", top())
    local ids = app:list_ids(list)
    app:select(list, ids[#ids])
    app:feed("<CR>")
    app:panes(160, 40)
    t.eq("naive.runtimepath.find:1", top())
    app:feed("H")
    app:panes(160, 40)
    t.eq("naive.runtimepath:1", top())

    -- Another request reuses the window.
    app:feed(":")
    app:filter("help naive.keymap.set")
    app:feed("<CR>")
    app:panes(160, 40)
    t.eq(list, app:focused())
    t.eq("naive.keymap.set:1", top())
    app:feed("q")
    app:panes(160, 40)
    assert(app:focused() ~= list)
  end)

  t.it("offers every topic in a picker, also without a session", function(app)
    app:feed(":")
    app:filter("help")
    app:feed("<CR>")
    app:filter("connect ssh")
    local dialog = assert(app:dialog(150, 40))
    has(dialog.rows[dialog.selected], "server#connect-over-ssh")
    has(table.concat(dialog.preview, "\n"), "Connect over SSH")
    app:feed("<CR>")
    has(assert(app:dialog(150, 40)).rows[1], "server#connect-over-ssh")
    app:close()
    t.eq(nil, app:dialog())
  end)
end)
