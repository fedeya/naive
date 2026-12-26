-- Ask an agent to split a pull request into steps, in the order to read them.
local M = {
  steps = 7,
  files = 300,        -- In one question.
  patch_bytes = 4000, -- Per file. Also limits the description.
  bytes = 80000,      -- Shared by the patches in one question.
  timeout = 120000,
  other = "Other files",
}

M.prompt = [[Choose the order in which a reviewer should read this pull request. Group the files that belong to the same idea into steps, starting with the change that explains the rest. Leave tests, documentation, lockfiles and generated files for the end unless they are the point of the change. Use at most 6 steps, and a single one for a small change. Put every file in exactly one step by its id, in reading order. Title each step with what it does in at most 8 words, in the language of the pull request title.]]

M.schema = {
  type = "object", required = { "steps" }, additionalProperties = false,
  properties = { steps = { type = "array", items = {
    type = "object", required = { "title", "files" }, additionalProperties = false,
    properties = { title = { type = "string" }, files = { type = "array", items = { type = "integer" } } },
  } } },
}

-- Keep whole characters so the text stays valid UTF-8.
local function shorten(text, bytes)
  if #text <= bytes then return text end
  return text:sub(1, utf8.offset(text, 0, bytes + 1) - 1)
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
      id = i, path = file.filename, status = file.status, additions = file.additions, deletions = file.deletions,
      patch = patch,
    }
  end
  local body = type(pr.data.body) == "string" and shorten(pr.data.body, M.patch_bytes) or nil
  return { title = pr.data.title, description = body, files = files }, partial
end

---Steps with positions in `pr.files`. The answer is untrusted. Every file of
---the diff appears once, including those the agent left out.
---@return {title: string, files: integer[]}[]? steps Nil without a usable step.
function M.parse(pr, answer)
  local steps, seen = {}, {}
  for _, item in ipairs(type(answer.steps) == "table" and answer.steps or {}) do
    local step = type(item) == "table" and type(item.title) == "string" and type(item.files) == "table"
      and { title = item.title:gsub("[%c%s]+", " "), files = {} }
    if step and step.title:find("%S") and #steps < M.steps then
      for _, id in ipairs(item.files) do
        local position = math.tointeger(id)
        if position and pr.files[position] and not seen[position] then
          seen[position] = true
          step.files[#step.files + 1] = position
        end
      end
      if #step.files > 0 then steps[#steps + 1] = step end
    end
  end
  if #steps == 0 then return end
  local rest = {}
  for position in ipairs(pr.files) do
    if not seen[position] then rest[#rest + 1] = position end
  end
  if #rest > 0 then steps[#steps + 1] = { title = M.other, files = rest } end
  return steps
end

---Ask once per revision. A failure can be retried.
---@param pr table The shared model of the review.
---@param changed fun()
function M.find(pr, changed)
  local guide = { status = "loading", agent = naive.agent.default(), started = os.time() }
  local input, partial = M.input(pr)
  pr.guide = guide
  -- Each tick redraws the elapsed time.
  local function tick()
    if pr.guide ~= guide or guide.status ~= "loading" then return end
    changed()
    naive.defer(1000, tick)
  end
  tick()
  guide.task = naive.task.spawn(function()
    local answer, err = naive.agent.ask {
      prompt = M.prompt, input = input, schema = M.schema, timeout = M.timeout,
    }
    if pr.guide ~= guide then return end
    guide.steps, guide.partial = answer and M.parse(pr, answer), partial
    guide.status = guide.steps and "ready" or "failed"
    guide.error = err or guide.agent .. " gave no usable order"
    if not guide.steps then naive.notify("Reading order · " .. guide.error) end
    changed()
  end)
end

---Stop a question on its way, along with its program. Call from an action.
---@return boolean stopped
function M.cancel(pr)
  local guide = pr.guide
  if not guide or guide.status ~= "loading" then return false end
  pr.guide = nil
  guide.task:cancel()
  return true
end

---What to pin below the list while there is no order to show.
---@return string? text
---@return string? style
function M.status(pr)
  local guide = pr.guide
  if not guide then return end
  if guide.status == "loading" then
    local seconds = os.time() - guide.started
    return ("◷ Asking %s for a reading order… %ds · gk cancels"):format(guide.agent, seconds), "muted"
  end
  if guide.status == "failed" then return "Reading order · " .. guide.error, "warning" end
end

---The steps this view shows, or nil while it follows the patch.
function M.shown(pr)
  if pr.guide and not pr.patch_order then return pr.guide.steps end
end

function M.key(index) return "step:" .. index end

---The position of every file, in the order this view shows them.
function M.positions(pr)
  local positions = {}
  for _, step in ipairs(M.shown(pr) or {}) do
    table.move(step.files, 1, #step.files, #positions + 1, positions)
  end
  if #positions == 0 then
    for i in ipairs(pr.files or {}) do positions[i] = i end
  end
  return positions
end

---The step that contains a file.
function M.step(pr, position)
  for index, step in ipairs(M.shown(pr) or {}) do
    for _, file in ipairs(step.files) do
      if file == position then return index end
    end
  end
end

---The next or previous title, wrapping at the ends. Going back from inside a
---step stops at its own title first.
---@param step 1|-1
function M.jump(pr, item, step)
  local count = #M.shown(pr)
  local index = item and (item.step or item.file and M.step(pr, item.file))
  if not index then return M.key(step > 0 and 1 or count) end
  if step < 0 and not item.step then return M.key(index) end
  return M.key((index + step - 1) % count + 1)
end

return M
