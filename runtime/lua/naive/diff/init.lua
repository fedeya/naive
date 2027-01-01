local ui = require("naive.ui")
local git = require("naive.diff.git")
local document = require("naive.diff.document")
local render = require("naive.diff.render")
local state = require("naive.diff.state")
local store = require("naive.diff.store")
local comments = require("naive.diff.comments")
local actions = require("naive.diff.actions")
local chrome = require("naive.diff.chrome")
local bars = require("naive.diff.bars")

local M = {}

local resources, windows = naive.resources, naive.windows
local diff_kind = {}
local models = setmetatable({}, { __mode = "k" })
local function find_diff(destination)
  local visible, hidden
  for _, win in ipairs(windows.list()) do
    if win.state and win.state.kind == diff_kind then
      if win.visible then
        if win.focused then
          return win.state
        end
        visible = visible or win.state
      elseif destination and win.tab_group == destination then
        hidden = hidden or win.state
      end
    end
  end
  return visible or hidden
end

---Return the focused or first visible local diff view.
---@return table?
function M.current()
  return find_diff()
end

---Compose all open inline comments into the session's draft without sending.
---@param view? table
---@return boolean
function M.send(view)
  return comments.send(view or M.current())
end

M.format_comments = comments.format_comments

local function load_diff(model, opts)
  local cwd, host = state.model_context(model)
  if not cwd then
    model.loading, model.loaded, model.error = false, true, "Open a project session before viewing a git diff"
    return state.publish(model)
  end
  model.loading, model.error = true, nil
  if not model.loaded then
    state.publish(model)
  else
    model.snapshot:update(function(n)
      return n + 1
    end)
  end
  local patch, err, meta = git.load(cwd, host, model.base, model.context)
  model.loading, model.loaded = false, true
  if err then
    model.error = err
    return state.publish(model)
  end
  local parsed = git.parse(patch or "", model.files, meta)
  model.files, model.additions, model.deletions, model.error = parsed.files, parsed.additions, parsed.deletions, nil
  local updated = comments.sync_comments(model)
  store.save(model)
  state.publish(model)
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
      if root and store.adopt_root(model, cwd, root) then
        comments.sync_comments(model)
        state.publish(model)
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

local function bind(model, buffer)
  local function map(modes, lhs, desc, action)
    naive.keymap.set(modes, lhs, function(ctx)
      local view = ctx.window and ctx.window.state
      local doc = view and view.model == model and model.doc
      local item = doc and doc.buffer == buffer and bars.active(view) and document.row_at(doc, ctx.target or ctx.cursor)
      if not item then
        return ctx:no_target()
      end
      action(view, item, ctx)
    end, { buffer = buffer, target = "item", desc = desc })
  end

  map("n", "]h", "Next hunk", function(v, i)
    actions.jump_list(v, i, v.model.doc.hunks, 1, "No diff hunks")
  end)
  map("n", "[h", "Previous hunk", function(v, i)
    actions.jump_list(v, i, v.model.doc.hunks, -1, "No diff hunks")
  end)
  map("n", "]f", "Next file", function(v, i)
    actions.jump_list(v, i, v.model.doc.files, 1, "No changed files")
  end)
  map("n", "[f", "Previous file", function(v, i)
    actions.jump_list(v, i, v.model.doc.files, -1, "No changed files")
  end)
  map("n", "]c", "Next comment", function(v, i)
    actions.jump_list(v, i, v.model.doc.comments, 1, "No inline comments")
  end)
  map("n", "[c", "Previous comment", function(v, i)
    actions.jump_list(v, i, v.model.doc.comments, -1, "No inline comments")
  end)
  map("n", "f", "Jump to changed file", actions.pick_file)
  map("n", "F", "Toggle file sidebar", render.toggle_rail)
  map("n", "m", "Mark file reviewed", actions.toggle_reviewed)
  map("n", "s", "Toggle side-by-side view", function(view)
    local next_layout = render.toggle_layout(view, "diff")
    if next_layout then
      local w = view.last_doc_width or 100
      state.publish(view.model, { layout = next_layout, width = w, dual_numbers = w >= 72 })
    end
  end)
  map("n", "U", "Expand diff context", function(v)
    actions.adjust_context(v, 1)
  end)
  map("n", "u", "Shrink diff context", function(v)
    actions.adjust_context(v, -1)
  end)
  map("n", "t", "Switch diff scope", actions.switch_scope)
  map("n", "a", "Stage or unstage hunk", function(v, i)
    actions.stage_action(v, i, false)
  end)
  map("n", "A", "Stage or unstage file", function(v, i)
    actions.stage_action(v, i, true)
  end)
  map({ "n", "x" }, "c", "Add inline comment", comments.add_comment)
  map("n", "e", "Edit inline comment", comments.edit_comment)
  map("n", "R", "Resolve or reopen comment", comments.toggle_resolve)
  map("n", "d", "Delete inline comment", comments.delete_comment)
  map("n", "S", "Compose comments into draft", function(v)
    M.send(v)
  end)
  map("n", "C", "Clear inline comments", comments.clear_comments)
  map("n", "gf", "Open file in editor", actions.open_in_editor)
  map("n", "x", "Revert hunk", actions.revert_hunk)
  map("n", "Q", "Send to quickfix", function(view)
    actions.send_to_quickfix(view, M.open)
  end)
  map("n", "r", "Refresh diff", function(v)
    state.request_load(v.model, { silent = false })
  end)
  map("n", "<Tab>", "Toggle fold", actions.toggle_fold)
  map("n", "<CR>", "Toggle fold or edit comment", function(v, i, ctx)
    if i.comment and not i.fold then
      return comments.edit_comment(v, i)
    end
    actions.toggle_fold(v, i, ctx)
  end)
  for level, label in ipairs { "Files", "Hunks", "Full patch" } do
    map("n", "z" .. level, label, function(v)
      v.navigation[buffer] = { folds = actions.fold_level(v.model, level) }
      ui.redraw()
    end)
  end
  map("n", "g?", "Diff review keys", actions.help)
  map("n", "q", "Close diff", function(v)
    if bars.active(v) then
      windows.close(v.id)
    end
  end)
  naive.keymap.set({ "x", "o" }, "ih", function(ctx)
    return document.hunk_range(ctx, model.doc)
  end, { buffer = buffer, desc = "Patch hunk" })
end

local function open_resource(uri)
  local base, ok = state.parse_uri(uri)
  assert(ok, "Invalid diff URI")
  local session = naive.sessions.list({ id = windows.session() })[1]
    or naive.sessions.list({ active = true })[1]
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
  store.restore(model)
  model.prepare = ui.loader(function(_, spec)
    if not model.scope.closed then
      document.build(model, spec)
      model.snapshot:update(function(n)
        return n + 1
      end)
    end
  end)
  return {
    title = "Diff · " .. state.target_label(base),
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
            state.request_load(model, { silent = true, from_agent = true })
          else
            model.stale = true
          end
        end,
        { desc = "Refresh local diff after agent turn" }
      )
      scope:watch(model.visible, function(visible)
        if visible and (not model.loaded or model.stale) and not model.loading then
          model.stale = false
          state.request_load(model, { silent = true })
        end
      end)
      scope:defer(function()
        store.save(model)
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
      local active_row = chrome.cursor_row(view)
      local meta = chrome.model_meta(model)
      local body = render.wrap_rail(layout, layout.show_rail and meta.rail_entries or {}, document.mount(view), {
        key = "diff-rail",
        dim_with = view.reader,
        active_index = (active_row and active_row.file_index) or 1,
        tree = layout.show_rail and meta.rail_tree or nil,
        on_select = function(index)
          local file = model.files and model.files[index]
          if file and bars.active(view) then
            actions.reveal_item(view, file.key, true)
          end
        end,
      })
      local panel = { width = win.width, chrome.header(view, win.width) }
      local sticky = chrome.sticky_bar(view, win.width, active_row, layout.effective_layout)
      if sticky and win.height >= 8 then
        panel[#panel + 1] = sticky
      end
      panel[#panel + 1] = body
      panel[#panel + 1] = chrome.footer(view, win.width, active_row)
      return ui.column(panel)
    end,
  }
end

naive.scope("diff.provider", { clear = true }):defer(resources.register("diff", {
  open = open_resource,
  save = function(view)
    return view and view.model and view.model.base or ""
  end,
  restore = function(uri)
    local _, ok = state.parse_uri(uri)
    if ok then
      return { split = "right" }
    end
  end,
}))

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
    state.request_load(view.model, { silent = false })
  end
end

---Open the classic terminal `git diff` pager on the right.
---@param base? string
function M.pager(base)
  local diff = [[
    empty="No unstaged changes."
    if [ "$#" -gt 0 ]; then
      empty="No changes since the common ancestor with $1."
      set -- --merge-base --end-of-options "$1" --
    fi

    message=$({ git rev-parse --show-toplevel >/dev/null && git diff --quiet "$@"; } 2>&1)
    status=$?
    if [ "$status" -ne 1 ]; then
      if [ "$status" -eq 0 ]; then message=$empty; fi
      printf '%s\n' "$message" | less -R -+F
      exit
    fi

    # Keep short diffs open even when Git or delta would quit after one screen.
    export LESS="${LESS:-RX} -+F"
    export DELTA_PAGER="${DELTA_PAGER:-${PAGER:-less -R -+F}}"

    # Only supply our own viewer when Git would print and close the split.
    pager=$(git config --type=bool-or-str --get pager.diff)
    case "$pager" in
      ""|true) pager=$(git var GIT_PAGER) ;;
      false) pager=cat ;;
      *) pager=${GIT_PAGER-$pager} ;;
    esac
    case "$pager" in
      ""|cat) git diff --color=always "$@" | less -R -+F ;;
      *) exec git diff "$@" ;;
    esac
  ]]
  naive.terminals.open({ command = { "sh", "-c", diff, "diff", base }, split = "right" })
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
  local resource = resources.get_or_create { uri = state.build_uri(base) }
  local previous
  if not opts.tab and not opts.split then
    local owner = ui.layout_owner
    previous = find_diff(owner and owner.destination and owner.destination(resource))
  end
  windows.open(resource, {
    split = not opts.tab and opts.split or nil,
    tab = opts.tab or nil,
    replace = previous and previous.id,
  })
  local model = models[resource]
  if model and not model.loading then
    state.request_load(model, { silent = true })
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
