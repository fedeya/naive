local M = {}

---@type table<string, string>
M.filenames = {
  ["cargo.lock"] = "toml",
  ["cmakelists.txt"] = "cmake",
  containerfile = "docker",
  gemfile = "rb",
  gnumakefile = "make",
  podfile = "rb",
  rakefile = "rb",
  vagrantfile = "rb",
  [".bashrc"] = "bash",
  [".bash_profile"] = "bash",
  [".bash_logout"] = "bash",
  [".profile"] = "sh",
  [".zshrc"] = "bash",
  [".zprofile"] = "bash",
  [".zshenv"] = "bash",
  [".gitconfig"] = "ini",
  [".editorconfig"] = "ini",
  [".npmrc"] = "ini",
}

---Infer a syntax highlighter language tag from a file path or basename.
---@param path? string
---@return string
function M.language(path)
  if type(path) ~= "string" or path == "" then
    return ""
  end
  local name = path:match("[^/\\]+$") or path
  local lower = name:lower()
  if M.filenames[lower] then
    return M.filenames[lower]
  end
  if lower:match("^dockerfile%.") or lower:match("^containerfile%.") then
    return "docker"
  end
  if lower:match("^makefile%.") or lower:match("^gnumakefile%.") then
    return "make"
  end
  if lower == ".env" or lower:match("^%.env%.") then
    return "dotenv"
  end
  if lower:sub(1, 1) == "." and not lower:find(".", 2, true) then
    return lower:sub(2)
  end
  local ext = lower:match("%.([^.]+)$")
  if ext then
    return ext
  end
  return lower
end

if naive and naive.syntax then
  naive.syntax.language = M.language
end

return M
