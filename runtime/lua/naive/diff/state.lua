local ui = require("naive.ui")
local git = require("naive.diff.git")
local document = require("naive.diff.document")
local render = require("naive.diff.render")

local M = {}

function M.build_uri(base)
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

function M.parse_uri(uri)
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

function M.target_label(base)
  return git.parse_args(base).label
end

function M.publish(model, build_opts)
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

function M.model_context(model)
  local session = model.session and naive.sessions.list({ id = model.session })[1]
    or naive.sessions.list({ active = true })[1]
  model.cwd = (session and session.cwd) or model.cwd or naive.projects.current()
  model.host = session and session.host or model.host
  return model.cwd, model.host
end

function M.request_load(model, opts)
  if model.scope and not model.scope.closed then
    model.loads:emit(opts or {})
  end
end

function M.navigate(view, item_id, folds)
  view.navigation[view.model.buffer] = { item = item_id, folds = (folds and next(folds)) and folds or nil }
  ui.redraw()
end

return M
