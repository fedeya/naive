-- Opt in for one trusted checkout. The agent never supplies an executable,
-- config file or working directory. Each call addresses the same preview.
local M = {}

function M.setup(root)
  assert(type(root) == "string" and root:sub(1, 1) == "/", "expected an absolute worktree directory")
  root = root:gsub("/+$", "")
  local program = root .. "/scripts/preview"
  local function register(command, description, fields)
    local schema
    if fields then
      local properties = {}
      for _, key in ipairs(fields) do
        local number = key == "x" or key == "y" or key == "ms"
        properties[key] = { type = number and "integer" or "string" }
      end
      schema = { type = "object", properties = properties, required = fields, additionalProperties = false }
    end
    naive.tools.register("dev_" .. command, {
      cwd = root, program = program, description = description, input_schema = schema,
      instructions = command == "start" and
        "Review UI changes with dev_start, dev_keys and dev_screen in the isolated preview. Coordinates are zero-based." or nil,
      run = function(_, args)
        local argv = { command }
        for key in pairs(args) do assert(schema and schema.properties[key], "unexpected argument") end
        if fields then
          argv[2] = command == "start" and "--size" or "--"
          for _, key in ipairs(fields) do
            local v = args[key]
            local kind = schema.properties[key].type
            assert(type(v) == kind or (kind == "integer" and math.type(v) == "integer" and v >= 0), "invalid " .. key)
            if key == "size" then assert(v:match("^%d+x%d+$"), "expected WIDTHxHEIGHT") end
            argv[#argv + 1] = tostring(v)
          end
        end
        return argv
      end,
    })
  end
  register("start", "Reset the preview at WIDTHxHEIGHT, e.g. 100x30.", { "size" })
  register("screen", "Read the current rendered preview.")
  register("save", "Return the current scenario as JSON for regression tests.")
  register("inspect", "Inspect mode, focus, cursor and visible preview windows.")
  register("reload", "Rebuild if needed, reload Lua and replay the preview.")
  register("keys", "Press keys such as <leader>s, <Esc> or <CR>.", { "keys" })
  register("type", "Type literal text into the preview.", { "text" })
  register("resize", "Resize to WIDTHxHEIGHT.", { "size" })
  register("click", "Click a zero-based preview cell.", { "x", "y" })
  register("scroll", "Scroll up or down at a preview cell.", { "x", "y", "direction" })
  register("fixture", "Load scenario JSON with projects, sessions and steps. See examples/preview.json.", { "json" })
  register("reply", "Finish a simulated turn with a message.", { "text" })
  register("error", "Fail a simulated turn.", { "text" })
  register("approval", "Request approval in a simulated turn.", { "text" })
  register("wait", "Wait up to 5000 ms for a delayed action.", { "ms" })

  naive.commands.add("dev", function()
    assert(naive.projects.current() == root, "Open the configured preview project first")
    naive.terminals.open({ cwd = root, command = { program, "watch" }, split = "right", fresh = true })
  end, "Follow and control the development preview")
end

return M
