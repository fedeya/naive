-- Keep failed submissions for this client run. Only primitive destination
-- fields and the text outlive a window, never the PR, buffer or thread tree.
local ui = require("naive.ui")
local document = require("naive.review.document")
local M = {}
local saved, serial = {}, 0

local function belongs(view, draft)
  return view.repo:lower() == draft.repo:lower() and view.number == draft.number
end

local function available(draft)
  return not draft.busy and (not draft.id or saved[draft.id] == draft)
end

function M.reject(draft, reason)
  draft.busy = nil
  if not draft.id then
    serial = serial + 1
    draft.id = serial
    saved[serial] = draft
  end
  naive.notify(
    draft.kind .. " saved in :review · " .. draft.repo .. " #" .. draft.number .. " · " .. reason,
    { kind = "error" }
  )
end

function M.posted(draft)
  if draft.id then
    saved[draft.id] = nil
  end
  draft.busy = nil
end

function M.valid(view, draft)
  if
    not belongs(view, draft)
    or not view.data
    or draft.revision.id ~= view.data.id
    or not document.same_revision(view, draft.revision)
  then
    return false
  end
  if not draft.thread then
    return true
  end
  if view.errors.threads then
    return false
  end
  for _, thread in ipairs(view.threads or {}) do
    if document.same_thread(draft.thread, thread) then
      return thread.viewerCanReply == true
    end
  end
  return false
end

local function compose(view, draft, submit)
  local label = draft.thread and "Reply #" .. draft.number or "Post to " .. draft.repo .. " #" .. draft.number
  local body = ui.input(label .. " · Enter sends" .. (draft.target and " · " .. draft.target or ""), draft.body)
  if not available(draft) or not body or not body:find("%S") then
    return
  end
  draft.body, draft.busy = body, true
  submit(view, draft)
end

function M.write(view, item, submit)
  local data = view.data
  local draft = {
    repo = view.repo,
    number = view.number,
    kind = "Comment",
    revision = {
      id = data.id,
      headRefOid = data.headRefOid,
      baseRefOid = data.baseRefOid,
      headRefName = data.headRefName,
      baseRefName = data.baseRefName,
    },
  }
  if item then
    local t = item.thread
    if not t then
      return naive.notify("Select a review thread to reply")
    end
    if not t.viewerCanReply then
      return naive.notify("Replies are unavailable on this thread")
    end
    local line = tonumber(t.line) or tonumber(t.originalLine)
    draft.kind = "Reply"
    draft.target = t.path:gsub("%c", " ") .. (line and ":" .. line or "")
    draft.thread = {
      id = t.id,
      path = t.path,
      line = t.line,
      startLine = t.startLine,
      originalLine = t.originalLine,
      diffSide = t.diffSide,
      isOutdated = t.isOutdated,
    }
    draft.fold, draft.projection = item.fold or item.parent, view.document.buffer.key
  end
  compose(view, draft, submit)
end

local function recover(view, draft, submit)
  if not available(draft) then
    return
  end
  local function run(action)
    return function()
      ui.close()
      if available(draft) then
        action()
      end
    end
  end
  local function retry()
    if view.loading or view.writing or view.error or not M.valid(view, draft) then
      return naive.notify("Original destination unavailable · copy the text from :review")
    end
    compose(view, draft, submit)
  end
  local function edit()
    local body = ui.input("Local text · Enter saves · clear to discard", draft.body)
    if not body or not available(draft) then
      return
    end
    if body == "" then
      saved[draft.id] = nil
    else
      draft.body = body
    end
  end
  local function copy()
    require("naive.clipboard").copy(draft.body)
  end
  ui.float {
    mode = "normal",
    keys = { n = { e = run(edit), y = run(copy), s = run(retry), q = ui.close } },
    render = function(ctx)
      return {
        width = math.min(76, ctx.width),
        height = 10,
        view = ui.frame {
          title = " Recover " .. draft.kind:lower() .. " · #" .. draft.number .. " ",
          footer = " Esc keep ",
          style = "accent",
          ui.text {
            " " .. (draft.target or draft.repo) .. " · " .. draft.revision.headRefOid:sub(1, 12),
            draft.thread and (" Thread " .. draft.thread.id) or " PR conversation",
            " " .. draft.body:gsub("%c", " "),
            "",
            " y  Copy text",
            " e  Edit locally or clear",
            " s  Review and send to original destination…",
            " Check GitHub before retrying a failed request.",
          },
        },
      }
    end,
  }
end

function M.menu(view, items, submit)
  local ids = {}
  for id, draft in pairs(saved) do
    if belongs(view, draft) and available(draft) then
      ids[#ids + 1] = id
    end
  end
  table.sort(ids)
  for _, id in ipairs(ids) do
    local draft = saved[id]
    local label = "Recover " .. draft.kind:lower() .. " " .. id
    if draft.target then
      label = label .. " · " .. draft.target
    end
    items[#items + 1] = {
      label,
      function()
        recover(view, draft, submit)
      end,
    }
  end
end

return M
