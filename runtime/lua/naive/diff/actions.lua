local ui = require("naive.ui")
local git = require("naive.diff.git")
local document = require("naive.diff.document")
local state = require("naive.diff.state")
local store = require("naive.diff.store")

local M = {}

local windows = naive.windows
local context_steps = { 3, 12, 40, 99999 }
function M.reveal_item(view, item_id, mark)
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
  state.navigate(view, item_id, folds)
end

function M.jump_list(view, item, list, step, empty_notice)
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
  M.reveal_item(view, chosen or list[start_i], true)
end

function M.fold_level(model, level)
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

function M.toggle_reviewed(view, item)
  local model = view.model
  local file, file_index = find_file(model, item)
  if not file then
    return naive.notify("Select a file to mark as reviewed")
  end
  local now = not model.reviewed[file.path]
  model.reviewed[file.path] = now or nil
  store.save(model)
  state.publish(model)
  if not now then
    return state.navigate(view, file.key, { [file.key] = false })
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
  state.navigate(view, next_target, folds)
end

function M.pick_file(view)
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
    M.reveal_item(view, chosen.key, true)
  end
end

function M.adjust_context(view, delta)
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
  store.save(model)
  naive.notify("Diff context · " .. (model.context >= 99999 and "full file" or (model.context .. " lines")))
  state.request_load(model, { silent = true })
end

function M.open_in_editor(view, item)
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

function M.revert_hunk(view, item)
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
  local cwd, host = state.model_context(model)
  model.scope:spawn(function()
    local ok, err = git.revert_hunk(model.root or cwd, host, file, hunk)
    if not ok then
      return naive.notify("Could not revert hunk · " .. (err or "git apply failed"), { kind = "error" })
    end
    naive.notify("Reverted hunk in " .. file.path)
    state.request_load(model, { silent = true })
  end)
end

function M.stage_action(view, item, whole_file)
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
  local cwd, host = state.model_context(model)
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
    state.request_load(model, { silent = true })
  end)
end

local function set_scope(view, new_base)
  local model = view.model
  if model.base == new_base then
    return
  end
  store.save(model)
  model.base, model.uri, model.files, model.loaded = new_base, state.build_uri(new_base), {}, false
  store.restore(model)
  state.request_load(model, { silent = true })
end

function M.switch_scope(view)
  local model = view.model
  local branch, current = model.default_branch or "main", git.parse_args(model.base)
  local choices = {
    { label = "Working tree", detail = "unstaged + untracked", base = false, mode = "unstaged" },
    { label = "Staged", detail = "index changes", base = "--staged", mode = "staged" },
    { label = "All uncommitted", detail = "staged + unstaged + untracked (HEAD)", base = "all", mode = "all" },
    { label = "Last commit", detail = "HEAD~1..HEAD", base = "last", mode = "range", ref = "HEAD~1..HEAD" },
    {
      label = "Branch vs " .. branch,
      detail = "merge-base " .. branch,
      base = branch,
      mode = "base",
      ref = branch,
    },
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

function M.send_to_quickfix(view, open)
  local ok, quickfix = pcall(require, "naive.quickfix")
  if not ok or type(quickfix.set) ~= "function" then
    return naive.notify("Quickfix is unavailable")
  end
  local model, items = view.model, {}
  local function make_focus(item_id)
    return function()
      local win = windows.find { uri = model.uri }
      if not win then
        open(model.base)
        win = windows.find { uri = model.uri }
      end
      if not win then
        return false
      end
      windows.focus(win.id)
      if win.state and win.state.model then
        M.reveal_item(win.state, item_id, false)
      end
      return true
    end
  end
  local title
  if #model.comments > 0 then
    title = "Diff comments (" .. state.target_label(model.base) .. ")"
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
    title = "Diff hunks (" .. state.target_label(model.base) .. ")"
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

function M.help()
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

function M.toggle_fold(view, item, ctx)
  local key = item.fold or item.parent
  if key then
    view.navigation[view.model.buffer] = { item = key, folds = { [key] = not ctx.reader:folded(key) } }
  end
end

return M
