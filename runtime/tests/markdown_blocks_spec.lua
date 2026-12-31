local t = require("test")
local ui = require("naive.ui")
local markdown = require("naive.markdown")
local mermaid = require("naive.mermaid")
local rows = require("naive.review.rows")
local gallery_mod = require("naive.review.images")

local action, timers
naive.keymap.set("n", "P", function()
  action()
end)
naive.keymap.set("n", "T", function()
  local ready = timers
  timers = {}
  for _, done in ipairs(ready) do
    done()
  end
end)

local function run_async(app, fn)
  timers = {}
  local prev = naive.defer
  naive.defer = function(_, done)
    timers[#timers + 1] = done
  end
  action = fn
  app:feed("P")
  local deadline = os.clock() + 5
  app:workers()
  while #timers > 0 and os.clock() < deadline do
    app:feed("T")
    app:workers()
  end
  naive.defer = prev
end

local sample_svg = [[<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">
  <rect width="80" height="40" rx="6" fill="#24283b" stroke="#7aa2f7"/>
  <text x="12" y="25" font-size="14" fill="#c0caf5">A -> B</text>
</svg>]]

t.it("decodes SVG bytes through naive.image.decode and naive.image.original", function(app)
  local result
  run_async(app, function()
    local preview = assert(naive.image.decode(sample_svg))
    local pw, ph = naive.image.resolution(preview)
    local orig = assert(naive.image.original(preview))
    local ow, oh = naive.image.resolution(orig)
    orig.graphic:release()
    result = {
      width = preview.width,
      height = preview.height,
      pw = pw,
      ph = ph,
      ow = ow,
      oh = oh,
      released = naive.image.resolution(orig) == nil,
      bad = naive.image.decode("<svg><broken"),
    }
  end)
  t.eq(160, result.width)
  t.eq(80, result.height)
  t.eq(160, result.pw)
  t.eq(80, result.ph)
  t.eq(160, result.ow)
  t.eq(80, result.oh)
  t.eq(true, result.released)
  t.eq(nil, result.bad)
end)

t.it("exposes shared code_block metadata for HTML and Markdown fenced blocks", function()
  local html = ui.html(
    [[
    <p>Intro</p>
    <section data-type="mermaid">
      <div class="render-plaintext-hidden">
        <pre lang="mermaid">flowchart LR
  A --&gt; B</pre>
      </div>
    </section>
    <p>Done</p>
  ]],
    nil,
    { logical = true }
  )
  local found = {}
  for _, line in ipairs(html) do
    if line.code_block then
      found[#found + 1] = line.code_block
    end
  end
  t.eq(2, #found)
  t.eq(found[1], found[2])
  t.eq("mermaid", found[1].language)
  t.eq("flowchart LR\n  A --> B", found[1].text)

  local md = ui.markdown("```card\ntitle: Status\nvalue: ok\n```\n", nil, { logical = true })
  t.eq("card", md[1].code_block.language)
  t.eq("title: Status\nvalue: ok", md[1].code_block.text)
  t.eq(md[1].code_block, md[2].code_block)
end)

t.it("renders registered Mermaid images and custom text blocks in PR review with foldable raw source", function(app)
  local prev_mermaid = markdown.register("mermaid", function(source, ctx)
    assert(source:find("A --> B", 1, true))
    assert(type(ctx.colors) == "table" and type(ctx.colors.background) == "string")
    return { image = assert(naive.image.decode(sample_svg)), alt = "Mermaid diagram" }
  end)
  local prev_card = markdown.register("card", function(source)
    return { lines = { { ui.span("CARD: " .. source:gsub("\n", " "), "accent", true) } } }
  end)
  local opened
  local viewer = require("naive.images")
  local prev_show = viewer.show
  viewer.show = function(images, index)
    opened = images[index].width
  end

  local gallery = gallery_mod.new(function() end)
  local pr = {
    tab = "Overview",
    gallery = gallery,
    data = {
      title = "Visual PR",
      headRefName = "feat/svg",
      baseRefName = "main",
      headRefOid = "1234567",
      additions = 10,
      deletions = 2,
      changedFiles = 2,
      bodyHTML = [[
        <p>Architecture</p>
        <section data-type="mermaid"><pre lang="mermaid">flowchart LR
  A --&gt; B</pre></section>
        <pre lang="card">status: green</pre>
      ]],
    },
  }

  local before = rows(pr)
  local pending_mermaid, pending_card
  for _, item in ipairs(before) do
    if item.code_block and item.code_block.language == "mermaid" then
      pending_mermaid = item.code_block
    end
    if item.code_block and item.code_block.language == "card" then
      pending_card = item.code_block
    end
  end
  assert(pending_mermaid and pending_card)

  run_async(app, function()
    markdown.resolve(pending_mermaid.language, pending_mermaid.text)
    markdown.resolve(pending_card.language, pending_card.text)
  end)

  local after = rows(pr)
  local diagram, mermaid_fold, mermaid_raw, card_row, card_fold
  for _, item in ipairs(after) do
    if item.fit and item.media and item.media.alt == "Mermaid diagram" then
      diagram = item
    end
    if item.fold and item.fold:find("fence:", 1, true) then
      local label = ""
      for _, part in ipairs(item.line) do
        label = label .. part.text
      end
      if label:find("mermaid", 1, true) then
        mermaid_fold = item
      end
      if label:find("card", 1, true) then
        card_fold = item
      end
    end
    if mermaid_fold and item.parent == mermaid_fold.fold then
      mermaid_raw = (mermaid_raw or 0) + 1
    end
    local text = ""
    for _, part in ipairs(item.line) do
      text = text .. part.text
    end
    if text:find("CARD: status: green", 1, true) then
      card_row = item
    end
  end
  assert(diagram and mermaid_fold and card_row and card_fold)
  t.eq(2, mermaid_raw)
  diagram.open_image()
  t.eq(160, opened)

  viewer.show = prev_show
  markdown.register("mermaid", prev_mermaid)
  markdown.register("card", prev_card)
end)

t.it("renders Mermaid through external CLIs with theme injection and falls back cleanly on error", function(app)
  local prev_cmd = mermaid.command
  local prev_sys = naive.system
  local prev_stat = naive.fs.stat
  local calls = {}
  naive.fs.stat = function(path)
    if path == "/bin/mmdr" or path == "/bin/mmdc" then
      return { type = "file" }
    end
  end
  naive.system = function(argv, opts)
    calls[#calls + 1] = { argv = argv, stdin = opts.stdin }
    if argv[1] == "/bin/mmdr" then
      return { code = 0, stdout = sample_svg, stderr = "" }
    end
    return { code = 1, stdout = "", stderr = "boom" }
  end

  local ok_img, failed_img, kept_init
  run_async(app, function()
    mermaid.command = "/bin/mmdr"
    ok_img = mermaid.render("flowchart LR\n  A --> B", {
      language = "mermaid",
      colors = {
        dark = true,
        background = "#1a1b26",
        surface = "#24283b",
        panel = "#1f2335",
        text = "#c0caf5",
        muted = "#565f89",
        border = "#3b4261",
      },
    })
    kept_init = mermaid.render('%%{init: {"theme": "forest"}}%%\nflowchart LR\n  A --> B', {
      language = "mermaid",
      colors = { dark = true, background = "#1a1b26" },
    })
    mermaid.command = "/bin/mmdc"
    failed_img = mermaid.render("flowchart LR\n  A --> B", { language = "mermaid", colors = { dark = false } })
  end)

  assert(ok_img and ok_img.image and ok_img.image.width == 160)
  t.eq("Mermaid diagram", ok_img.alt)
  t.eq({ "/bin/mmdr", "-i", "-", "-e", "svg", "-t", "dark" }, calls[1].argv)
  assert(calls[1].stdin:find("%%{init:", 1, true))
  assert(calls[1].stdin:find("#1a1b26", 1, true))
  assert(kept_init and kept_init.image)
  assert(calls[2].stdin:find("forest", 1, true) and not calls[2].stdin:find("#1a1b26", 1, true))
  t.eq(nil, failed_img)
  t.eq(
    { "/bin/mmdc", "-i", "-", "-o", "-", "-e", "png", "-t", "default", "-b", "transparent", "-s", "2", "-q" },
    calls[3].argv
  )

  mermaid.command = prev_cmd
  mermaid.reset()
  naive.system = prev_sys
  naive.fs.stat = prev_stat
end)

t.it("renders settled Mermaid blocks inline in chat history and opens them in the image viewer", function(app)
  local calls = 0
  local prev_mermaid = markdown.register("mermaid", function(source)
    calls = calls + 1
    assert(source:find("A --> B", 1, true))
    return { image = assert(naive.image.decode(sample_svg)), alt = "Mermaid diagram" }
  end)

  local opened
  local viewer = require("naive.images")
  local prev_show = viewer.show
  viewer.show = function(images, index)
    opened = images[index].width
  end

  local md_text = "Here is the flow:\n\n```mermaid\nflowchart LR\n  A --> B\n```\n"
  local patch = naive.buffers.markdown_blocks(md_text, { prefix = "m/", width = 60 })
  local code_item
  for _, op in ipairs(patch.inserted or {}) do
    if op.item.code_block then
      code_item = op.item
    end
  end
  assert(code_item)
  t.eq("mermaid", code_item.code_block.language)
  t.eq("flowchart LR\n  A --> B", code_item.code_block.text)

  run_async(app, function()
    markdown.resolve(code_item.code_block.language, code_item.code_block.text)
  end)
  t.eq(1, calls)
  local rendered = assert(markdown.lookup("mermaid", code_item.code_block.text))
  assert(rendered.image and rendered.image.graphic)
  t.eq(rendered.image, markdown.find_image(rendered.image.graphic))

  local prev_turns = naive.sessions.turns
  local prev_win_session = naive.windows.session
  naive.windows.session = function()
    return 1
  end
  naive.sessions.turns = function()
    return {}
  end
  run_async(app, function()
    viewer.open(rendered.image.graphic)
  end)
  t.eq(160, opened)

  naive.sessions.turns = prev_turns
  naive.windows.session = prev_win_session
  viewer.show = prev_show
  markdown.register("mermaid", prev_mermaid)
end)

t.it("re-renders fenced blocks with updated palette colors when the colorscheme changes", function(app)
  local seen = {}
  local notified = 0
  local unwatch = markdown.on_change(function()
    notified = notified + 1
  end)
  local prev_mermaid = markdown.register("mermaid", function(_, ctx)
    seen[#seen + 1] = ctx.colors.dark
    return { lines = { { ui.span(ctx.colors.dark and "dark" or "light") } } }
  end)
  local prev_scheme = naive.colorscheme()
  run_async(app, function()
    naive.colorscheme("naive")
    markdown.resolve("mermaid", "graph LR\n  A-->B")
  end)
  t.eq({ true }, seen)
  local before_switch = notified
  run_async(app, function()
    naive.colorscheme("paper")
    markdown.resolve("mermaid", "graph LR\n  A-->B")
  end)
  assert(notified > before_switch)
  t.eq({ true, false }, seen)
  local panel_colors = {}
  markdown.register("mermaid", function(_, ctx)
    panel_colors[#panel_colors + 1] = ctx.colors.panel
    return { lines = { ctx.colors.panel } }
  end)
  run_async(app, function()
    naive.colorscheme("naive", { overrides = { panel = { bg = "#111111" } } })
    markdown.resolve("mermaid", "graph LR\n  A-->B")
  end)
  run_async(app, function()
    naive.colorscheme("naive", { overrides = { panel = { bg = "#222222" } } })
    markdown.resolve("mermaid", "graph LR\n  A-->B")
  end)
  t.eq({ "#111111", "#222222" }, panel_colors)
  naive.colorscheme(prev_scheme)
  unwatch()
  markdown.register("mermaid", prev_mermaid)
end)

t.it("retries fenced blocks that exceeded the loader concurrency cap on the next pass", function(app)
  local prev_card = markdown.register("card", function(source)
    return { lines = { { ui.span("ok:" .. source) } } }
  end)
  run_async(app, function()
    markdown.resolve("card", "one")
    markdown.resolve("card", "two")
    markdown.resolve("card", "three")
  end)
  assert(markdown.lookup("card", "one"))
  assert(markdown.lookup("card", "two"))
  t.eq(nil, markdown.lookup("card", "three"))
  run_async(app, function()
    markdown.resolve("card", "three")
  end)
  assert(markdown.lookup("card", "three"))
  markdown.register("card", prev_card)
end)

t.it("splits nested fenced blocks inside lists and blockquotes while preserving surrounding text", function()
  local nested = table.concat({
    "- before",
    "",
    "  ```mermaid",
    "  flowchart LR",
    "    A --> B",
    "  ```",
    "",
    "- after",
    "",
    "> quoted intro",
    ">",
    "> ```mermaid",
    "> flowchart LR",
    ">   C --> D",
    "> ```",
  }, "\n")
  local patch = naive.buffers.markdown_blocks(nested, { prefix = "n/", width = 60 })
  local items = patch.inserted or {}
  t.eq(5, #items)
  t.eq(nil, items[1].item.code_block)
  t.eq("mermaid", items[2].item.code_block.language)
  t.eq("flowchart LR\n  A --> B", items[2].item.code_block.text)
  assert((items[2].item.code_block.indent or 0) > 0)
  t.eq(nil, items[3].item.code_block)
  t.eq(nil, items[4].item.code_block)
  t.eq("mermaid", items[5].item.code_block.language)
  t.eq("flowchart LR\n  C --> D", items[5].item.code_block.text)
  assert((items[5].item.code_block.indent or 0) > 0)
end)

t.it("tracks unregistered fenced languages in PR documents and normalizes string lines", function(app)
  local document = require("naive.review.document")
  local replaced = {}
  local fake_buffer = {
    replace = function(_, items)
      replaced = items
    end,
  }
  local pr = {
    tab = "Overview",
    inputs = { Overview = naive.state.atom {} },
    documents = {},
    buffers = { Overview = fake_buffer },
    data = {
      title = "Late plugin PR",
      headRefName = "feat/late",
      baseRefName = "main",
      headRefOid = "1234567",
      additions = 1,
      deletions = 0,
      changedFiles = 1,
      bodyHTML = [[<pre lang="latecard">alpha</pre>]],
    },
  }

  local initial = document.get(pr)
  t.eq(true, initial.fences.latecard)
  assert(#replaced > 0)

  local invalidated = false
  local unwatch = markdown.on_change(function(lang)
    if not lang or initial.fences[lang] then
      pr.documents.Overview = nil
      invalidated = true
    end
  end)
  local prev = markdown.register("latecard", function(source)
    return { lines = { "Rendered " .. source } }
  end)
  t.eq(true, invalidated)

  run_async(app, function()
    markdown.resolve("latecard", "alpha")
  end)
  local rebuilt = document.get(pr)
  local found_text
  for _, item in ipairs(rebuilt.rows) do
    local text = ""
    for _, part in ipairs(item.line) do
      text = text .. part.text
    end
    if text:find("Rendered alpha", 1, true) then
      found_text = text
    end
  end
  assert(found_text)

  unwatch()
  markdown.register("latecard", prev)
end)

t.it("preserves the comment filter owner for nested fence source inside compacted bot comments", function(app)
  local document = require("naive.review.document")
  local prev = markdown.register("card", function(source)
    return { lines = { "Summary: " .. source } }
  end)
  run_async(app, function()
    markdown.resolve("card", "details")
  end)
  local pr = {
    tab = "Comments",
    inputs = { Comments = naive.state.atom {} },
    documents = {},
    buffers = { Comments = { replace = function() end } },
    navigation = {},
    reports = {},
    threads = {},
    data = {
      title = "Bot comment PR",
      headRefName = "feat/bot",
      baseRefName = "main",
      headRefOid = "1234567",
      additions = 1,
      deletions = 0,
      changedFiles = 1,
      comments = {
        {
          id = "bot-1",
          author = { login = "chatgpt-codex-connector[bot]" },
          createdAt = "2026-12-27T18:00:00Z",
          body = table.concat({
            "<!-- codex-pull-request-review-summary -->",
            "| Review | Status | Commit | Review trigger |",
            "| --- | --- | --- | --- |",
            "| **Code Review** | ✅ **Completed** | `1234567` | Push |",
            "",
            "```card",
            "details",
            "```",
          }, "\n"),
          bodyHTML = [[<p>Summary</p><pre lang="card">details</pre>]],
        },
      },
    },
  }
  local doc = document.get(pr)
  local comment_key, raw_id
  for _, row in ipairs(doc.rows) do
    if row.fold and row.fold:match("^comment:") then
      comment_key = row.fold
    end
    if row.parent and row.parent:match("^fence:") and row.full == true then
      raw_id = row.id
    end
  end
  assert(comment_key and raw_id)
  local prev_doc = ui.document
  local mounted
  ui.document = function(spec)
    mounted = spec
    return spec
  end
  document.mount(pr)
  ui.document = prev_doc
  t.eq(false, mounted.filter(raw_id))
  pr.reports[comment_key] = true
  t.eq(true, mounted.filter(raw_id))
  markdown.register("card", prev)
end)

t.it("markdown find_image keeps a shared graphic while another cached block still uses it", function(app)
  local shared = { graphic = "shared-graphic-hash", width = 100, height = 40 }
  local prev_a = markdown.register("langa", function()
    return { image = shared }
  end)
  local prev_b = markdown.register("langb", function()
    return { image = shared }
  end)
  run_async(app, function()
    markdown.resolve("langa", "same")
    markdown.resolve("langb", "same")
  end)
  t.eq(shared, markdown.find_image("shared-graphic-hash"))
  markdown.register("langa", prev_a)
  t.eq(shared, markdown.find_image("shared-graphic-hash"))
  markdown.register("langb", prev_b)
  t.eq(nil, markdown.find_image("shared-graphic-hash"))
end)

t.it("keeps rendered fence source folds collapsed inside open review threads", function(app)
  local document = require("naive.review.document")
  local prev = markdown.register("card", function(src)
    return { lines = { { ui.span("CARD: " .. src, "accent") } } }
  end)
  run_async(app, function()
    markdown.resolve("card", "diagram")
  end)
  local captured
  local pr = {
    number = 277,
    tab = "Comments",
    inputs = { Comments = naive.state.atom {} },
    documents = {},
    buffers = {
      Comments = {
        replace = function(_, items)
          captured = items
        end,
      },
    },
    navigation = {},
    reports = {},
    threads = {
      {
        id = "thread-open-1",
        path = "src/main.lua",
        line = 12,
        isResolved = false,
        isOutdated = false,
        comments = {
          nodes = {
            {
              id = "tc-1",
              author = { login = "reviewer" },
              createdAt = "2026-12-27T18:00:00Z",
              body = "```card\ndiagram\n```",
              bodyHTML = [[<pre lang="card">diagram</pre>]],
            },
          },
        },
      },
    },
    data = {
      title = "Thread PR",
      headRefName = "feat/thread",
      baseRefName = "main",
      headRefOid = "1234567",
      additions = 1,
      deletions = 0,
      changedFiles = 1,
      comments = {},
    },
  }
  document.get(pr)
  local thread_item, fence_item
  for _, item in ipairs(captured) do
    if item.id == "thread:thread-open-1" then
      thread_item = item
    elseif item.id:match("^fence:thread:thread%-open%-1:") then
      fence_item = item
    end
  end
  assert(thread_item and fence_item)
  t.eq(false, thread_item.folded)
  t.eq(true, fence_item.folded)
  markdown.register("card", prev)
end)
