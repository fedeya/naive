local ui = require("naive.ui")
local git = require("naive.diff.git")
local document = require("naive.diff.document")
local composer = require("naive.diff.composer")
local render = require("naive.diff.render")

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

local resources, windows = naive.resources, naive.windows
local diff_kind = {}
local models = setmetatable({}, { __mode = "k" })
local review_store = {}
local review_order = {}
local REVIEW_STORE_LIMIT = 64
local comment_serial = 0
local context_steps = { 3, 12, 40, 99999 }

local function store_key(host, dir, base)
  return (host or "") .. "\0" .. (dir or "") .. "\0" .. (base or "")
end

local function remove_review_entry(key)
  if review_store[key] == nil then
    return
  end
  review_store[key] = nil
  for i = #review_order, 1, -1 do
    if review_order[i] == key then
      table.remove(review_order, i)
      break
    end
  end
end

local function touch_review_entry(key, value)
  for i = #review_order, 1, -1 do
    if review_order[i] == key then
      table.remove(review_order, i)
      break
    end
  end
  review_store[key] = value
  review_order[#review_order + 1] = key
  while #review_order > REVIEW_STORE_LIMIT do
    local oldest = table.remove(review_order, 1)
    review_store[oldest] = nil
  end
end

local function has_review_state(model)
  return #(model.comments or {}) > 0 or next(model.reviewed or {}) ~= nil or (model.context or 3) ~= 3
end

local function save_review_state(model)
  local dir = model.root or model.cwd
  if not dir then
    return
  end
  local key = store_key(model.host, dir, model.base)
  if not has_review_state(model) then
    remove_review_entry(key)
    if model.cwd and model.cwd ~= dir then
      local cwd_key = store_key(model.host, model.cwd, model.base)
      local cwd_saved = review_store[cwd_key]
      if cwd_saved and #(cwd_saved.comments or {}) == 0 and next(cwd_saved.reviewed or {}) == nil and (cwd_saved.context or 3) == 3 then
        remove_review_entry(cwd_key)
      end
    end
    return
  end
  touch_review_entry(key, {
    comments = model.comments,
    reviewed = model.reviewed,
    context = model.context,
  })
end

local function restore_review_state(model)
  local dir = model.root or model.cwd
  if not dir then
    return
  end
  local saved = review_store[store_key(model.host, dir, model.base)]
    or (model.cwd and review_store[store_key(model.host, model.cwd, model.base)])
  model.comments = saved and saved.comments or {}
  model.reviewed = saved and saved.reviewed or {}
  model.context = saved and saved.context or 3
  if has_review_state(model) then
    save_review_state(model)
  end
end

local function comment_counts(model)
  local open_count, resolved_count = 0, 0
  for _, c in ipairs(model.comments or {}) do
    if c.resolved then
      resolved_count = resolved_count + 1
    else
      open_count = open_count + 1
    end
  end
  return open_count, resolved_count
end

local function build_uri(base)
  local spec = git.parse_args(base)
  if spec.mode == "unstaged" and #spec.paths == 0 then
    return "diff://unstaged"
  elseif spec.mode == "staged" and #spec.paths == 0 then
    return "diff://staged"
  end
  local encoded = (base or ""):gsub("([^%w%-%._~])", function(ch)
    return ("%%%02X"):format(ch:byte())
  end)
  return "diff://base/" .. encoded
end

local function parse_uri(uri)
  if uri == "diff://unstaged" then
    return nil, true
  elseif uri == "diff://staged" then
    return "--staged", true
  end
  local encoded = uri:match("^diff://base/(.+)$")
  if encoded then
    return (encoded:gsub("%%(%x%x)", function(hex)
      return string.char(tonumber(hex, 16))
    end)), true
  end
  return nil, false
end

local function target_label(base)
  return git.parse_args(base).label
end

local function active(view)
  return windows.visible(view.id) and resources.states(view.resource)[view.id] == view
end

local function find_diff(include_context)
  local visible, hidden
  for _, win in ipairs(windows.list()) do
    if win.state and win.state.kind == diff_kind then
      if win.visible then
        if win.focused then
          return win.state
        end
        visible = visible or win.state
      elseif include_context then
        local tree = naive.tabs.tree()
        local parent = tree and tree:parent(win.group)
        if parent and parent.name == "context" then
          hidden = hidden or win.state
        end
      end
    end
  end
  return visible or hidden
end

---Return the focused or first visible local diff view.
---@return table?
function M.current()
  return find_diff(false)
end

local function publish(model, build_opts)
  if model.scope and model.scope.closed then
    return
  end
  local prev = model.doc
  local opts = build_opts
  if not opts then
    if prev and prev.width and prev.file_count == #(model.files or {}) then
      opts = { layout = prev.layout, width = prev.width, dual_numbers = prev.dual_numbers }
    elseif model.last_width then
      local layout = render.layout(
        { layout = prev and prev.layout or "unified", rail = model.last_rail },
        model.last_width,
        #(model.files or {})
      )
      opts = { layout = layout.effective_layout, width = layout.doc_width, dual_numbers = layout.dual_numbers }
    end
  end
  model.doc, model.meta, model.revision = nil, nil, model.revision + 1
  if model.buffer then
    local doc = document.build(model, opts)
    doc.file_count = #(model.files or {})
  end
  model.snapshot:set(model.revision)
end

local function sync_comments(model)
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

local function reviewed_count(model)
  local count = 0
  for _, file in ipairs(model.files or {}) do
    if model.reviewed[file.path] then
      count = count + 1
    end
  end
  return count
end

local function model_context(model)
  local session = model.session and naive.sessions.list({ id = model.session })[1]
    or naive.sessions.list({ active = true })[1]
  model.cwd = (session and session.cwd) or model.cwd or naive.projects.current()
  model.host = session and session.host or model.host
  return model.cwd, model.host
end

local function request_load(model, opts)
  if model.scope and not model.scope.closed then
    model.loads:emit(opts or {})
  end
end

local function load_diff(model, opts)
  local cwd, host = model_context(model)
  if not cwd then
    model.loading, model.loaded, model.error = false, true, "Open a project session before viewing a git diff"
    return publish(model)
  end
  model.loading, model.error = true, nil
  if not model.loaded then
    publish(model)
  else
    model.snapshot:update(function(n)
      return n + 1
    end)
  end
  local patch, err, meta = git.load(cwd, host, model.base, model.context)
  model.loading, model.loaded = false, true
  if err then
    model.error = err
    return publish(model)
  end
  local parsed = git.parse(patch or "", model.files, meta)
  model.files, model.additions, model.deletions, model.error = parsed.files, parsed.additions, parsed.deletions, nil
  local updated = sync_comments(model)
  save_review_state(model)
  publish(model)
  if not model.meta_loaded then
    model.meta_loaded = true
    model.scope:spawn(function()
      local root, branch = naive.task.all {
        function()
          return git.root(cwd, host)
        end,
        function()
          return git.default_branch(cwd, host)
        end,
      }
      model.default_branch = branch
      if root then
        local cwd_saved = review_store[store_key(model.host, cwd, model.base)]
        local root_saved = review_store[store_key(model.host, root, model.base)]
        model.root = root
        if root_saved and root_saved ~= cwd_saved and #model.comments == 0 and not next(model.reviewed) then
          restore_review_state(model)
          sync_comments(model)
          publish(model)
        else
          save_review_state(model)
        end
      end
    end)
  end
  if opts and opts.from_agent and updated > 0 then
    naive.notify(
      ("Diff refreshed · %d %s updated — R to resolve"):format(updated, updated == 1 and "comment" or "comments")
    )
  elseif opts and opts.silent == false then
    naive.notify("Diff refreshed")
  end
end

local function navigate(view, item_id, folds)
  view.navigation[view.model.buffer] = { item = item_id, folds = (folds and next(folds)) and folds or nil }
  ui.redraw()
end

local function reveal_item(view, item_id, mark)
  local doc = view.model.doc
  if not doc then
    return
  end
  if mark then
    naive.locations.mark()
  end
  local folds, row = {}, doc.targets[item_id]
  while row do
    if row.fold then
      folds[row.fold] = false
    end
    row = row.parent and doc.targets[row.parent] or nil
  end
  navigate(view, item_id, folds)
end

local function jump_list(view, item, list, step, empty_notice)
  if #list == 0 then
    return naive.notify(empty_notice)
  end
  local doc = view.model.doc
  if not doc then
    return
  end
  local pos, chosen = item and doc.order[item.id] or 0, nil
  local start_i, stop_i = step > 0 and 1 or #list, step > 0 and #list or 1
  for i = start_i, stop_i, step > 0 and 1 or -1 do
    local id = list[i]
    local ord = doc.order[id] or 0
    if (step > 0 and ord > pos) or (step < 0 and ord < pos) then
      chosen = id
      break
    end
  end
  reveal_item(view, chosen or list[start_i], true)
end

local function fold_level(model, level)
  local folds = {}
  for _, file in ipairs(model.files or {}) do
    folds[file.key] = level <= 1
    for _, hunk in ipairs(file.hunks) do
      folds[hunk.key] = level == 2
    end
  end
  for _, comment in ipairs(model.comments or {}) do
    folds["comment:" .. comment.id] = comment.resolved == true
  end
  return folds
end

local function find_file(model, item)
  if not item then
    return nil, nil
  end
  if item.file_index and model.files[item.file_index] then
    return model.files[item.file_index], item.file_index
  end
  if item.file_path then
    for i, candidate in ipairs(model.files or {}) do
      if candidate.path == item.file_path then
        return candidate, i
      end
    end
  end
  return nil, nil
end

local function comment_at(item)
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

local function add_comment(view, item, ctx)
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
  local body =
    composer.open { title = title, initial = "", snippet = anchor.snippet, status = target_label(model.base) }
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
  save_review_state(model)
  publish(model)
  navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = false })
end

local function edit_comment(view, item)
  local model, comment = view.model, comment_at(item)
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
  save_review_state(model)
  publish(model)
  navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = false })
end

local function toggle_resolve(view, item)
  local model, comment = view.model, comment_at(item)
  if not comment then
    return naive.notify("Select an inline comment to resolve")
  end
  comment.resolved = not comment.resolved
  if comment.resolved then
    comment.changed = false
  end
  save_review_state(model)
  publish(model)
  navigate(view, "comment:" .. comment.id, { ["comment:" .. comment.id] = comment.resolved })
  naive.notify(comment.resolved and "Comment resolved" or "Comment reopened")
end

local function delete_comment(view, item)
  local model, comment = view.model, comment_at(item)
  if not comment then
    return naive.notify("Select an inline comment to delete")
  end
  for i, existing in ipairs(model.comments) do
    if existing.id == comment.id then
      table.remove(model.comments, i)
      save_review_state(model)
      publish(model)
      return naive.notify("Comment deleted")
    end
  end
end

local function clear_comments(view)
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
  save_review_state(model)
  publish(model)
  naive.notify("Inline comments cleared")
end

local function toggle_reviewed(view, item)
  local model = view.model
  local file, file_index = find_file(model, item)
  if not file then
    return naive.notify("Select a file to mark as reviewed")
  end
  local now = not model.reviewed[file.path]
  model.reviewed[file.path] = now or nil
  save_review_state(model)
  publish(model)
  if not now then
    return navigate(view, file.key, { [file.key] = false })
  end
  local next_target = file.key
  for offset = 1, #model.files do
    local candidate = model.files[((file_index - 1 + offset) % #model.files) + 1]
    if not model.reviewed[candidate.path] then
      next_target = candidate.key
      break
    end
  end
  local folds = { [file.key] = true }
  if next_target ~= file.key then
    folds[next_target] = false
  end
  navigate(view, next_target, folds)
end

local function pick_file(view)
  local model = view.model
  if #(model.files or {}) == 0 then
    return naive.notify("No changed files")
  end
  local counts = {}
  for _, c in ipairs(model.comments) do
    counts[c.path] = (counts[c.path] or 0) + 1
  end
  local chosen = ui.select(model.files, {
    preset = "dropdown",
    prompt = "Changed files",
    paths = true,
    format_item = function(file)
      local badge = model.reviewed[file.path] and "✓" or document.status_badge(file.status)
      local right = {}
      if counts[file.path] then
        right[#right + 1] = counts[file.path] .. "c"
      end
      if file.additions > 0 then
        right[#right + 1] = "+" .. file.additions
      end
      if file.deletions > 0 then
        right[#right + 1] = "−" .. file.deletions
      end
      return badge .. "  " .. file.path, table.concat(right, " ")
    end,
  })
  if chosen and not model.scope.closed then
    reveal_item(view, chosen.key, true)
  end
end

local function adjust_context(view, delta)
  local model, idx = view.model, 1
  for i, lines in ipairs(context_steps) do
    if model.context == lines then
      idx = i
      break
    end
  end
  local next_idx = math.max(1, math.min(#context_steps, idx + delta))
  if next_idx == idx then
    return naive.notify(delta > 0 and "Already showing full file context" or "Already at default context (3 lines)")
  end
  model.context = context_steps[next_idx]
  save_review_state(model)
  naive.notify("Diff context · " .. (model.context >= 99999 and "full file" or (model.context .. " lines")))
  request_load(model, { silent = true })
end

---Format inline diff comments into Markdown ready for a session draft.
---@param comments Naive.DiffComment[]
---@param opts? {base?: string}
---@return string
function M.format_comments(comments, opts)
  local sections = { ("Review feedback on local diff (%s):"):format(target_label(opts and opts.base)) }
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
  view = view or M.current()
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
  save_review_state(model)
  publish(model)
  naive.notify(("Added %d review %s to draft"):format(#open_comments, #open_comments == 1 and "comment" or "comments"))
  return true
end

local function open_in_editor(view, item)
  local model, path = view.model, item and item.file_path
  if not path then
    return naive.notify("Select a file or diff line to open")
  end
  local base_dir = model.root or model.cwd or naive.projects.current()
  if not base_dir then
    return naive.notify("Project directory unavailable")
  end
  local full = path:sub(1, 1) == "/" and path or (base_dir:gsub("/+$", "") .. "/" .. path)
  local line = item.new_line
    or item.old_line
    or (item.comment and (item.comment.start_line or item.comment.end_line))
    or 1
  naive.locations.mark()
  if not require("naive.editor").open(full, { line = line }, model.host or false) then
    naive.notify("No editor configured · set $EDITOR or install nvim")
  end
end

local function revert_hunk(view, item)
  local model = view.model
  if model.base and model.base ~= "" then
    return naive.notify("Revert hunk is only available on unstaged diffs")
  end
  local file = find_file(model, item)
  local hunk = file and item.hunk_index and file.hunks[item.hunk_index]
  if not file or not hunk then
    return naive.notify("Select a diff hunk to revert")
  end
  if file.untracked then
    return naive.notify("Untracked file cannot be reverted with git apply")
  end
  local choice = ui.select({ "Revert hunk", "Cancel" }, {
    preset = "select",
    header = "Revert " .. file.path .. " · " .. hunk.header,
    prompt = "Confirm",
  })
  if choice ~= "Revert hunk" or model.scope.closed then
    return
  end
  local cwd, host = model_context(model)
  model.scope:spawn(function()
    local ok, err = git.revert_hunk(model.root or cwd, host, file, hunk)
    if not ok then
      return naive.notify("Could not revert hunk · " .. (err or "git apply failed"), { kind = "error" })
    end
    naive.notify("Reverted hunk in " .. file.path)
    request_load(model, { silent = true })
  end)
end

local function stage_action(view, item, whole_file)
  local model = view.model
  local mode = git.parse_args(model.base).mode
  if mode ~= "staged" and mode ~= "unstaged" then
    return naive.notify("Switch to unstaged or staged scope (t) to stage " .. (whole_file and "files" or "hunks"))
  end
  local staged = mode == "staged"
  local file = find_file(model, item)
  if not file then
    return naive.notify(
      "Select a " .. (whole_file and "file" or "diff hunk or file") .. " to " .. (staged and "unstage" or "stage")
    )
  end
  local cwd, host = model_context(model)
  local dir = model.root or cwd
  if not dir then
    return
  end
  local hunk = not whole_file and item.hunk_index and file.hunks[item.hunk_index] or nil
  local use_hunk = hunk and (staged or not file.untracked)
  local msg = (staged and "Unstaged " or "Staged ") .. (use_hunk and ("hunk in " .. file.path) or file.path)
  model.scope:spawn(function()
    local ok, err
    if use_hunk then
      ok, err = (staged and git.unstage_hunk or git.stage_hunk)(dir, host, file, hunk)
    else
      ok, err = (staged and git.unstage_file or git.stage_file)(dir, host, file)
    end
    if not ok then
      return naive.notify("Could not update index · " .. (err or "git failed"), { kind = "error" })
    end
    naive.notify(msg)
    request_load(model, { silent = true })
  end)
end

local function set_scope(view, new_base)
  local model = view.model
  if model.base == new_base then
    return
  end
  save_review_state(model)
  model.base, model.uri, model.files, model.loaded = new_base, build_uri(new_base), {}, false
  restore_review_state(model)
  request_load(model, { silent = true })
end

local function switch_scope(view)
  local model = view.model
  local branch, current = model.default_branch or "main", git.parse_args(model.base)
  local choices = {
    { label = "Working tree", detail = "unstaged + untracked", base = false, mode = "unstaged" },
    { label = "Staged", detail = "index changes", base = "--staged", mode = "staged" },
    { label = "All uncommitted", detail = "staged + unstaged + untracked (HEAD)", base = "all", mode = "all" },
    { label = "Last commit", detail = "HEAD~1..HEAD", base = "last", mode = "range", ref = "HEAD~1..HEAD" },
    { label = "Branch vs " .. branch, detail = "merge-base " .. branch, base = branch, mode = "base", ref = branch },
    { label = "Custom ref or path…", detail = "e.g. main, HEAD~2..HEAD, -- src/", custom = true },
  }
  local chosen = ui.select(choices, {
    preset = "select",
    prompt = "Diff scope",
    format_item = function(entry)
      local is_cur = not entry.custom
        and #current.paths == 0
        and current.mode == entry.mode
        and (entry.ref == nil or current.ref == entry.ref)
      return entry.label, entry.detail, is_cur and ui.span("●", "accent") or nil
    end,
  })
  if not chosen or model.scope.closed then
    return
  end
  if chosen.custom then
    local initial = type(model.base) == "string" and model.base ~= "--staged" and model.base or branch
    local ref = ui.input("Diff ref or -- path", initial)
    if not model.scope.closed and ref and ref:find("%S") then
      set_scope(view, ref:gsub("^%s+", ""):gsub("%s+$", ""))
    end
    return
  end
  set_scope(view, chosen.base or nil)
end

local function send_to_quickfix(view)
  local ok, quickfix = pcall(require, "naive.quickfix")
  if not ok or type(quickfix.set) ~= "function" then
    return naive.notify("Quickfix is unavailable")
  end
  local model, items = view.model, {}
  local function make_focus(item_id)
    return function()
      local win = windows.find { uri = model.uri }
      if not win then
        M.open(model.base)
        win = windows.find { uri = model.uri }
      end
      if not win then
        return false
      end
      windows.focus(win.id)
      if win.state and win.state.model then
        reveal_item(win.state, item_id, false)
      end
      return true
    end
  end
  local title
  if #model.comments > 0 then
    title = "Diff comments (" .. target_label(model.base) .. ")"
    for _, c in ipairs(model.comments) do
      items[#items + 1] = {
        label = c.path .. ":" .. document.location_label(c),
        detail = c.body:gsub("%c", " "),
        uri = model.uri,
        session = model.session,
        focus = make_focus("comment:" .. c.id),
      }
    end
  else
    title = "Diff hunks (" .. target_label(model.base) .. ")"
    for _, file in ipairs(model.files or {}) do
      for _, hunk in ipairs(file.hunks) do
        items[#items + 1] = {
          label = file.path,
          detail = hunk.scope ~= "" and hunk.scope or hunk.header,
          uri = model.uri,
          session = model.session,
          focus = make_focus(hunk.key),
        }
      end
    end
  end
  if #items == 0 then
    return naive.notify("No diff hunks or comments to send")
  end
  quickfix.set(items, { title = title, action = "new" })
  quickfix.open()
end

local function help()
  local entries = {
    { "]h / [h", "Next / previous hunk" },
    { "]f / [f", "Next / previous file" },
    { "]c / [c", "Next / previous inline comment" },
    { "f / F", "Jump to file / toggle file sidebar" },
    { "t", "Switch diff scope (unstaged / staged / branch)" },
    { "a / A", "Stage or unstage hunk / file" },
    { "m", "Mark file reviewed and collapse" },
    { "s", "Toggle side-by-side / unified view" },
    { "U / u", "Expand / shrink diff context lines" },
    { "c", "Multiline comment (Ctrl-n newline, Ctrl-s suggest)" },
    { "e / R / d", "Edit / resolve / delete inline comment" },
    { "S / C", "Compose open comments into draft / clear" },
    { "gf", "Open file at diff line in editor" },
    { "x", "Revert unstaged hunk" },
    { "Q", "Send comments or hunks to quickfix" },
    { "Tab / z1–z3", "Toggle fold / fold level" },
    { "ih / yih", "Select / copy raw patch hunk" },
    { "r / q", "Refresh diff / close window" },
  }
  local lines = {}
  for i, e in ipairs(entries) do
    lines[i] = { ui.span("  " .. e[1] .. "  ", "accent", true), ui.span(e[2], "text") }
  end
  ui.float {
    mode = "normal",
    keys = { n = { q = ui.close, ["g?"] = ui.close } },
    render = function(ctx)
      return ui.card.float(ctx, {
        width = 58,
        rows = #lines,
        margin = 3,
        title = "Diff review keys",
        hints = { { "Esc", "close" } },
        ui.text(lines),
      })
    end,
  }
end

local function toggle_fold(view, item, ctx)
  local key = item.fold or item.parent
  if key then
    view.navigation[view.model.buffer] = { item = key, folds = { [key] = not ctx.reader:folded(key) } }
  end
end

local function bind(model, buffer)
  local function map(modes, lhs, desc, action)
    naive.keymap.set(modes, lhs, function(ctx)
      local view = ctx.window and ctx.window.state
      local doc = view and view.model == model and model.doc
      local item = doc and doc.buffer == buffer and active(view) and document.row_at(doc, ctx.target or ctx.cursor)
      if not item then
        return ctx:no_target()
      end
      action(view, item, ctx)
    end, { buffer = buffer, target = "item", desc = desc })
  end

  map("n", "]h", "Next hunk", function(v, i)
    jump_list(v, i, v.model.doc.hunks, 1, "No diff hunks")
  end)
  map("n", "[h", "Previous hunk", function(v, i)
    jump_list(v, i, v.model.doc.hunks, -1, "No diff hunks")
  end)
  map("n", "]f", "Next file", function(v, i)
    jump_list(v, i, v.model.doc.files, 1, "No changed files")
  end)
  map("n", "[f", "Previous file", function(v, i)
    jump_list(v, i, v.model.doc.files, -1, "No changed files")
  end)
  map("n", "]c", "Next comment", function(v, i)
    jump_list(v, i, v.model.doc.comments, 1, "No inline comments")
  end)
  map("n", "[c", "Previous comment", function(v, i)
    jump_list(v, i, v.model.doc.comments, -1, "No inline comments")
  end)
  map("n", "f", "Jump to changed file", pick_file)
  map("n", "F", "Toggle file sidebar", render.toggle_rail)
  map("n", "m", "Mark file reviewed", toggle_reviewed)
  map("n", "s", "Toggle side-by-side view", function(view)
    local next_layout = render.toggle_layout(view, "diff")
    if next_layout then
      local w = view.last_doc_width or 100
      publish(view.model, { layout = next_layout, width = w, dual_numbers = w >= 72 })
    end
  end)
  map("n", "U", "Expand diff context", function(v)
    adjust_context(v, 1)
  end)
  map("n", "u", "Shrink diff context", function(v)
    adjust_context(v, -1)
  end)
  map("n", "t", "Switch diff scope", switch_scope)
  map("n", "a", "Stage or unstage hunk", function(v, i)
    stage_action(v, i, false)
  end)
  map("n", "A", "Stage or unstage file", function(v, i)
    stage_action(v, i, true)
  end)
  map({ "n", "x" }, "c", "Add inline comment", add_comment)
  map("n", "e", "Edit inline comment", edit_comment)
  map("n", "R", "Resolve or reopen comment", toggle_resolve)
  map("n", "d", "Delete inline comment", delete_comment)
  map("n", "S", "Compose comments into draft", function(v)
    M.send(v)
  end)
  map("n", "C", "Clear inline comments", clear_comments)
  map("n", "gf", "Open file in editor", open_in_editor)
  map("n", "x", "Revert hunk", revert_hunk)
  map("n", "Q", "Send to quickfix", send_to_quickfix)
  map("n", "r", "Refresh diff", function(v)
    request_load(v.model, { silent = false })
  end)
  map("n", "<Tab>", "Toggle fold", toggle_fold)
  map("n", "<CR>", "Toggle fold or edit comment", function(v, i, ctx)
    if i.comment and not i.fold then
      return edit_comment(v, i)
    end
    toggle_fold(v, i, ctx)
  end)
  for level, label in ipairs { "Files", "Hunks", "Full patch" } do
    map("n", "z" .. level, label, function(v)
      v.navigation[buffer] = { folds = fold_level(v.model, level) }
      ui.redraw()
    end)
  end
  map("n", "g?", "Diff review keys", help)
  map("n", "q", "Close diff", function(v)
    if active(v) then
      windows.close(v.id)
    end
  end)
  naive.keymap.set({ "x", "o" }, "ih", function(ctx)
    return document.hunk_range(ctx, model.doc)
  end, { buffer = buffer, desc = "Patch hunk" })
end

local function link(label, style, action)
  local part = ui.span(label, style, true)
  part.on_click = action
  return part
end

local function bar(view, left, right, width, bg, key)
  local gap = math.max(1, width - render.spans_width(left) - render.spans_width(right))
  local line = { background = bg }
  for _, p in ipairs(left) do
    line[#line + 1] = p
  end
  line[#line + 1] = ui.span(string.rep(" ", gap))
  for _, p in ipairs(right) do
    line[#line + 1] = p
  end
  return ui.text({ line }, { key = "diff-" .. key, height = 1, dim_with = view.reader })
end

local function model_meta(model)
  if model.meta and model.meta.revision == model.revision and model.meta.base == model.base then
    return model.meta
  end
  local open_count, resolved_count = comment_counts(model)
  local counts, entries = {}, {}
  for _, c in ipairs(model.comments or {}) do
    if not c.resolved then
      counts[c.path] = (counts[c.path] or 0) + 1
    end
  end
  for i, file in ipairs(model.files or {}) do
    entries[i] = {
      path = file.path,
      status = file.status,
      reviewed = model.reviewed[file.path] == true,
      has_comment = (counts[file.path] or 0) > 0,
      additions = file.additions,
      deletions = file.deletions,
    }
  end
  local meta = {
    revision = model.revision,
    base = model.base,
    spec = git.parse_args(model.base),
    reviewed = reviewed_count(model),
    open_comments = open_count,
    resolved_comments = resolved_count,
    rail_entries = entries,
    rail_tree = render.build_rail_tree(entries),
  }
  model.meta = meta
  return meta
end

local function cursor_row(view)
  local doc = view.model.doc
  if not doc then
    return nil
  end
  local state = naive.ui.document_state(view.id)
  return (state and state.cursor and document.row_at(doc, state.cursor)) or doc.rows[1]
end

local function header(view, width)
  local model = view.model
  local meta = model_meta(model)
  local target = meta.spec.label
  local left = {
    ui.span("  Diff", "text", true),
    link(width >= 54 and ("  " .. target .. " ▾") or ("  " .. target), "accent", function()
      if active(view) then
        switch_scope(view)
      end
    end),
  }
  local file_count = #(model.files or {})
  if width >= 42 and model.loaded and not model.error and file_count > 0 then
    left[#left + 1] = ui.span(("  ·  %d %s"):format(file_count, file_count == 1 and "file" or "files"), "muted")
    if width >= 62 then
      if model.additions > 0 then
        left[#left + 1] = ui.span("  +" .. model.additions, "success")
      end
      if model.deletions > 0 then
        left[#left + 1] = ui.span(" −" .. model.deletions, "removed")
      end
    end
  end
  local right = {}
  local done_files = meta.reviewed
  if file_count > 0 and done_files > 0 and width >= 58 then
    right[#right + 1] = ui.span(("%d/%d reviewed  "):format(done_files, file_count), "success")
  end
  local open_count, resolved_count = meta.open_comments, meta.resolved_comments
  if open_count > 0 then
    local badge = width >= 44 and (open_count == 1 and "1 comment" or (open_count .. " comments"))
      or (open_count .. "c")
    right[#right + 1] = ui.span(badge, "warning", true)
  elseif resolved_count > 0 and width >= 50 then
    right[#right + 1] = ui.span(("✓ %d resolved"):format(resolved_count), "success")
  end
  right[#right + 1] = link("   ×  ", "text", function()
    if active(view) then
      windows.close(view.id)
    end
  end)
  return bar(view, left, right, width, "statusline.git", "header")
end

local function sticky_bar(view, width, active_row, effective_layout)
  local model = view.model
  if not model.loaded or model.error or #(model.files or {}) == 0 or width < 44 then
    return nil
  end
  local idx = (active_row and active_row.file_index) or 1
  local file = model.files[idx]
  if not file then
    return nil
  end
  local hunk = active_row and active_row.hunk_index and file.hunks[active_row.hunk_index]
  local pos_label = ("%d/%d"):format(idx, #model.files)
  if effective_layout == "split" then
    pos_label = "split  ·  " .. pos_label
  end
  if model.context ~= 3 then
    pos_label = (model.context >= 99999 and "full" or ("U" .. model.context)) .. "  ·  " .. pos_label
  end
  local right = { ui.span(pos_label .. "  ", "muted") }
  local room = math.max(10, width - render.spans_width(right) - 4)
  local path_text = naive.str.truncate(file.path, math.min(room, math.max(16, math.floor(room * 0.55))))
  local left = { ui.span("  " .. path_text, "text", true) }
  local scope = hunk and hunk.scope or ""
  if scope ~= "" and room - render.spans_width(left) >= 10 then
    left[#left + 1] = ui.span("  ›  ", "muted")
    left[#left + 1] = ui.span(naive.str.truncate(scope, room - render.spans_width(left)), "muted")
  end
  return bar(view, left, right, width, "panel", "sticky")
end

local function footer(view, width, active_row)
  local model, active_comment = view.model, comment_at(active_row)
  local meta = model_meta(model)
  local stage_verb = meta.spec.mode == "staged" and "unstage" or "stage"
  local hint = "  "
  if active_comment and width >= 62 then
    local res = active_comment.resolved and "R reopen" or "R resolve"
    hint = "  e edit   " .. res .. "   d delete   " .. (width >= 80 and "]c next   " or "")
  elseif width >= 96 then
    hint = "  ]h hunk   a " .. stage_verb .. "   c comment   t scope   s split   "
  elseif width >= 72 then
    hint = "  ]h hunk   a " .. stage_verb .. "   c comment   t scope   "
  elseif width >= 54 then
    hint = "  ]h hunk   c comment   "
  end
  local left = { ui.span(hint, "muted"), link("g? keys", "info", help) }
  local right = {
    link(model.loading and "Refreshing…" or "Refresh", "muted", function()
      request_load(model, { silent = false })
    end),
  }
  local open_count = meta.open_comments
  if open_count > 0 then
    local label = width >= 68 and ("   Send to draft (" .. open_count .. ")") or ("   Send (" .. open_count .. ")")
    right[#right + 1] = link(label, "accent", function()
      M.send(view)
    end)
  end
  right[#right + 1] = ui.span("  ")
  return bar(view, left, right, width, "prompt", "footer")
end

local function open_resource(uri)
  local base, ok = parse_uri(uri)
  assert(ok, "Invalid diff URI")
  local session = naive.sessions.list({ active = true })[1]
  local model = {
    uri = uri,
    base = base,
    context = 3,
    kind = diff_kind,
    session = session and session.id or windows.session(),
    cwd = session and session.cwd or naive.projects.current(),
    host = session and session.host or nil,
    files = {},
    reviewed = {},
    additions = 0,
    deletions = 0,
    comments = {},
    loading = false,
    loaded = false,
    revision = 0,
    snapshot = naive.state.atom(0),
    loads = naive.stream.new(),
  }
  restore_review_state(model)
  model.prepare = ui.loader(function(_, spec)
    if not model.scope.closed then
      document.build(model, spec)
      model.snapshot:update(function(n)
        return n + 1
      end)
    end
  end)
  return {
    title = "Diff · " .. target_label(base),
    setup = function(resource)
      local scope = resources.scope(resource)
      model.resource, model.scope, model.visible = resource, scope, resources.visibility(resource)
      models[resource] = model
      model.buffer = naive.buffers.get_or_create(resource, "diff")
      bind(model, model.buffer)
      document.build(model)
      scope:latest(model.loads, function(opts)
        load_diff(model, opts)
      end)
      scope:on(
        naive.sessions.events.finished:filter(function(event)
          local ev = type(event) == "table" and type(event.session) == "table" and event.session or nil
          local ev_id = ev and ev.id or nil
          local ev_cwd = (ev and ev.cwd) or (type(event) == "table" and event.cwd) or nil
          return (ev_id and ev_id == model.session) or (ev_cwd and model.cwd and ev_cwd == model.cwd)
        end),
        function()
          if model.visible:get() then
            request_load(model, { silent = true, from_agent = true })
          else
            model.stale = true
          end
        end,
        { desc = "Refresh local diff after agent turn" }
      )
      scope:watch(model.visible, function(visible)
        if visible and (not model.loaded or model.stale) and not model.loading then
          model.stale = false
          request_load(model, { silent = true })
        end
      end)
      scope:defer(function()
        save_review_state(model)
        models[resource] = nil
      end)
    end,
    render = function(win)
      local view = win.state
      if not view.model then
        setmetatable(view, { __index = model })
        view.model, view.id, view.navigation, view.reader, view.layout = model, win.id, {}, win:key("diff"), "unified"
      end
      model.snapshot:get()
      local layout = render.layout(view, win.width, #(model.files or {}))
      model.last_width, model.last_rail = win.width, view.rail
      local doc = model.doc
      if
        model.loaded
        and (
          not doc
          or doc.layout ~= layout.effective_layout
          or doc.width ~= layout.doc_width
          or doc.dual_numbers ~= layout.dual_numbers
        )
      then
        model.prepare(layout.effective_layout .. ":" .. layout.doc_width .. ":" .. tostring(layout.dual_numbers), {
          layout = layout.effective_layout,
          width = layout.doc_width,
          dual_numbers = layout.dual_numbers,
        })
      end
      local active_row = cursor_row(view)
      local meta = model_meta(model)
      local body = render.wrap_rail(layout, layout.show_rail and meta.rail_entries or {}, document.mount(view), {
        key = "diff-rail",
        dim_with = view.reader,
        active_index = (active_row and active_row.file_index) or 1,
        tree = layout.show_rail and meta.rail_tree or nil,
        on_select = function(index)
          local file = model.files and model.files[index]
          if file and active(view) then
            reveal_item(view, file.key, true)
          end
        end,
      })
      local panel = { width = win.width, header(view, win.width) }
      local sticky = sticky_bar(view, win.width, active_row, layout.effective_layout)
      if sticky and win.height >= 8 then
        panel[#panel + 1] = sticky
      end
      panel[#panel + 1] = body
      panel[#panel + 1] = footer(view, win.width, active_row)
      return ui.column(panel)
    end,
  }
end

resources.register("diff", {
  open = open_resource,
  save = function(view)
    return view and view.model and view.model.base or ""
  end,
  restore = function(uri)
    local _, ok = parse_uri(uri)
    if ok then
      return { split = "right" }
    end
  end,
})

---Return inline comments on the current or specified diff view.
---@param view? table
---@return Naive.DiffComment[]
function M.comments(view)
  view = view or M.current()
  return view and view.model and { table.unpack(view.model.comments) } or {}
end

---Refresh the current or specified diff view.
---@param view? table
function M.refresh(view)
  view = view or M.current()
  if view and view.model then
    request_load(view.model, { silent = false })
  end
end

---Open the classic terminal `git diff` pager on the right.
---@param base? string
function M.pager(base)
  require("naive.windows").diff_pager(base)
end

---Open the native local diff viewer for unstaged, `--staged`, or `base` changes.
---@param base? string
---@param opts? {split?: Naive.Split, tab?: boolean}
function M.open(base, opts)
  if naive.g.diff_viewer == "pager" then
    return M.pager(base)
  end
  if windows.session() == 0 then
    return naive.notify("Open a session before viewing a git diff")
  end
  opts = opts or {}
  local previous
  if not opts.tab and not opts.split then
    previous = find_diff(true)
  end
  local resource = resources.get_or_create { uri = build_uri(base) }
  windows.open(resource, {
    split = not opts.tab and opts.split or nil,
    tab = opts.tab or nil,
    replace = previous and previous.id,
  })
  local model = models[resource]
  if model and not model.loading then
    request_load(model, { silent = true })
  end
end

---Command-line completer for `:diff [scope|ref] [-- paths]`.
---@param tail string
---@param ctx? Naive.CommandContext
---@return Naive.Completion[]
---@return string?
function M.complete(tail, ctx)
  local query, cache = (tail or ""):gsub("^%s+", ""), ctx and ctx.cache
  if cache and not cache.loaded and not cache.loading then
    local session = naive.sessions.list({ active = true })[1]
    local cwd = (session and session.cwd) or naive.projects.current()
    if cwd then
      cache.loading = true
      git.refs(cwd, session and session.host or nil, function(refs)
        cache.loading, cache.loaded, cache.refs = false, true, refs
        if ctx and ctx.refresh then
          ctx.refresh()
        end
      end)
    else
      cache.loaded, cache.refs = true, {}
    end
  end

  local builtins = {
    { "staged", "Staged index changes" },
    { "all", "All uncommitted (staged + unstaged + untracked)" },
    { "last", "Last commit (HEAD~1..HEAD)" },
    { "HEAD", "Working tree + index against HEAD" },
    { "-- ", "Filter unstaged diff by path", true },
  }
  local items, seen = {}, {}
  local function add_item(arg, detail, keep_open)
    if seen[arg] then
      return
    end
    seen[arg] = true
    items[#items + 1] = {
      label = arg,
      detail = detail,
      text = "diff " .. arg,
      run = not keep_open and function()
        M.open(arg)
      end or nil,
    }
  end
  for _, e in ipairs(builtins) do
    add_item(e[1], e[2], e[3])
  end
  for _, ref in ipairs((cache and cache.refs) or {}) do
    add_item(ref, "Merge-base diff against " .. ref)
  end
  items = naive.commands.filter(items, query, { paths = true })
  if query ~= "" and not seen[query] then
    items[#items + 1] = {
      label = query,
      detail = "Review diff (" .. git.parse_args(query).label .. ")",
      text = "diff " .. query,
      run = function()
        M.open(query)
      end,
    }
  end
  return items, "Type a scope (staged, all, last), Git ref, range or -- path"
end

M.parse = git.parse
M.parse_args = git.parse_args
M.hunk_patch = git.hunk_patch

return M
