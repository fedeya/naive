-- Ask an agent which files of a pull request to read first.
local M = {
  limit = 5,
  files = 300,        -- Paths in one question.
  patch_bytes = 4000, -- Per file.
  bytes = 80000,      -- Shared by the patches in one question.
}

M.prompt = [[Help a reviewer decide where to start reading a pull request. Choose the files where a mistake would matter most or that explain the rest of the change, most important first. Skip generated files, lockfiles and mechanical edits. Choose at most %d, and fewer when the change is small. Copy each path exactly. Give each a reason of at most 12 words about what to check, in the language of the title.]]

M.schema = {
  type = "object", required = { "files" }, additionalProperties = false,
  properties = { files = { type = "array", items = {
    type = "object", required = { "path", "reason" }, additionalProperties = false,
    properties = { path = { type = "string" }, reason = { type = "string" } },
  } } },
}

-- Cut at a line break so the text stays valid UTF-8.
local function shorten(patch, bytes)
  if #patch <= bytes then return patch end
  return patch:sub(1, bytes):match("^(.*)\n") or ""
end

---What the agent gets to see, and whether that leaves part of the diff out.
function M.input(pr)
  local files, room = {}, M.bytes
  local partial = #pr.files > M.files or #pr.files < pr.data.changedFiles
  for i = 1, math.min(#pr.files, M.files) do
    local file = pr.files[i]
    local patch = type(file.patch) == "string" and file.patch or nil
    if patch then
      local short = shorten(patch, math.min(room, M.patch_bytes))
      partial = partial or #short < #patch
      room, patch = room - #short, short ~= "" and short or nil
    end
    files[i] = {
      path = file.filename, status = file.status, additions = file.additions, deletions = file.deletions, patch = patch,
    }
  end
  return { title = pr.data.title, files = files }, partial
end

---Reasons by path. The answer is untrusted, so keep only files of this diff.
function M.reasons(pr, answer)
  local known, reasons, count = {}, {}, 0
  for _, file in ipairs(pr.files) do known[file.filename] = true end
  for _, item in ipairs(type(answer.files) == "table" and answer.files or {}) do
    local path, reason
    if type(item) == "table" then path, reason = item.path, item.reason end
    if count < M.limit and path and known[path] and not reasons[path] and type(reason) == "string" then
      reasons[path] = reason:gsub("[%c%s]+", " ")
      count = count + 1
    end
  end
  return reasons, count
end

---Ask once per revision. A failure can be retried.
---@param pr table The shared model of the review.
---@param changed fun()
function M.find(pr, changed)
  local guide = { status = "loading", agent = naive.agent.default() }
  pr.guide = guide
  changed()
  local input, partial = M.input(pr)
  local answer, err = naive.agent.ask {
    prompt = (M.prompt:gsub("%%d", tostring(M.limit))), input = input, schema = M.schema,
  }
  -- A new revision or a closed review drops the question.
  if pr.closed or pr.guide ~= guide then return end
  if answer then
    guide.status, guide.partial = "ready", partial
    guide.reasons, guide.count = M.reasons(pr, answer)
  else
    guide.status, guide.error = "failed", err
  end
  changed()
end

---The key of the next marked file after a position, wrapping at the end.
function M.next(pr, position)
  local first
  for i, file in ipairs(pr.files) do
    if pr.guide.reasons[file.filename] then
      if i > position then return file.key end
      first = first or file.key
    end
  end
  return first
end

return M
