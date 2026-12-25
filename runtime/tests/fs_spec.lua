local t = require("test")
local fs, paths = naive.fs, naive.paths
local temporary = {}
local getenv = os.getenv

-- Never touch the directories of whoever runs the tests.
local function environment(values)
  local root = assert(fs.realpath(assert(fs.tempdir(nil, "naive-spec-"))))
  temporary[#temporary + 1] = root
  os.getenv = function(name)
    local value = values[name]
    return value and value:gsub("^ROOT", root) or name == "HOME" and root .. "/home" or nil
  end
  return root
end

local function cleanup()
  os.getenv = getenv
  for _, root in ipairs(temporary) do assert(fs.remove(root, { recursive = true })) end
  temporary = {}
end

t.describe("Plugin directories", function()
  t.it("gives each plugin its own private directories", function()
    local root = environment({})
    t.eq(root .. "/home/.local/share/naive", paths.data())
    t.eq(nil, fs.stat(paths.data()))
    local data, state, cache = paths.data("board"), paths.state("board"), paths.cache("board")
    t.eq(root .. "/home/.local/share/naive/plugins/board", data)
    t.eq(root .. "/home/.local/state/naive/board", state)
    t.eq(root .. "/home/.cache/naive/board", cache)
    for _, path in ipairs({ data, state, cache }) do
      local stat = assert(fs.stat(path))
      t.eq({ "directory", "700" }, { stat.type, stat.mode })
    end
    t.eq(root .. "/home/.config/naive", paths.config())
    cleanup()
  end)

  t.it("keeps everything inside an isolated data directory", function()
    local root = environment({
      NAIVE_DATA_DIR = "ROOT/isolated/", XDG_DATA_HOME = "ROOT/no", XDG_STATE_HOME = "ROOT/no", XDG_CACHE_HOME = "ROOT/no",
    })
    t.eq(root .. "/isolated", paths.data())
    t.eq(root .. "/isolated/plugins/a.b", paths.data("a.b"))
    t.eq(root .. "/isolated/state/a.b", paths.state("a.b"))
    t.eq(root .. "/isolated/cache/a.b", paths.cache("a.b"))
    t.eq(nil, fs.stat(root .. "/no"))
    cleanup()
  end)

  t.it("rejects names that would leave the plugin directory", function()
    local root = environment({})
    for _, name in ipairs({ "", ".", "..", "../other", "a/b", ".hidden", "a\0b" }) do
      assert(not pcall(paths.data, name), name)
    end
    t.eq(nil, fs.stat(root .. "/home"))
    cleanup()
  end)

  t.it("stores plugin data from a command", function(app)
    local root = environment({ NAIVE_DATA_DIR = "ROOT/data" })
    naive.commands.add("save-task", function()
      local directory = naive.paths.data("board")
      local lock <close> = assert(naive.fs.lock(naive.fs.join(directory, "lock")))
      assert(naive.fs.write(naive.fs.join(directory, "tasks.json"), naive.json.encode({ title = "Fix it" })))
    end)
    app:feed(":")
    app:filter("save-task")
    app:feed("<CR>")
    t.eq({ title = "Fix it" }, naive.json.decode(assert(fs.read(root .. "/data/plugins/board/tasks.json"))))
    cleanup()
  end)
end)
