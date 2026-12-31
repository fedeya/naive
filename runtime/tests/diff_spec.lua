local t = require("test")
local diff = require("naive.diff")
local git = require("naive.diff.git")
local word = require("naive.diff.word")

local sample_patch = table.concat({
  "diff --git a/src/auth.lua b/src/auth.lua",
  "index 1111111..2222222 100644",
  "--- a/src/auth.lua",
  "+++ b/src/auth.lua",
  "@@ -10,4 +10,5 @@ local function verify(token)",
  "   if not token then",
  "-    return false",
  "+    return nil, 'missing token'",
  "+  end",
  "   return check(token)",
  "@@ -24,2 +25,3 @@ local function refresh(session)",
  "   session.exp = os.time() + 3600",
  "+  return session",
  " end",
  "diff --git a/src/new.lua b/src/new.lua",
  "new file mode 100644",
  "--- /dev/null",
  "+++ b/src/new.lua",
  "@@ -0,0 +1,2 @@",
  "+local M = {}",
  "+return M",
  "diff --git a/assets/logo.png b/assets/logo.png",
  "Binary files a/assets/logo.png and b/assets/logo.png differ",
}, "\n") .. "\n"

t.describe("Local diff", function()
  t.it("lists :diff with gd and :diffpager in the command picker", function(app)
    app:feed(":")
    app:filter("diff")
    local joined = table.concat(app:dialog().rows, "\n")
    assert(joined:find("Review local git diff", 1, true), joined)
    assert(joined:find("gd", 1, true), joined)
    assert(joined:find("diffpager", 1, true), joined)
  end)

  t.it("builds safe git diff commands for unstaged, staged and base refs", function()
    t.eq({ "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--" }, git.diff_command())
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--cached", "--" },
      git.diff_command("--staged")
    )
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--cached", "--" },
      git.diff_command("--cached")
    )
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "-U12", "--" },
      git.diff_command(nil, 12)
    )
    for _, base in ipairs { "main", "origin/main", "topic/$(id)" } do
      t.eq({
        "git",
        "-c",
        "core.quotepath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--merge-base",
        "--end-of-options",
        base,
        "--",
      }, git.diff_command(base))
    end
  end)

  t.it("parses multi-file unified diffs, counts stats and reuses highlight caches", function()
    local parsed = diff.parse(sample_patch)
    t.eq(3, #parsed.files)
    t.eq(5, parsed.additions)
    t.eq(1, parsed.deletions)

    local auth = parsed.files[1]
    t.eq("src/auth.lua", auth.path)
    t.eq("modified", auth.status)
    t.eq(false, auth.generated)
    t.eq(2, #auth.hunks)
    t.eq("local function verify(token)", auth.hunks[1].scope)
    t.eq(11, auth.hunks[2].hidden_before)
    t.eq(3, auth.additions)
    t.eq(1, auth.deletions)
    t.eq(true, git.is_generated("Cargo.lock"))
    t.eq(true, git.is_generated("web/dist/app.min.js"))
    t.eq(false, git.is_generated("src/auth.lua"))

    local added = parsed.files[2]
    t.eq("src/new.lua", added.path)
    t.eq("added", added.status)
    t.eq(1, #added.hunks)
    t.eq(2, added.additions)

    local binary = parsed.files[3]
    t.eq("assets/logo.png", binary.path)
    t.eq(true, binary.binary)

    auth.hunks[1].highlighted = { { text = "cached" } }
    auth.hunks[1].renderer = require("naive.ui").diff
    local reparsed = diff.parse(sample_patch, parsed.files)
    assert(reparsed.files[1].hunks[1].highlighted == auth.hunks[1].highlighted)
  end)

  t.it("reconstructs a single-hunk unified patch for reverting", function()
    local parsed = diff.parse(sample_patch)
    local patch = diff.hunk_patch(parsed.files[1], parsed.files[1].hunks[2])
    assert(patch:find("^%-%-%- a/src/auth.lua\n%+%+%+ b/src/auth.lua\n@@ %-24,2 %+25,3 @@"))
    assert(patch:find("%+  return session\n"))
  end)

  t.it("formats inline comments with ranges, sides, snippets and outdated flags", function()
    local text = diff.format_comments({
      {
        id = 1,
        path = "src/auth.lua",
        side = "new",
        start_line = 11,
        end_line = 12,
        body = "Return a typed error instead of a raw string.",
        snippet = { "+    return nil, 'missing token'", "+  end" },
      },
      {
        id = 2,
        path = "src/auth.lua",
        side = "old",
        start_line = 11,
        end_line = 11,
        body = "Double-check callers expecting boolean false.",
        snippet = { "-    return false" },
        outdated = true,
      },
      {
        id = 3,
        path = "src/new.lua",
        side = "new",
        body = "Add module docstrings.",
        snippet = {},
      },
    }, { base = "main" })

    assert(text:find("Review feedback on local diff (main):", 1, true), text)
    assert(text:find("- `src/auth.lua:11-12`\n  ```lua\n  +    return nil, 'missing token'", 1, true), text)
    assert(text:find("Return a typed error instead of a raw string.", 1, true), text)
    assert(text:find("- `src/auth.lua:11` (removed) [outdated]", 1, true), text)
    assert(text:find("- `src/new.lua`\n  Add module docstrings.", 1, true), text)
  end)

  t.it("computes token-level word diffs and overlays them onto syntax spans", function()
    local old_r, new_r = word.diff_lines("    return false", "    return nil, 'missing token'")
    t.eq({ { start = 12, stop = 16 } }, old_r)
    t.eq({ { start = 12, stop = 31 } }, new_r)

    local spans = {
      { text = "    ", style = "text" },
      { text = "return", style = "syntax.keyword" },
      { text = " ", style = "text" },
      { text = "false", style = "syntax.constant" },
    }
    local overlaid = word.apply(spans, old_r, "diff.removed.word")
    t.eq("syntax.keyword", overlaid[2].style)
    t.eq(nil, overlaid[2].background)
    t.eq("syntax.constant", overlaid[4].style)
    t.eq("diff.removed.word", overlaid[4].background)
    t.eq("false", overlaid[4].text)

    local unrelated_old, unrelated_new = word.diff_lines("alpha beta gamma", "123 456 789")
    t.eq(nil, unrelated_old)
    t.eq(nil, unrelated_new)
  end)

  t.it("preserves syntax foreground with per-span backgrounds in side-by-side and renders B2 comment cards", function()
    local diff_doc = require("naive.diff.document")
    local parsed = diff.parse(sample_patch)
    local fake_buf = {
      replace = function(self, items)
        self.items = items
      end,
    }
    local model = {
      buffer = fake_buf,
      files = parsed.files,
      loaded = true,
      revision = 1,
      comments = {
        {
          id = 1,
          path = "src/auth.lua",
          side = "new",
          start_line = 11,
          end_line = 11,
          body = "Use a structured error.",
          sent = true,
        },
      },
    }
    local doc = diff_doc.build(model, { layout = "split", width = 100 })
    local found_syntax_on_added = false
    local found_word_bg_with_syntax = false
    local found_comment_box = false
    for _, item in ipairs(fake_buf.items) do
      for _, line in ipairs(item.lines) do
        local row = diff_doc.row_at(doc, { item = item.id, line = line.id })
        if row and row.split_row and row.new_line == 11 then
          for _, part in ipairs(line.spans) do
            if part.style == "syntax.keyword" and part.background == "diff.added" then
              found_syntax_on_added = true
            end
            if part.style == "syntax.string" and part.background == "diff.added.word" then
              found_word_bg_with_syntax = true
            end
          end
        end
        if item.id == "comment:1:head" then
          local texts = {}
          for _, part in ipairs(line.spans) do
            texts[#texts + 1] = part.text
          end
          local joined = table.concat(texts)
          assert(
            joined:find("│", 1, true) and joined:find("You commented", 1, true) and joined:find("in draft", 1, true),
            joined
          )
          found_comment_box = true
        end
      end
    end
    assert(found_syntax_on_added, "expected syntax.keyword preserved on diff.added in split mode")
    assert(found_word_bg_with_syntax, "expected syntax.string preserved on diff.added.word in split mode")
    assert(found_comment_box, "expected bordered B2 comment header row")
  end)

  t.it("builds untracked commands, suggestion blocks and anchor snapshots for the review loop", function()
    local composer = require("naive.diff.composer")
    local diff_doc = require("naive.diff.document")

    t.eq({ "git", "-c", "core.quotepath=false", "ls-files", "--others", "--exclude-standard" }, git.untracked_command())
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--no-index",
      "--",
      "/dev/null",
      "src/brand_new.lua",
    }, git.untracked_diff_command("src/brand_new.lua"))

    local parsed = diff.parse(sample_patch, nil, { untracked = { ["src/new.lua"] = true } })
    t.eq(true, parsed.files[2].untracked)
    t.eq("added", parsed.files[2].status)

    local suggestion = composer.suggestion_block {
      "-    return false",
      "+    return nil, 'missing token'",
    }
    t.eq("```suggestion\n    return nil, 'missing token'\n```", suggestion)

    local anchored, text = diff_doc.anchor_snapshot({
      path = "src/auth.lua",
      side = "new",
      start_line = 11,
      end_line = 11,
    }, parsed.files)
    t.eq(true, anchored)
    t.eq("+    return nil, 'missing token'", text)
  end)

  t.it("parses :diff scopes, commits, ranges, path filters and completes branches", function()
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "--cached", "--" },
      git.diff_command("staged")
    )
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "HEAD", "--" },
      git.diff_command("all")
    )
    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "HEAD", "--" },
      git.diff_command("HEAD")
    )
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--end-of-options",
      "HEAD~1..HEAD",
      "--",
    }, git.diff_command("last"))
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "show",
      "--format=",
      "--patch",
      "--no-color",
      "--no-ext-diff",
      "--end-of-options",
      "deadbee",
      "--",
    }, git.diff_command("deadbee"))
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--",
      "src/auth.lua",
    }, git.diff_command("-- src/auth.lua"))
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--merge-base",
      "--end-of-options",
      "main",
      "--",
      "runtime/lua/",
    }, git.diff_command("main -- runtime/lua/"))
    t.eq({
      "git",
      "-c",
      "core.quotepath=false",
      "ls-files",
      "--others",
      "--exclude-standard",
      "--",
      "src/auth.lua",
    }, git.untracked_command { "src/auth.lua" })

    local items = diff.complete("stag", { cache = { loaded = true, refs = { "main", "feat/staging" } } })
    t.eq("staged", items[1].label)
    t.eq("feat/staging", items[2].label)

    local custom = diff.complete("HEAD~2..HEAD", { cache = { loaded = true, refs = {} } })
    t.eq("HEAD~2..HEAD", custom[1].label)
    assert(custom[1].run ~= nil, "expected custom range completion to be runnable")
  end)

  t.it("keeps the terminal pager fallback via :diffpager and naive.g.diff_viewer", function(app)
    local opts
    naive.terminals.open = function(args)
      opts = args
    end
    app:open("/work/project")

    app:feed(":")
    app:filter("diffpager")
    app:feed("<CR>")
    t.eq("right", opts.split)
    t.eq(4, #opts.command)
    assert(opts.command[3]:find('exec git diff "$@"', 1, true))
    assert(opts.command[3]:find("No unstaged changes.", 1, true))
    assert(not opts.command[3]:find("--no-pager", 1, true))
    assert(not opts.command[3]:find("--exit-code", 1, true))

    t.eq(
      { "git", "-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "-U12", "--" },
      git.diff_command(nil, 12)
    )
    for _, base in ipairs { "main", "origin/main", "topic/$(id)" } do
      app:feed(":")
      app:filter("diffpager " .. base)
      app:feed("<CR>")
      t.eq("right", opts.split)
      t.eq(base, opts.command[5])
      assert(opts.command[3]:find('--merge-base --end-of-options "$1" --', 1, true))
      assert(not opts.command[3]:find(base, 1, true))
    end

    opts = nil
    naive.g.diff_viewer = "pager"
    app:feed("gd")
    naive.g.diff_viewer = nil
    t.eq("right", opts.split)
    assert(opts.command[3]:find('exec git diff "$@"', 1, true))
  end)

  t.it("cancels superseded loads via scope:latest and cleans up finished listeners on close", function(app)
    naive.g.statusline_git = false
    naive.scope("sounds", { clear = true }):close()
    naive.scope("notifications", { clear = true }):close()
    naive.scope("idle", { clear = true }):close()
    app:open("/work/reactive")
    local session_stub <close> = t.stub(naive.sessions, {
      list = t.session_list { assert(app:current()) },
      turns = function()
        return {}
      end,
    })
    local pending, cancelled, calls, queue = {}, 0, 0, {}
    local defer_stub <close> = t.stub(naive, {
      defer = function(ms, fn)
        if ms == 0 then
          table.insert(queue, fn)
        end
      end,
    })
    local function drain()
      while #queue > 0 do
        table.remove(queue, 1)()
      end
    end
    local stub <close> = t.stub(naive.host, {
      system = function(argv)
        calls = calls + 1
        if argv[2] == "rev-parse" then
          return { code = 0, stdout = "/work/reactive\n" }
        elseif argv[2] == "symbolic-ref" then
          return { code = 0, stdout = "origin/main\n" }
        elseif argv[4] == "ls-files" then
          return { code = 0, stdout = "" }
        end
        return naive.task.wait(function(done)
          pending[#pending + 1] = done
          return function()
            cancelled = cancelled + 1
          end
        end)
      end,
    })

    app:feed("gd")
    app:panes(120, 32)
    drain()
    t.eq(1, #pending)

    app:feed("r")
    app:panes(120, 32)
    drain()
    t.eq(1, cancelled)
    t.eq(2, #pending)

    app:feed("q")
    app:panes(120, 32)
    drain()
    t.eq(2, cancelled)

    local before = calls
    naive.sessions.events.finished:emit { session = app:current(), outcome = "completed" }
    drain()
    t.eq(before, calls)
  end)

  t.it("builds a compacted directory tree for the File Rail and windows large file lists", function()
    local render = require("naive.diff.render")
    local entries = {
      { path = "AGENTS.md", status = "modified", additions = 4, deletions = 1 },
      { path = "crates/naive-runtime/src/workspace.rs", status = "modified", additions = 6, deletions = 2 },
      { path = "crates/naive-runtime/src/document/reader.rs", status = "modified", additions = 12, deletions = 4 },
      { path = "runtime/lua/naive/diff/init.lua", status = "modified", additions = 18, deletions = 9 },
      { path = "runtime/lua/naive/diff/render.lua", status = "modified", additions = 42, deletions = 6 },
      { path = "runtime/lua/naive/review/init.lua", status = "added", additions = 10, deletions = 0 },
    }
    local tree = render.build_rail_tree(entries)
    t.eq(6, tree.count)
    local summary = {}
    for i, row in ipairs(tree.rows) do
      if row.kind == "dir" then
        summary[i] = ("d:%d:%s:%d"):format(row.depth, row.label, row.first_index)
      else
        summary[i] = ("f:%d:%s:%d"):format(row.depth, row.name, row.index)
      end
    end
    t.eq({
      "f:0:AGENTS.md:1",
      "d:0:crates/naive-runtime/src:2",
      "f:1:workspace.rs:2",
      "d:1:document:3",
      "f:2:reader.rs:3",
      "d:0:runtime/lua/naive:4",
      "d:1:diff:4",
      "f:2:init.lua:4",
      "f:2:render.lua:5",
      "d:1:review:6",
      "f:2:init.lua:6",
    }, summary)
    t.eq(8, tree.file_to_row[4])
    t.eq(11, tree.file_to_row[6])

    local many = {}
    for i = 1, 60 do
      many[i] = {
        path = ("pkg/group_%02d/file_%02d.lua"):format(math.ceil(i / 4), i),
        status = "modified",
        additions = i,
        deletions = 1,
      }
    end
    local picked
    local node = render.file_rail(many, {
      width = 28,
      active_index = 45,
      on_select = function(idx)
        picked = idx
      end,
    })
    local rendered = node.text(28, 12)
    t.eq(12, #rendered)
    local texts = {}
    for i, line in ipairs(rendered) do
      local buf = {}
      for _, part in ipairs(line) do
        buf[#buf + 1] = part.text
      end
      texts[i] = table.concat(buf)
    end
    assert(texts[1]:find("Files (60)", 1, true) and texts[1]:find("45/60", 1, true), texts[1])
    local active_line, dir_line
    for i = 2, #texts do
      if texts[i]:find("file_45.lua", 1, true) then
        active_line = i
      elseif texts[i]:find("group_12", 1, true) then
        dir_line = i
      end
    end
    assert(active_line, table.concat(texts, "\n"))
    assert(dir_line and dir_line < active_line, table.concat(texts, "\n"))
    rendered[active_line][1].on_click()
    t.eq(45, picked)
    picked = nil
    rendered[dir_line][2].on_click()
    t.eq(45, picked)
  end)

  t.it("packs contiguous hunk lines into multi-line items and exports raw patches accurately", function()
    local diff_doc = require("naive.diff.document")
    local render = require("naive.diff.render")
    local parsed = diff.parse(sample_patch)
    local fake_buf = {
      replace = function(self, items)
        self.items = items
      end,
    }
    local model = {
      buffer = fake_buf,
      files = parsed.files,
      loaded = true,
      revision = 1,
      comments = {},
    }
    local doc = diff_doc.build(model, { layout = "unified", width = 100 })
    assert(#fake_buf.items < #doc.rows, ("expected packed items (%d < %d)"):format(#fake_buf.items, #doc.rows))
    local first_body
    for _, item in ipairs(fake_buf.items) do
      if item.id:find(":body:1$", 1) then
        first_body = item
        break
      end
    end
    assert(first_body and #first_body.lines == 5, "expected 5 lines packed in first hunk body")
    t.eq(false, first_body.foldable)
    local row2 = diff_doc.row_at(doc, { item = first_body.id, line = "2" })
    assert(row2 and row2.old_line == 11 and row2.kind == "removed")
    local exported = render.export_lines(doc, {
      { item = first_body.id, line = "2", text = "" },
      { item = first_body.id, line = "3", text = "" },
    })
    t.eq("-    return false\n+    return nil, 'missing token'", exported)
  end)

  t.it("does not let empty diff visits evict real review state and bounds review_store with LRU", function(app)
    require("naive.defaults").setup { sidebar = false }
    local real_load, real_root, real_branch = git.load, git.root, git.default_branch
    git.load = function()
      return sample_patch, nil, {}
    end
    git.root = function()
      return nil
    end
    git.default_branch = function()
      return "main"
    end
    local ok, err = pcall(function()
      app:open("/repo")
      app:panes(100, 24)
      local target, seen_context
      naive.commands.add("open_diff_target", function()
        diff.open(target)
      end)
      naive.commands.add("read_diff_context", function()
        local cur = diff.current()
        seen_context = cur and cur.model.context or nil
      end)
      local function open_scope(base)
        target = base
        app:feed(":")
        app:filter("open_diff_target")
        app:feed("<CR>")
        app:panes(100, 24)
      end
      local function current_context()
        seen_context = nil
        app:feed(":")
        app:filter("read_diff_context")
        app:feed("<CR>")
        return seen_context
      end
      open_scope("keep")
      app:feed("U")
      app:panes(100, 24)
      t.eq(12, current_context())

      for i = 1, 70 do
        open_scope("clean-" .. i)
      end
      open_scope("keep")
      t.eq(12, current_context())

      for i = 1, 65 do
        open_scope("real-" .. i)
        app:feed("U")
        app:panes(100, 24)
      end
      open_scope("keep")
      t.eq(3, current_context())
      open_scope("real-65")
      t.eq(12, current_context())
    end)
    git.load, git.root, git.default_branch = real_load, real_root, real_branch
    assert(ok, err)
  end)

  t.it("preserves multiline syntax across diff hunks without leaking between old and new sides", function()
    local ui = require("naive.ui")
    local patch = table.concat({
      "diff --git a/src/lib.rs b/src/lib.rs",
      "--- a/src/lib.rs",
      "+++ b/src/lib.rs",
      "@@ -1,6 +1,7 @@",
      " /* open comment",
      "-   old body",
      "+   new body e\u{301} 界界界",
      " */",
      " let s = r#\"",
      "+  fn inside_raw()",
      " \"#;",
      "@@ -20,2 +21,2 @@",
      "-/* removed only",
      "+let live = 1;",
      " let after = 2;",
    }, "\n")

    local logical = ui.diff(patch, nil, { logical = true })
    local by_body = {}
    for _, row in ipairs(logical) do
      if row.body then by_body[row.body] = row end
    end
    t.eq("syntax.comment", by_body["   old body"][1].style)
    t.eq("syntax.comment", by_body["   new body e\u{301} 界界界"][1].style)
    t.eq("syntax.comment", by_body["*/"][1].style)
    t.eq("syntax.string", by_body["  fn inside_raw()"][1].style)
    t.eq("syntax.keyword", by_body["let live = 1;"][1].style)
    t.eq("syntax.keyword", by_body["let after = 2;"][1].style)

    local wrapped = ui.diff(patch, 22)
    local wrapped_comment = {}
    for _, row in ipairs(wrapped) do
      if row.kind == "added" and row.new_line == 2 then
        local text = ""
        for i = 3, #row do
          local s = row[i]
          if s.text:match("%S") then t.eq("syntax.comment", s.style) end
          text = text .. s.text
        end
        wrapped_comment[#wrapped_comment + 1] = text:gsub("%s+$", "")
      end
    end
    assert(#wrapped_comment >= 2, "expected wide added comment line to wrap")
    t.eq("   new body e\u{301} 界界界", table.concat(wrapped_comment))

    local special = ui.diff(
      "diff --git a/Dockerfile b/Dockerfile\n--- a/Dockerfile\n+++ b/Dockerfile\n@@ -1 +1 @@\n-FROM rust:1.79\n+FROM rust:1.80",
      nil,
      { logical = true }
    )
    t.eq("syntax.keyword", special[5][1].style)
    t.eq("syntax.keyword", special[6][1].style)

    local flag = ui.diff("+// 🇺🇸x", 5, { language = "rs", numbers = false })
    t.eq(2, #flag)
    t.eq("// ", flag[1][2].text)
    t.eq("syntax.comment", flag[1][2].style)
    t.eq("🇺🇸x", flag[2][2].text)
    t.eq("syntax.comment", flag[2][2].style)
    t.eq(1, flag[1].part)
    t.eq(2, flag[2].part)
    t.eq(true, flag[2].last)
  end)
end)

t.it("releases diff and review resource registrations on reload", function()
  for _, name in ipairs { "naive.diff", "naive.review" } do
    require(name)
    package.loaded[name] = nil
    assert(require(name).open)
  end
end)

t.it("wraps a long Unicode comment without dropping bytes", function()
  local word = string.rep("界x", 45)
  local buffer = { replace = function(self, items) self.items = items end }
  require("naive.diff.document").build({
    buffer = buffer, files = diff.parse(sample_patch).files, loaded = true, revision = 1,
    comments = { { id = 1, path = "src/auth.lua", side = "new", start_line = 11, body = word } },
  }, { width = 48 })
  local text = {}
  for _, item in ipairs(buffer.items) do
    if item.id:match("^comment:1:body:") then
      for _, part in ipairs(item.lines[1].spans) do
        text[#text + 1] = part.text:gsub("│", ""):gsub(" ", "")
      end
    end
  end
  t.eq(word, table.concat(text))
end)

t.it("bounds LRU entries across image sizes and promotes reads and updates", function()
  local cache = require("naive.lru")(2)
  local image = {}
  cache:set(image, "small", "40x20")
  cache:set(image, "large", "80x40")
  t.eq("small", cache:get(image, "40x20"))
  cache:set("other", "third")
  t.eq(nil, cache:get(image, "80x40"))
  cache:set(image, "updated", "40x20")
  cache:set("last", "fourth")
  t.eq(nil, cache:get("other"))
  t.eq("updated", cache:get(image, "40x20"))
  cache:set(image, nil, "40x20")
  t.eq(nil, cache:get(image, "40x20"))
  t.eq("fourth", cache:get("last"))
end)
