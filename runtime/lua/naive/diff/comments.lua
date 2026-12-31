local ui = require("naive.ui")
local document = require("naive.diff.document")
local composer = require("naive.diff.composer")
local state = require("naive.diff.state")
local store = require("naive.diff.store")

local M = {}

---@class Naive.DiffComment
---@field id integer
---@field path string
---@field side "new"|"old"
---@field start_line? integer
---@field end_line? integer
---@field body string
---@field snippet string[]
---@field anchor_text? string
---@field outdated? boolean
---@field sent? boolean
---@field changed? boolean
---@field resolved? boolean

local comment_serial = 0
function M.sync_comments(model)
  local updated = 0
  for _, comment in ipairs(model.comments) do
    local anchored, current_text = document.anchor_snapshot(comment, model.files or {})
    if comment.resolved then
      comment.outdated, comment.changed = not anchored, false
    elseif comment.sent then
      local was = comment.changed == true
      if not anchored then
        comment.outdated, comment.changed = true, true
      elseif comment.anchor_text and current_text and current_text ~= comment.anchor_text then
        comment.outdated, comment.changed = false, true
      else
        comment.outdated = false
      end
      if comment.changed and not was then
        updated = updated + 1
      end
    else
      comment.outdated, comment.changed = not anchored, false
    end
  end
  return updated
end

function M.comment_at(item)
  return item and (item.comment or (item.attached_comments and item.attached_comments[1])) or nil
end

local function anchor_from_rows(doc, rows)
  local file_path, new_s, new_e, old_s, old_e
  local snippet = {}
  for _, row in ipairs(rows) do
    if row.source and row.kind ~= "hunk" then
      file_path = file_path or row.file_path
      if row.file_path == file_path then
        if row.new_line then
          new_s = new_s and math.min(new_s, row.new_line) or row.new_line
          new_e = new_e and math.max(new_e, row.new_line) or row.new_line
        elseif row.old_line then
          old_s = old_s and math.min(old_s, row.old_line) or row.old_line
          old_e = old_e and math.max(old_e, row.old_line) or row.old_line
        end
        if row.split_row then
          if row.left_source and row.left_source ~= row.right_source then
            snippet[#snippet + 1] = row.left_source.text
          end
          local src = row.right_source or row.left_source
          if src then
            snippet[#snippet + 1] = src.text
          end
        else
          snippet[#snippet + 1] = row.source.text
        end
      end
    end
  end
  if file_path then
    return {
      path = file_path,
      side = new_s and "new" or "old",
      start_line = new_s or old_s,
      end_line = new_e or old_e,
      snippet = snippet,
    }
  end
  local first = rows[1]
  if not first then
    return nil
  end
  if first.hunk and first.file_index then
    local file = doc.files_ref and doc.files_ref[first.file_index]
    local hunk = file and file.hunks[first.hunk_index]
    if file and hunk then
      local lines = {}
      for i = 2, math.min(#hunk.lines, 9) do
        lines[#lines + 1] = hunk.lines[i].text
      end
      return {
        path = file.path,
        side = hunk.first_new and "new" or "old",
        start_line = hunk.first_new or hunk.first_old,
        end_line = hunk.last_new or hunk.last_old,
        snippet = lines,
      }
    end
  end
  return first.file_path and { path = first.file_path, side = "new", snippet = {} } or nil
end

function M.add_comment(view, item, ctx)
  local model, doc = view.model, view.model.doc
  if not doc then
    return
  end
  doc.files_ref = model.files
  local selected = {}
  if ctx.mode == "x" and ctx.anchor and ctx.cursor then
    local a_row = document.row_at(doc, ctx.anchor)
    local b_row = document.row_at(doc, ctx.cursor)
    local a, b = a_row and doc.order[a_row.id], b_row and doc.order[b_row.id]
    if a and b then
      for i = math.min(a, b), math.max(a, b) do
        selected[#selected + 1] = doc.rows[i]
      end
    end
    ctx.reader:move(ctx.cursor)
  else
    selected[1] = item
  end
  local anchor = anchor_from_rows(doc, selected)
  if not anchor then
    return naive.notify("Move to a file, hunk or diff line to comment")
  end
  local title = "Comment · " .. anchor.path
  if anchor.start_line then
    local loc = anchor.end_line
        and anchor.end_line ~= anchor.start_line
        and (anchor.start_line .. "–" .. anchor.end_line)
      or tostring(anchor.start_line)
    title = title .. ":" .. loc
  end
  local body = composer.open {
    title = title,
    initial = "",
    snippet = anchor.snippet,
    status = state.target_label(model.base),
  }
  if model.scope.closed or not body or not body:find("%S") then
    return
  end
  comment_serial = comment_serial + 1
  local comment = {
    id = comment_serial,
    path = anchor.path,
    side = anchor.side,
    start_line = anchor.start_line,
    end_line = anchor.end_line,
    body = body:gsub("^%s+", ""):gsub("%s+$", ""),
    snippet = anchor.snippet,
    outdated = false,
  }
  local _, anchor_text = document.anchor_snapshot(comment, model.files or {})
  comment.anchor_text = anchor_text
  model.comments[#model.comments + 1] = comment
  store.save(model)
  state.publish(model)
  state.navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = false })
end

function M.edit_comment(view, item)
  local model, comment = view.model, M.comment_at(item)
  if not comment then
    return naive.notify("Select an inline comment to edit")
  end
  local title = "Edit comment · " .. comment.path .. (comment.start_line and (":" .. comment.start_line) or "")
  local updated = composer.open {
    title = title,
    initial = comment.body,
    snippet = comment.snippet,
    status = comment.resolved and "resolved" or (comment.changed and "updated" or nil),
  }
  if model.scope.closed or not updated or not updated:find("%S") then
    return
  end
  comment.body = updated:gsub("^%s+", ""):gsub("%s+$", "")
  comment.sent, comment.changed, comment.resolved = nil, nil, nil
  local _, anchor_text = document.anchor_snapshot(comment, model.files or {})
  comment.anchor_text = anchor_text
  store.save(model)
  state.publish(model)
  state.navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = false })
end

function M.toggle_resolve(view, item)
  local model, comment = view.model, M.comment_at(item)
  if not comment then
    return naive.notify("Select an inline comment to resolve")
  end
  comment.resolved = not comment.resolved
  if comment.resolved then
    comment.changed = false
  end
  store.save(model)
  state.publish(model)
  state.navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = comment.resolved })
  naive.notify(comment.resolved and "Comment resolved" or "Comment reopened")
end

function M.delete_comment(view, item)
  local model, comment = view.model, M.comment_at(item)
  if not comment then
    return naive.notify("Select an inline comment to delete")
  end
  for i, existing in ipairs(model.comments) do
    if existing.id == comment.id then
      table.remove(model.comments, i)
      store.save(model)
      state.publish(model)
      return naive.notify("Comment deleted")
    end
  end
end

function M.clear_comments(view)
  local model = view.model
  if #model.comments == 0 then
    return naive.notify("No inline comments to clear")
  end
  local label = #model.comments == 1 and "Clear 1 comment" or ("Clear " .. #model.comments .. " comments")
  if
    ui.select({ label, "Cancel" }, { preset = "select", header = "Inline review comments", prompt = "Confirm" })
      ~= label
    or model.scope.closed
  then
    return
  end
  model.comments = {}
  store.save(model)
  state.publish(model)
  naive.notify("Inline comments cleared")
end

---Format inline diff comments into Markdown ready for a session draft.
---@param comments Naive.DiffComment[]
---@param opts? {base?: string}
---@return string
function M.format_comments(comments, opts)
  local sections = { ("Review feedback on local diff (%s):"):format(state.target_label(opts and opts.base)) }
  for _, comment in ipairs(comments or {}) do
    local loc = comment.path
    if comment.start_line then
      loc = (comment.end_line and comment.end_line ~= comment.start_line)
          and ("%s:%d-%d"):format(loc, comment.start_line, comment.end_line)
        or ("%s:%d"):format(loc, comment.start_line)
    end
    local note = (comment.side == "old" and comment.start_line and " (removed)" or "")
      .. (comment.outdated and " [outdated]" or "")
    local block = { ("- `%s`%s"):format(loc, note) }
    if comment.snippet and #comment.snippet > 0 then
      local ext = comment.path:match("%.([^./]+)$")
      block[#block + 1] = "  ```" .. (ext and ext:lower() or "")
      for i = 1, math.min(#comment.snippet, 12) do
        block[#block + 1] = "  " .. comment.snippet[i]
      end
      block[#block + 1] = "  ```"
    end
    for line in (comment.body .. "\n"):gmatch("(.-)\n") do
      block[#block + 1] = "  " .. line
    end
    sections[#sections + 1] = table.concat(block, "\n")
  end
  return table.concat(sections, "\n\n")
end

---Compose all open inline comments into the session's draft without sending.
---@param view? table
---@return boolean
function M.send(view)
  if not view or not view.model then
    naive.notify("Open a diff view first")
    return false
  end
  local model = view.model
  if #model.comments == 0 then
    naive.notify("Add inline comments with c before composing a draft")
    return false
  end
  local open_comments = {}
  for _, c in ipairs(model.comments) do
    if not c.resolved then
      open_comments[#open_comments + 1] = c
    end
  end
  if #open_comments == 0 then
    naive.notify("All inline comments are resolved")
    return false
  end
  local session = (model.session and naive.sessions.list({ id = model.session })[1])
    or naive.sessions.list({ active = true })[1]
  if not session then
    naive.notify("No active session for draft")
    return false
  end
  local existing = naive.sessions.draft(session.id) or ""
  local formatted = M.format_comments(open_comments, { base = model.base })
  local combined = existing:find("%S") and (existing:gsub("%s+$", "") .. "\n\n" .. formatted) or formatted
  naive.sessions.set_draft(session.id, combined, { undo = true })
  for _, c in ipairs(open_comments) do
    c.sent, c.changed = true, false
    local _, anchor_text = document.anchor_snapshot(c, model.files or {})
    if anchor_text then
      c.anchor_text = anchor_text
    end
  end
  store.save(model)
  state.publish(model)
  naive.notify(("Added %d review %s to draft"):format(#open_comments, #open_comments == 1 and "comment" or "comments"))
  return true
end

return M
