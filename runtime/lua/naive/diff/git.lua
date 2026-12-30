local render = require("naive.diff.render")

local M = {}

---@class Naive.DiffHunk
---@field key string
---@field file string
---@field file_index integer
---@field hunk_index integer
---@field header string
---@field scope string
---@field lines Naive.DiffLine[]
---@field old_start? integer
---@field new_start? integer
---@field first_new? integer
---@field last_new? integer
---@field first_old? integer
---@field last_old? integer
---@field hidden_before? integer
---@field highlighted? table[]
---@field word_ranges? table<integer, {start: integer, stop: integer}[]>
---@field renderer? function

---@class Naive.DiffFile
---@field key string
---@field path string
---@field old_path? string
---@field status "modified"|"added"|"deleted"|"renamed"
---@field binary boolean
---@field generated boolean
---@field untracked? boolean
---@field additions integer
---@field deletions integer
---@field hunks Naive.DiffHunk[]

---@class Naive.ParsedDiff
---@field files Naive.DiffFile[]
---@field additions integer
---@field deletions integer

---@class Naive.DiffSpec
---@field mode "unstaged"|"staged"|"all"|"range"|"commit"|"base"
---@field ref? string
---@field paths string[]
---@field label string

local generated_names = {
  ["Cargo.lock"] = true,
  ["package-lock.json"] = true,
  ["pnpm-lock.yaml"] = true,
  ["yarn.lock"] = true,
  ["bun.lock"] = true,
  ["bun.lockb"] = true,
  ["go.sum"] = true,
  ["poetry.lock"] = true,
  ["uv.lock"] = true,
  ["Gemfile.lock"] = true,
  ["composer.lock"] = true,
  ["flake.lock"] = true,
}

local MAX_UNTRACKED = 40

function M.is_generated(path)
  local name = path:match("([^/]+)$") or path
  return generated_names[name] == true
    or name:match("%.min%.js$") ~= nil
    or name:match("%.min%.css$") ~= nil
    or name:match("%.snap$") ~= nil
end

local function strip_header_path(text)
  return ((text:match("^([^\t]+)") or text):gsub("^a/", ""):gsub("^b/", ""))
end

local function failure_message(result)
  local msg = (result and (result.error or result.stderr) or ""):gsub("^%s+", ""):gsub("%s+$", "")
  return msg ~= "" and msg or "git diff failed"
end

local function run_git(cwd, host, argv, stdin)
  local res = naive.host.system(argv, { cwd = cwd, host = host, stdin = stdin, timeout = 10000 })
  if not res or res.error or res.code ~= 0 then
    return false, failure_message(res)
  end
  return true
end

---Parse unified `git diff` output into files and hunks, reusing highlight caches when possible.
---@param patch string
---@param previous_files? Naive.DiffFile[]
---@param opts? {untracked?: table<string, boolean>}
---@return Naive.ParsedDiff
function M.parse(patch, previous_files, opts)
  local untracked = opts and opts.untracked or nil
  local prior = {}
  for _, file in ipairs(previous_files or {}) do
    for _, hunk in ipairs(file.hunks or {}) do
      prior[hunk.key] = hunk
    end
  end

  local files, total_additions, total_deletions = {}, 0, 0
  if type(patch) ~= "string" or patch == "" then
    return { files = files, additions = 0, deletions = 0 }
  end

  local current_file, current_hunk
  local function start_file(path, old_path)
    current_hunk = nil
    current_file = {
      key = "",
      path = path or "",
      old_path = old_path,
      status = "modified",
      binary = false,
      generated = false,
      additions = 0,
      deletions = 0,
      hunks = {},
    }
    files[#files + 1] = current_file
  end

  for _, line in ipairs(render.parse_lines(patch)) do
    local text = line.text or ""
    if line.kind == "header" and text:match("^diff ") then
      local a_path, b_path = text:match("^diff %-%-git a/(.-) b/(.+)$")
      start_file(b_path or a_path or line.path or "", a_path)
    elseif line.kind == "header" then
      if not current_file then
        start_file(line.path or "")
      end
      local minus, plus = text:match("^%-%-%- (.+)$"), text:match("^%+%+%+ (.+)$")
      if minus then
        local clean = minus:match("^([^\t]+)") or minus
        if clean == "/dev/null" then
          current_file.status = "added"
        else
          current_file.old_path = strip_header_path(clean)
          if current_file.path == "" then
            current_file.path = current_file.old_path
          end
        end
      elseif plus then
        local clean = plus:match("^([^\t]+)") or plus
        if clean == "/dev/null" then
          current_file.status = "deleted"
        else
          current_file.path = strip_header_path(clean)
        end
      end
    elseif line.kind == "file" then
      if not current_file then
        start_file(line.path or "")
      end
      local from, to = text:match("^rename from (.+)$"), text:match("^rename to (.+)$")
      if from then
        current_file.old_path, current_file.status = from, "renamed"
      elseif to then
        current_file.path, current_file.status = to, "renamed"
      elseif text:match("^new file mode ") then
        current_file.status = "added"
      elseif text:match("^deleted file mode ") then
        current_file.status = "deleted"
      elseif text:match("^Binary files ") or text:match("^GIT binary patch") then
        current_file.binary = true
      end
    elseif line.kind == "hunk" then
      if not current_file then
        start_file(line.path or "patch")
      end
      local old_start, new_start = text:match("^@@ %-(%d+)[^ ]* %+(%d+)")
      local index = #current_file.hunks + 1
      current_hunk = {
        key = "",
        file = "",
        file_index = #files,
        hunk_index = index,
        header = text,
        scope = text:match("^@@ [^@]+ @@%s*(.*)$") or "",
        lines = { line },
        old_start = tonumber(old_start),
        new_start = tonumber(new_start),
      }
      current_file.hunks[index] = current_hunk
    elseif current_hunk then
      current_hunk.lines[#current_hunk.lines + 1] = line
      if line.kind == "added" then
        current_file.additions, total_additions = current_file.additions + 1, total_additions + 1
      elseif line.kind == "removed" then
        current_file.deletions, total_deletions = current_file.deletions + 1, total_deletions + 1
      end
      if line.new_line then
        current_hunk.first_new = current_hunk.first_new or line.new_line
        current_hunk.last_new = line.new_line
      end
      if line.old_line then
        current_hunk.first_old = current_hunk.first_old or line.old_line
        current_hunk.last_old = line.old_line
      end
    end
  end

  for i, file in ipairs(files) do
    if file.path == "" then
      file.path = file.old_path or ("file-" .. i)
    end
    file.key, file.generated = "file:" .. file.path, M.is_generated(file.path)
    if untracked and untracked[file.path] then
      file.untracked, file.status = true, "added"
    end
    local prev_end
    for j, hunk in ipairs(file.hunks) do
      local old_start, new_start = hunk.header:match("^@@ %-(%d+)[^ ]* %+(%d+)")
      local location = old_start and (old_start .. "," .. new_start) or ("part" .. j)
      hunk.file, hunk.file_index, hunk.hunk_index = file.key, i, j
      hunk.key = "hunk:" .. location .. ":" .. j .. ":" .. file.path
      if prev_end and hunk.first_new and hunk.first_new > prev_end + 1 then
        hunk.hidden_before = hunk.first_new - prev_end - 1
      end
      prev_end = hunk.last_new or prev_end
      local old = prior[hunk.key]
      if render.reusable(hunk, old) then
        hunk.highlighted, hunk.word_ranges, hunk.renderer = old.highlighted, old.word_ranges, old.renderer
      end
    end
  end

  return { files = files, additions = total_additions, deletions = total_deletions }
end

---Build a minimal unified patch for a single hunk suitable for `git apply`.
---@param file Naive.DiffFile
---@param hunk Naive.DiffHunk
---@return string
function M.hunk_patch(file, hunk)
  local out = {
    file.status == "added" and "--- /dev/null" or ("--- a/" .. (file.old_path or file.path)),
    file.status == "deleted" and "+++ /dev/null" or ("+++ b/" .. file.path),
  }
  for _, line in ipairs(hunk.lines) do
    out[#out + 1] = line.raw or line.text
  end
  return table.concat(out, "\n") .. "\n"
end

---Parse a `:diff` argument string into mode, ref, paths and display label.
---@param arg? string
---@return Naive.DiffSpec
function M.parse_args(arg)
  local raw = type(arg) == "string" and (arg:gsub("^%s+", ""):gsub("%s+$", "")) or ""
  local head, tail = raw:match("^(.-)%s+%-%-%s+(.*)$")
  if head then
    head = head:gsub("%s+$", "")
  else
    tail = raw:match("^%-%-%s+(.*)$") or ""
    head = tail ~= "" and "" or raw
  end

  local paths = {}
  for token in tail:gmatch("%S+") do
    paths[#paths + 1] = token
  end

  local mode, ref, label
  if head == "" or head == "unstaged" then
    mode, label = "unstaged", "unstaged"
  elseif head == "staged" or head == "--staged" or head == "--cached" then
    mode, label = "staged", "staged"
  elseif head == "all" or head == "HEAD" then
    mode, ref, label = "all", "HEAD", "all (HEAD)"
  elseif head == "last" then
    mode, ref, label = "range", "HEAD~1..HEAD", "last commit"
  elseif head:find("%.%.", 1, false) or head:match("^HEAD[~^]") then
    mode, ref, label = "range", head, head
  elseif #head >= 7 and #head <= 40 and head:match("^[0-9a-fA-F]+$") then
    mode, ref, label = "commit", head, head:sub(1, 7)
  else
    mode, ref, label = "base", head, head
  end
  if #paths > 0 then
    label = label .. " · " .. table.concat(paths, " ")
  end
  return { mode = mode, ref = ref, paths = paths, label = label }
end

---Build the `git diff` / `git show` command array for an optional `:diff` target string.
---@param base? string
---@param context? integer
---@return string[]
function M.diff_command(base, context)
  local spec = M.parse_args(base)
  local cmd = spec.mode == "commit"
      and { "git", "-c", "core.quotepath=false", "show", "--format=", "--patch", "--no-color", "--no-ext-diff" }
    or { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff" }
  if type(context) == "number" and context >= 0 and context ~= 3 then
    cmd[#cmd + 1] = ("-U%d"):format(math.floor(context))
  end
  if spec.mode == "staged" then
    cmd[#cmd + 1] = "--cached"
  elseif spec.mode == "all" then
    cmd[#cmd + 1] = "HEAD"
  elseif spec.mode == "range" or spec.mode == "commit" then
    cmd[#cmd + 1], cmd[#cmd + 2] = "--end-of-options", spec.ref
  elseif spec.mode == "base" then
    cmd[#cmd + 1], cmd[#cmd + 2], cmd[#cmd + 3] = "--merge-base", "--end-of-options", spec.ref
  end
  cmd[#cmd + 1] = "--"
  for _, path in ipairs(spec.paths) do
    cmd[#cmd + 1] = path
  end
  return cmd
end

---Build the command to list untracked non-ignored files in the working tree.
function M.untracked_command(paths)
  local cmd = { "git", "-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard" }
  if paths and #paths > 0 then
    cmd[#cmd + 1] = "--"
    for _, path in ipairs(paths) do
      cmd[#cmd + 1] = path
    end
  end
  return cmd
end

---Build the command to synthesize a unified diff for an untracked file.
function M.untracked_diff_command(path)
  return {
    "git",
    "-c",
    "core.quotepath=false",
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-index",
    "--",
    "/dev/null",
    path,
  }
end

local function load_untracked_patches(cwd, host, paths)
  local limit, combined, set = math.min(#paths, MAX_UNTRACKED), {}, {}
  for start = 1, limit, 4 do
    local stop = math.min(limit, start + 3)
    local batch = {}
    for i = start, stop do
      local path = paths[i]
      set[path] = true
      batch[#batch + 1] = function()
        local res = naive.host.system(M.untracked_diff_command(path), { cwd = cwd, host = host, timeout = 8000 })
        if not res or res.error or (res.code ~= 0 and res.code ~= 1) then
          return ""
        end
        local out = res.stdout or ""
        if out == "" and res.code == 0 then
          return ("diff --git a/%s b/%s\nnew file mode 100644\n--- /dev/null\n+++ b/%s\n"):format(path, path, path)
        end
        return out
      end
    end
    local outs = { naive.task.all(batch) }
    for i = 1, #batch do
      if outs[i] and outs[i] ~= "" then
        combined[#combined + 1] = outs[i]
      end
    end
  end
  return table.concat(combined, ""), set
end

---Load `git diff` output in a managed task, including untracked files for working tree diffs.
function M.load(cwd, host, base, context)
  local spec = M.parse_args(base)
  local res = naive.host.system(M.diff_command(base, context), { cwd = cwd, host = host, timeout = 15000 })
  if not res or res.error or res.code ~= 0 then
    return nil, failure_message(res)
  end
  local patch = res.stdout or ""
  if spec.mode ~= "unstaged" and spec.mode ~= "all" then
    return patch, nil, { untracked = {} }
  end
  local list_res = naive.host.system(M.untracked_command(spec.paths), { cwd = cwd, host = host, timeout = 5000 })
  if not list_res or list_res.error or list_res.code ~= 0 then
    return patch, nil, { untracked = {} }
  end
  local paths = {}
  for line in ((list_res.stdout or "") .. "\n"):gmatch("(.-)\n") do
    line = line:gsub("\r$", "")
    if line ~= "" then
      paths[#paths + 1] = line
    end
  end
  if #paths == 0 then
    return patch, nil, { untracked = {} }
  end
  local extra, set = load_untracked_patches(cwd, host, paths)
  if extra ~= "" then
    patch = (patch ~= "" and patch:sub(-1) ~= "\n") and (patch .. "\n" .. extra) or (patch .. extra)
  end
  return patch, nil, { untracked = set }
end

---Resolve the repository root for a working directory in a task.
function M.root(cwd, host)
  local res = naive.host.system({ "git", "rev-parse", "--show-toplevel" }, { cwd = cwd, host = host, timeout = 5000 })
  local root = (res and not res.error and res.code == 0) and (res.stdout or ""):gsub("[\r\n]+$", "") or ""
  return root ~= "" and root or nil
end

---Resolve the repository's default branch name (falling back to `"main"`) in a task.
function M.default_branch(cwd, host)
  local res = naive.host.system(
    { "git", "symbolic-ref", "--short", "refs/remotes/origin/HEAD" },
    { cwd = cwd, host = host, timeout = 3000 }
  )
  local ref = (res and not res.error and res.code == 0) and (res.stdout or ""):gsub("[\r\n]+$", "") or ""
  local short = ref:match("^[^/]+/(.+)$") or ref
  return short ~= "" and short or "main"
end

---List recent local and origin Git branch names for command completion.
function M.refs(cwd, host, done)
  naive.host.system({
    "git",
    "for-each-ref",
    "--sort=-committerdate",
    "--count=16",
    "--format=%(refname:short)",
    "refs/heads",
    "refs/remotes/origin",
  }, { cwd = cwd, host = host, timeout = 3000 }, function(res)
    if res.error or res.code ~= 0 then
      return done {}
    end
    local refs, seen = {}, {}
    for line in ((res.stdout or "") .. "\n"):gmatch("(.-)\n") do
      local name = line:gsub("\r$", "")
      if name ~= "" and name ~= "origin/HEAD" and name ~= "origin" and not seen[name] then
        seen[name], refs[#refs + 1] = true, name
      end
    end
    done(refs)
  end)
end

---Revert a single unstaged hunk with `git apply -R`.
function M.revert_hunk(cwd, host, file, hunk)
  return run_git(cwd, host, { "git", "apply", "-R", "--unidiff-zero", "-" }, M.hunk_patch(file, hunk))
end

---Stage a single unstaged hunk (or untracked file).
function M.stage_hunk(cwd, host, file, hunk)
  if file.untracked then
    return M.stage_file(cwd, host, file)
  end
  return run_git(cwd, host, { "git", "apply", "--cached", "--unidiff-zero", "-" }, M.hunk_patch(file, hunk))
end

---Unstage a single staged hunk with `git apply --cached -R`.
function M.unstage_hunk(cwd, host, file, hunk)
  return run_git(cwd, host, { "git", "apply", "--cached", "-R", "--unidiff-zero", "-" }, M.hunk_patch(file, hunk))
end

---Stage a file with `git add -- <path>`.
function M.stage_file(cwd, host, file)
  return run_git(cwd, host, { "git", "add", "--", file.path })
end

---Unstage a file with `git reset HEAD -- <path>`.
function M.unstage_file(cwd, host, file)
  return run_git(cwd, host, { "git", "reset", "HEAD", "--", file.path })
end

return M
