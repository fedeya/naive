local M = {
  command = nil,
  timeout = 8000,
  theme = true,
}

local candidates = { "mmdr", "bm", "mmdc" }
local detected, detected_path

local function executable(name)
  if name:find("/", 1, true) then
    local stat = naive.fs.stat(name)
    return stat and stat.type == "file" and name or nil
  end
  local env = os.getenv("PATH") or ""
  for dir in env:gmatch("[^:]+") do
    local path = dir == "" and name or (dir .. "/" .. name)
    local stat = naive.fs.stat(path)
    if stat and stat.type == "file" then
      return path
    end
  end
end

local function resolve_command()
  if type(M.command) == "table" then
    return M.command[1] and executable(M.command[1]) and M.command or nil, "custom"
  end
  if type(M.command) == "string" and M.command ~= "" then
    local path = executable(M.command)
    if not path then
      return nil
    end
    local base = M.command:match("([^/]+)$") or M.command
    return path, base
  end
  local env = os.getenv("PATH") or ""
  if detected_path == env then
    return detected and detected.path, detected and detected.kind
  end
  detected_path, detected = env, nil
  for _, name in ipairs(candidates) do
    local path = executable(name)
    if path then
      detected = { path = path, kind = name }
      return path, name
    end
  end
end

local function with_theme(source, colors)
  if not M.theme or type(colors) ~= "table" then
    return source
  end
  local trimmed = source:match("^%s*(.*)$") or source
  if trimmed:sub(1, 8) == "%%{init:" or trimmed:sub(1, 4) == "---\n" or trimmed:sub(1, 5) == "---\r\n" then
    return source
  end
  local directive = naive.json.encode {
    theme = "base",
    themeVariables = {
      darkMode = colors.dark,
      background = colors.background,
      primaryColor = colors.surface,
      primaryTextColor = colors.text,
      primaryBorderColor = colors.border,
      secondaryColor = colors.panel,
      tertiaryColor = colors.surface,
      mainBkg = colors.surface,
      textColor = colors.text,
      lineColor = colors.muted,
      nodeBorder = colors.border,
      clusterBkg = colors.panel,
      clusterBorder = colors.border,
      edgeLabelBackground = colors.background,
    },
  }
  return "%%{init: " .. directive .. "}%%\n" .. source
end

local function build_invocation(cmd, kind, source, ctx)
  local colors = ctx and ctx.colors
  if type(cmd) == "table" then
    return cmd, source
  end
  if kind == "mmdr" then
    local theme = colors and not colors.dark and "default" or "dark"
    return { cmd, "-i", "-", "-e", "svg", "-t", theme }, with_theme(source, colors)
  end
  if kind == "bm" then
    local theme = colors and not colors.dark and "github-light" or "github-dark"
    return { cmd, "--theme", theme }, source
  end
  if kind == "mmdc" then
    local theme = colors and not colors.dark and "default" or "dark"
    return { cmd, "-i", "-", "-o", "-", "-e", "png", "-t", theme, "-b", "transparent", "-s", "2", "-q" },
      with_theme(source, colors)
  end
  return { cmd }, source
end

function M.reset()
  detected, detected_path = nil, nil
end

---@param source string
---@param ctx {language: string, colors: table, scheme?: string}
---@return Naive.FencedBlockResult?
function M.render(source, ctx)
  if type(source) ~= "string" or not source:find("%S") then
    return nil
  end
  local cmd, kind = resolve_command()
  if not cmd then
    return nil
  end
  local argv, input = build_invocation(cmd, kind, source, ctx)
  local result = naive.system(argv, { cwd = "/", stdin = input, timeout = M.timeout, binary = true })
  if not result or result.code ~= 0 or type(result.stdout) ~= "string" or #result.stdout == 0 then
    return nil
  end
  local image = naive.image.decode(result.stdout)
  if not image then
    return nil
  end
  return { image = image, alt = "Mermaid diagram" }
end

if naive.role ~= "daemon" then
  require("naive.markdown").register("mermaid", function(source, ctx)
    return M.render(source, ctx)
  end)
end

return M
