local ui = require("naive.ui")
local git = require("naive.diff.git")
local document = require("naive.diff.document")
local state = require("naive.diff.state")
local render = require("naive.diff.render")
local actions = require("naive.diff.actions")
local comments = require("naive.diff.comments")
local bars = require("naive.diff.bars")

local M = {}

local windows = naive.windows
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

local function reviewed_count(model)
  local count = 0
  for _, file in ipairs(model.files or {}) do
    if model.reviewed[file.path] then
      count = count + 1
    end
  end
  return count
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
  return bars.bar(view, line, "diff-" .. key)
end

function M.model_meta(model)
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

function M.cursor_row(view)
  local doc = view.model.doc
  if not doc then
    return nil
  end
  local state = naive.ui.document_state(view.id)
  return (state and state.cursor and document.row_at(doc, state.cursor)) or doc.rows[1]
end

function M.header(view, width)
  local model = view.model
  local meta = M.model_meta(model)
  local target = meta.spec.label
  local left = {
    ui.span("  Diff", "text", true),
    bars.link(width >= 54 and ("  " .. target .. " ▾") or ("  " .. target), "accent", function()
      if bars.active(view) then
        actions.switch_scope(view)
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
  right[#right + 1] = bars.link("   ×  ", "text", function()
    if bars.active(view) then
      windows.close(view.id)
    end
  end)
  return bar(view, left, right, width, "statusline.git", "header")
end

function M.sticky_bar(view, width, active_row, effective_layout)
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

function M.footer(view, width, active_row)
  local model, active_comment = view.model, comments.comment_at(active_row)
  local meta = M.model_meta(model)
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
  local left = { ui.span(hint, "muted"), bars.link("g? keys", "info", actions.help) }
  local right = {
    bars.link(model.loading and "Refreshing…" or "Refresh", "muted", function()
      state.request_load(model, { silent = false })
    end),
  }
  local open_count = meta.open_comments
  if open_count > 0 then
    local label = width >= 68 and ("   Send to draft (" .. open_count .. ")") or ("   Send (" .. open_count .. ")")
    right[#right + 1] = bars.link(label, "accent", function()
      comments.send(view)
    end)
  end
  right[#right + 1] = ui.span("  ")
  return bar(view, left, right, width, "prompt", "footer")
end

return M
