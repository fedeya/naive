-- Opt in for one trusted checkout. The agent never supplies an executable,
-- config file or working directory. Each call addresses the same preview.
local M = {}

function M.setup(root, plugin, opts)
  assert(type(root) == "string" and root:sub(1, 1) == "/", "expected an absolute worktree directory")
  root = root:gsub("/+$", "")
  local program = root .. "/scripts/preview"
  if plugin then
    assert(plugin:sub(1, 1) == "/", "expected an absolute preview plugin path")
    assert(loadfile(plugin, "t"))()
  end
  local preview = require("naive.preview")
  local function arguments(command)
    if plugin then return { "--plugin", plugin, command } end
    return { command }
  end
  local function register(command, description, fields)
    local schema
    if fields then
      local properties = {}
      for _, key in ipairs(fields) do
        properties[key] = { type = preview.field_type(key) }
      end
      schema = { type = "object", properties = properties, required = fields, additionalProperties = false }
    end
    naive.tools.register("dev_" .. command, {
      cwd = root, program = program, description = description, input_schema = schema,
      instructions = command == "start" and
        "Review UI changes with dev_start, dev_keys and dev_screen in the isolated preview. Coordinates are zero-based." or nil,
      run = function(_, args)
        local argv = arguments(command)
        preview.validate(fields or {}, args)
        if fields then
          argv[#argv + 1] = command == "start" and "--size" or "--"
          for _, key in ipairs(fields) do argv[#argv + 1] = tostring(args[key]) end
        end
        return argv
      end,
    })
  end
  register("start", "Reset the preview at WIDTHxHEIGHT, e.g. 100x30.", { "size" })
  if opts and opts.lua == true then
    register("lua", "Run trusted Lua once in the preview UI. Returns prints, results and screen. Has filesystem access. Changes are not replayed.", { "code" })
  end
  register("screen", "Read the current rendered preview.")
  register("save", "Return the current scenario as JSON for regression tests.")
  register("inspect", "Inspect mode, focus, cursor and visible preview windows.")
  register("reload", "Rebuild if needed, reload Lua and replay the preview.")
  for name, action in pairs(preview.actions) do
    register(name, action.description, action.fields)
  end
  register("fixture", "Load scenario JSON with projects, sessions and steps. See examples/preview.json.", { "json" })

  naive.commands.add("dev", function()
    assert(naive.projects.current() == root, "Open the configured preview project first")
    naive.terminals.open({ cwd = root, command = { program, table.unpack(arguments("watch")) }, split = "right", fresh = true })
  end, "Follow and control the development preview")
end

return M
