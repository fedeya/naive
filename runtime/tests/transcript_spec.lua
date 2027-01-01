local t = require("test")
local transcript = require("naive.transcript")

t.describe("Delivery progress", function()
  t.it("uses muted labels for the default and OpenCode progress keys", function()
    local labels = {
      sending = "Sending…", connecting = "Connecting…",
      resuming = "Resuming…", working = "Working…",
    }
    for key, label in pairs(labels) do
      t.eq({ naive.ui.span(label, "muted") }, transcript.progress[key])
    end
  end)

  t.it("keeps progress out of the message blocks in every bundled view", function()
    local prompt = { id = "prompt", kind = "prompt", status = "running" }
    local turn = { prompt = prompt, items = {}, status = "sending", progress = "resuming" }
    for _, view in ipairs { "full", "compact", "minimal" } do
      t.eq({ naive.ui.item(prompt) }, transcript.views[view](turn))
    end
  end)
end)

t.describe("Conversation boundaries", function()
  t.it("keeps compaction between messages in every view", function()
    local prompt = { kind = "prompt" }
    local before, after = { kind = "message" }, { kind = "message" }
    local marker = { kind = "compaction", title = "Context compacted", status = "completed" }
    local turn = { prompt = prompt, items = { before, marker, after }, status = "done" }
    for _, name in ipairs { "full", "compact", "minimal" } do
      local blocks = transcript.views[name](turn, { width = 50 })
      t.eq(before, blocks[2].source)
      t.eq(marker, blocks[3].source)
      t.eq(after, blocks[4].source)
    end
    local line = transcript.items.compaction(marker, { width = 50 })[1].text[1]
    t.eq("border", line[1].style)
    t.eq(naive.ui.span("Context compacted", "special"), line[2])
    t.eq(46, naive.str.width(line[1].text .. line[2].text .. line[3].text))
    t.eq("Context compacted", transcript.items.compaction(marker, { width = 22 })[1].text[1][1].text)
  end)

  t.it("keeps the original prompt or its plugin renderer after a provider change", function()
    local data = { previous_provider = "codex", provider = "opencode" }
    local item = { kind = "prompt", status = "completed", data = data }
    local view = { width = 60 }
    local blocks = transcript.items.prompt(item, view)
    local line = blocks[1].text[1]
    t.eq(naive.ui.span("Codex", "agent.codex"), line[2])
    t.eq(naive.ui.span(" → ", "muted"), line[3])
    t.eq(naive.ui.span("OpenCode", "agent.opencode"), line[4])
    for width = 5, 65 do
      local cells = 0
      local row = transcript.items.prompt(item, { width = width })[1].text[1]
      for _, part in ipairs(row) do cells = cells + naive.str.width(part.text) end
      assert(cells > 0 and cells <= width - 4)
      if width >= 24 then t.eq(width - 4, cells) end
    end
    t.eq(naive.ui.item(item), blocks[2])
    data.origin = { kind = "build" }
    transcript.origins.build = function() return { naive.ui.text("Build finished", { key = "build" }) } end
    blocks = transcript.items.prompt(item, view)
    t.eq("Build finished", blocks[2].text)
    data.provider = "codex"
    t.eq(1, #transcript.items.prompt(item, view))
  end)

  t.it("keeps Claude orange on either side of a handoff", function()
    local function row(from, to, width)
      local data = { previous_provider = from, provider = to }
      return transcript.items.prompt({ status = "completed", data = data }, { width = width })[1].text[1]
    end
    local forward, back = row("codex", "claude", 60), row("claude", "codex", 60)
    t.eq(forward[2], back[4])
    t.eq(forward[4], back[2])
    t.eq("agent.claude", row("codex", "claude", 10)[1].style)
    for scheme, color in pairs { naive = "#f28c55", paper = "#aa4618" } do
      naive.colorscheme(scheme)
      t.eq(color, naive.ui.highlight.get(forward[4].style).fg)
    end
  end)
end)

t.describe("Tool output", function()
  t.it("chooses a formatter from command and provider metadata", function()
    local bodies = transcript.bodies
    local function command(action)
      return bodies.command { data = { actions = { action } } }
    end
    t.eq({ format = "shell" }, bodies.command { data = { command = "cargo test" } })
    t.eq({ format = "code", language = "rs" }, command { type = "read", name = "lib.rs" })
    t.eq({ format = "search" }, command { type = "search" })
    t.eq({ format = "search" }, bodies.tool { data = { tool = "Grep" } })
    local read = { tool = "Read", input = { file_path = "main.py" } }
    t.eq({ format = "code", language = "py" }, bodies.tool { data = read })
    transcript.formats.command = "markdown"
    t.eq(nil, command { type = "search" })
  end)

  t.it("keeps exit status visible when the summary is narrow", function()
    local item = {
      kind = "command", status = "failed", title = "Shell   cargo test",
      data = { command = "cargo test", exit_code = 101, duration_ms = 1234 },
    }
    local function summary(width, expanded)
      local spans = transcript.renderers.command(item, { width = width, expanded = expanded }).summary
      local text = {}
      for i, span in ipairs(spans) do text[i] = span.text end
      return table.concat(text), spans
    end
    local wide, spans = summary(40, true)
    assert(spans[2].bold)
    t.eq("Shell   ", spans[2].text)
    assert(wide:match("^▾ Shell   cargo test") and wide:match("1%.2s · exit 101$"), wide)
    assert(summary(16, false):match("exit 101$"))
  end)
end)

t.describe("Activity footer", function()
  local activity = require("naive.components.activity")

  t.it("shows handoff only while delivering to a different agent in this window", function()
    local session = { id = 2, provider = "claude" }
    local ctx = { width = 48, height = 8, status = "sending", elapsed_ms = 0,
      session = 2, sessions = { { id = 1, provider = "codex", conversation_provider = "claude" }, session },
      progress = "connecting", interrupt = function() end, vim = true }
    t.eq("Connecting…", activity(ctx)[2][4].text)
    session.conversation_provider = "codex"
    t.eq("Handing off…", activity(ctx)[2][4].text)
    session.unseen_turns, ctx.progress = 1, "resuming"
    t.eq("Handing off…", activity(ctx)[2][4].text)
    ctx.status = "error"
    t.eq(nil, activity(ctx))
    session.send_failed, ctx.status = true, "sending"
    t.eq("Handing off…", activity(ctx)[2][4].text)
    session.conversation_provider, ctx.status, ctx.progress = "claude", "working", nil
    ctx.activity = "compacting"
    t.eq("Compacting…", activity(ctx)[2][4].text)
    ctx.status, ctx.progress = "sending", "sending"
    t.eq("Sending…", activity(ctx)[2][4].text)
  end)

  t.it("shares the spinner row with temporary activity and gives delivery priority", function()
    local ctx = { width = 48, height = 8, status = "working", elapsed_ms = 0,
      interrupt = function() end, vim = true }
    local idle = activity(ctx)
    ctx.activity = "reconnecting"
    t.eq("Reconnecting…", activity(ctx)[2][4].text)
    ctx.progress = "sending"
    t.eq("Sending…", activity(ctx)[2][4].text)
    ctx.progress = nil
    ctx.activity = "compacting"
    t.eq("Compacting…", activity(ctx)[2][4].text)
    ctx.width = 20
    local narrow = activity(ctx)[2]
    t.eq(ctx.interrupt, narrow[#narrow].on_click)
    t.eq(4, #narrow)
    ctx.width = 48
    ctx.activity = nil
    t.eq(idle, activity(ctx))
  end)

  t.it("keeps the gap outside the transcript and yields it in short windows", function()
    local ctx = { width = 48, height = 8, status = "sending", elapsed_ms = 0,
      progress = "sending", interrupt = function() end, vim = true }
    local rows, delay = activity(ctx)
    t.eq(2, #rows)
    t.eq("", rows[1])
    t.eq("Sending…", rows[2][4].text)
    t.eq("Ctrl-a x interrupt", rows[2][#rows[2]].text)
    assert(rows[2][#rows[2]].on_click == ctx.interrupt)
    t.eq(90, delay)
    ctx.height = 2
    t.eq(1, #activity(ctx))
    ctx.status = "done"
    t.eq(nil, activity(ctx))
  end)

  t.it("uses the active surface for new messages and respects highlight overrides", function()
    local hl = naive.ui.highlight
    for name in pairs(require("naive.ui.schemes")) do
      naive.colorscheme(name)
      t.eq(hl.get("surface").bg, hl.get("transcript.new_messages").bg)
    end
    naive.colorscheme("paper", { overrides = {
      surface = { bg = "#abcdef" }, ["transcript.new_messages"] = { bold = false },
    } })
    t.eq({ bg = "#abcdef", bold = false }, hl.get("transcript.new_messages"))
  end)

  t.it("tracks streamed replies independently in paused windows", function()
    local bytes = 10
    local ctx = { session = 1, window = 11, width = 48, height = 8, status = "working",
      elapsed_ms = 0, follow = function() end, latest_item = function(kind)
        t.eq("message", kind)
        return 0, "answer", bytes
      end }
    t.eq("", activity(ctx)[1])
    bytes = 15
    local rows = activity(ctx)
    t.eq("  ↓ New messages  ", rows[1][2].text)
    t.eq("transcript.new_messages", rows[1][2].style)
    assert(rows[1][2].on_click == ctx.follow)
    ctx.window = 12
    t.eq("", activity(ctx)[1])
    ctx.status = "done"
    t.eq(nil, activity(ctx))
    ctx.window = 11
    ctx.width = 12
    t.eq("  ↓ New  ", activity(ctx)[1][2].text)
    ctx.width = 7
    t.eq(" ↓ New ", activity(ctx)[1][2].text)
    ctx.width = 1
    t.eq("↓", activity(ctx)[1][2].text)
    ctx.follow = nil
    t.eq(nil, activity(ctx))
    ctx.follow = function() end
    t.eq(nil, activity(ctx))
  end)

  t.it("links outstanding tasks and keeps the remaining wait visible after a report", function()
    local function child(id, title)
      return { id = id, title = title, parent = 1, links = { ["naive:report"] = "pending" } }
    end
    local first, second = child(2, "Review"), child(3, "Run tests")
    local ctx = { session = 1, width = 50, height = 10, status = "done", sessions = { { id = 1 }, first, second } }
    local rows = activity(ctx)
    t.eq("Waiting for 2 agents", rows[2][2].text)
    t.eq("Review", rows[3][2].text)
    local focused
    naive.sessions.focus = function(id) focused = id end
    rows[4][2].on_click()
    t.eq(3, focused)
    ctx.height, second.status = 2, "needs_input"
    rows = activity(ctx)
    t.eq("Needs your input · Run tests", rows[1][2].text)
    t.eq(" +1", rows[1][3].text)
    ctx.height, second.status = 10, "working"
    first.links["naive:report"] = "sent"
    t.eq("Waiting for Run tests", activity(ctx)[2][2].text)
    second.status = "needs_input"
    rows = activity(ctx)
    t.eq("Needs your input · Run tests", rows[2][2].text)
    t.eq(2, #rows)
    second.links["naive:report"] = "sent"
    t.eq(nil, activity(ctx))
  end)

  t.it("summarizes large groups, preserving requests and the epic's nested progress", function()
    local parent = { id = 1, links = {} }
    local sessions = { parent }
    local ctx = { session = 1, width = 60, height = 10, status = "done", sessions = sessions }
    for id = 2, 6 do
      sessions[id] = { id = id, title = "Task " .. id, status = id <= 4 and "working" or "done",
        parent = id == 6 and 2 or 1,
        links = { ["naive:subagent"] = "spawn", ["naive:report"] = id <= 4 and "pending" or "sent" } }
    end
    local rows = activity(ctx)
    t.eq(2, #rows)
    t.eq("Waiting for 3 agents · 1 of 4 completed ▸", rows[2][2].text)
    assert(rows[2][2].on_click == require("naive.subagents").pick)
    parent.links["epic:notes"] = "example"
    t.eq("Waiting for 3 agents · 2 of 5 completed ▸", activity(ctx)[2][2].text)
    sessions[4].status, ctx.width = "needs_input", 34
    rows = activity(ctx)
    t.eq(3, #rows)
    t.eq("Needs your input · Task 4", rows[2][2].text)
    t.eq("Waiting for 3 agents · 2/5 ▸", rows[3][2].text)
    sessions[4].links["naive:report"] = "sent"
    t.eq("Waiting for 2 agents", activity(ctx)[2][2].text)
  end)

  t.it("follows the current session title and ignores timers and unrelated tasks", function()
    local session = { id = 1, links = {
      ["naive:schedule:1"] = '{"action":"prompt","wait":{"on":"session","key":"other","name":"Old"}}',
      ["naive:schedule:2"] = '{"action":"prompt","next":1234}',
    } }
    local other = { id = 2, uuid = "other", title = "Build" }
    local ctx = { session = 1, width = 50, height = 10, status = "done", sessions = { other, session } }
    t.eq("Waiting for Build", activity(ctx)[2][2].text)
    session.links["naive:schedule:1"] = nil
    t.eq(nil, activity(ctx))
    session.background = 2
    t.eq("Waiting for 2 background tasks", activity(ctx)[2][2].text)
    session.send_failed = true
    t.eq(nil, activity(ctx))
  end)

  t.it("distinguishes merge waits, passive watches and due prompts", function()
    local session = { id = 1, links = {} }
    local ctx = { session = 1, width = 60, height = 10, status = "done", sessions = { session } }
    local url = "https://github.com/demo/shop/pull/123"
    local entry = { action = "prompt", wait = { on = "pull_request", key = url } }
    local function draw()
      session.links["naive:schedule:1"] = naive.json.encode(entry)
      return activity(ctx)
    end
    local opened
    require("naive.links").open = function(link) opened = link end
    local rows = draw()
    t.eq("Waiting for PR #123 to merge or close", rows[2][2].text)
    t.eq("    Will resume automatically", rows[3][1].text)
    rows[2][2].on_click()
    t.eq(url, opened)
    session.stage = "settled"
    t.eq(nil, draw())
    session.stage, entry.next = nil, 1
    t.eq("Resuming…", draw()[2][2].text)
    entry.next, entry.wait.on, entry.action = nil, "activity", "activity"
    t.eq("Watching PR #123 for CI and review updates", draw()[2][2].text)
    ctx.height, ctx.width = 2, 18
    rows = draw()
    t.eq(1, #rows)
    assert(naive.str.width(rows[1][2].text) <= 14)
    naive.g.schedules = false
    t.eq(nil, draw())
  end)

  t.it("uses elapsed time and pauses for requests without hiding stop", function()
    local ctx = { width = 24, height = 8, status = "working", elapsed_ms = 95,
      interrupt = function() end, vim = true }
    local rows, delay = activity(ctx)
    t.eq("⠙", rows[2][2].text)
    t.eq(85, delay)
    ctx.waiting = true
    rows, delay = activity(ctx)
    t.eq(nil, delay)
    t.eq("stop", rows[2][#rows[2]].text)
    ctx.interrupt = nil
    t.eq(nil, activity(ctx))
  end)
end)

t.describe("Image previews", function()
  t.it("shares a pending file between Markdown and a tool and only activates decoded pixels", function()
    local pending, loaded = {}, { width = 640, height = 480, graphic = "abc" }
    local thumbnail = { width = 640, height = 480, source = { key = "file" } }
    local item = { data = { images = { { offset = 6, thumbnail = thumbnail } } } }
    local tool = { data = { thumbnail = thumbnail }, status = "completed" }
    naive.defer = function(_, run) pending[#pending + 1] = run end
    naive.image.decode = function(source)
      t.eq("file", source.key)
      return loaded
    end
    local function message() return transcript.bodies.message(item).images[1] end
    t.eq({ offset = 6, thumbnail = thumbnail }, message())
    t.eq(thumbnail, transcript.bodies.tool(tool, { expanded = true }).thumbnail)
    t.eq(1, #pending)
    pending[1]()
    t.eq({ offset = 6, thumbnail = loaded, value = "image:abc" }, message())
    t.eq(loaded, transcript.bodies.tool(tool, { expanded = true }).thumbnail)
    t.eq(1, #pending)
  end)

  t.it("keeps the text when the file disappears after measurement", function()
    local thumbnail = { source = { key = "gone" } }
    local item = { data = { images = { { offset = 6, thumbnail = thumbnail } } } }
    local start
    naive.defer = function(_, run) start = run end
    naive.image.decode = function() return nil end
    t.eq(thumbnail, transcript.bodies.message(item).images[1].thumbnail)
    start()
    t.eq({}, transcript.bodies.message(item).images)
  end)

  t.it("loads a restored video once after layout and retains the link on failure", function()
    local pending, calls = {}, 0
    local path = "/work/demo clip.mp4"
    local stat = { type = "file", size = 42, mtime = 1 }
    naive.fs.stat = function() return stat end
    local video = require("naive.video")
    local source = { video = true, path = path, key = video.key(path, stat) }
    local placeholder = { width = 640, height = 360, source = source }
    local item = { data = { images = { { offset = 10, thumbnail = placeholder, video = path } } } }
    local function render() return transcript.bodies.message(item).images end
    naive.defer = function(_, run) pending[#pending + 1] = run end
    naive.system = function(argv, opts)
      calls = calls + 1
      t.eq("ffmpeg", argv[1])
      t.eq(path, opts.stdin_path)
      assert(opts.binary)
      return calls == 1 and { code = 0, stdout = "png" } or { code = 1 }
    end
    naive.image.decode = function(bytes)
      t.eq("png", bytes)
      return { width = 180, height = 360, graphic = "abc" }
    end
    t.eq(placeholder, render()[1].thumbnail)
    t.eq(path, render()[1].value)
    t.eq(0, calls)
    t.eq(1, #pending)
    pending[1]()
    t.eq("abc", render()[1].thumbnail.graphic)
    t.eq(path, render()[1].value)
    t.eq(1, #pending)
    stat.mtime = 2
    source.key = video.key(path, stat)
    t.eq(placeholder, render()[1].thumbnail)
    pending[2]()
    t.eq({}, render())
    t.eq(2, #pending)
    stat.mtime = 3
    source.key = video.key(path, stat)
    t.eq(placeholder, render()[1].thumbnail)
    stat.mtime = 4
    pending[3]()
    t.eq(2, calls)
    t.eq({}, render())
  end)

  t.it("opens video posters in the system player and skips them in :images", function(app)
    app:open("/work/project")
    local path = "/work/project/demo clip.mp4"
    local item = { kind = "message", data = { images = {
      { offset = 10, thumbnail = { graphic = "abc" }, video = path },
      { offset = 20, thumbnail = { graphic = "def" } },
    } } }
    local previews = transcript.bodies.message(item).images
    t.eq(path, previews[1].value)
    t.eq("image:def", previews[2].value)
    local opened
    naive.system = function(argv)
      if argv[1] == "uname" then return { code = 0, stdout = "Darwin" } end
      if argv[1] == "sh" then return { code = 0, stdout = "\0\0\0 ftypmp42" } end
      opened = argv
      return { code = 0 }
    end
    transcript.on_click(previews[1].value)
    t.eq({ "open", path }, opened)
    item.data.images[2] = nil
    naive.sessions.turns = function() return { { items = { item } } } end
    app:feed(":")
    app:filter("images")
    app:feed("<CR>")
    t.eq("No images in this session", app:notice())
  end)

  t.it("opens one inline tool preview and browses distinct results in order", function(app)
    app:open("/work/project")
    local images = require("naive.images")
    local old = { graphic = "old" }
    local first, second = { graphic = "a" }, { graphic = "b" }
    local tool = { kind = "tool", status = "completed", data = {
      thumbnail = first, thumbnail_index = 2, images = {
        { index = 3, thumbnail = first }, { index = 5, thumbnail = second },
      },
    } }
    local turns = {
      { items = { { kind = "tool", data = { thumbnail = old } } } },
      { items = { tool, { kind = "message", data = { images = { { offset = 9, thumbnail = first } } } } } },
    }
    naive.windows.session = function() return 1 end
    naive.sessions.turns = function() return turns end
    local opened, index
    images.show = function(list, at) opened, index = list, at end
    local body = transcript.bodies.tool(tool, { expanded = true })
    t.eq("image:a", body.value)
    transcript.on_click(body.value)
    t.eq({ old, first, second }, opened)
    t.eq(2, index)
    opened, index = nil, nil
    app:feed(":")
    app:filter("images")
    app:feed("<CR>")
    t.eq(2, index)
    t.eq({ old, first, second }, opened)
    t.eq(2, #tool.data.images)
  end)

  t.it("opens the last occurrence before and after a restored file matches an earlier graphic", function(app)
    app:open("/work/project")
    local images = require("naive.images")
    local first = { graphic = "a", width = 1, height = 2 }
    local second = { graphic = "b", width = 2, height = 1 }
    local file = { source = { key = "file" }, width = 1, height = 2 }
    local tool = { kind = "tool", status = "completed", data = { thumbnail = second } }
    local turns = { { items = {
      { kind = "tool", data = { thumbnail = first } },
      tool,
      { kind = "message", data = { images = {
        { offset = 4, thumbnail = file },
        { offset = 8, thumbnail = second, video = "clip.mp4" },
        { offset = 12, thumbnail = {} },
      } } },
    } } }
    naive.windows.session = function() return 1 end
    naive.sessions.turns = function() return turns end
    local pending, opened, index
    naive.defer = function(_, run) pending = run end
    naive.image.decode = function() return first end
    images.show = function(list, at) opened, index = list, at end
    local function command()
      opened, index = nil, nil
      app:feed(":")
      app:filter("images")
      app:feed("<CR>")
    end
    command()
    t.eq({ first, second, file }, opened)
    t.eq(3, index)
    t.eq(nil, pending)
    images.resolve(file)
    pending()
    command()
    t.eq({ first, second }, opened)
    t.eq(1, index)
    transcript.on_click(transcript.bodies.tool(tool, { expanded = true }).value)
    t.eq(2, index)
    t.eq({ first, second }, opened)
  end)

  t.it("uses one thumbnail size for live previews and manual expansion", function()
    local thumbnail = { width = 640, height = 480 }
    local item = { status = "completed", title = "View    sample.png", data = { thumbnail = thumbnail } }
    local view = { expanded = false, width = 64 }
    t.eq(nil, transcript.bodies.tool(item, view))
    t.eq(nil, transcript.bodies.command(item, view))
    view.live_preview = true
    local body = transcript.bodies.tool(item, view)
    t.eq({ format = "image", thumbnail = thumbnail, columns = 48, rows = 10 }, body)
    local summary = transcript.renderers.tool(item, view).summary
    assert(summary[#summary].text:find("640×480"))
    t.eq(body, transcript.bodies.command(item, view))
    view.live_preview, view.expanded = false, true
    t.eq(body, transcript.bodies.tool(item, view))
    t.eq(body, transcript.bodies.command(item, view))
    transcript.formats.tool = "text"
    t.eq(nil, transcript.bodies.tool(item, view))
  end)

  t.it("recovers persisted message image sources from path, video, and legacy offsets", function()
    local images = require("naive.images")
    local video = require("naive.video")
    local orig_frame = video.frame
    local orig_sessions_list = naive.sessions.list
    local orig_cached = naive.image.cached
    local orig_decode = naive.image.decode
    local orig_defer = naive.defer
    local pending, decoded, frames = {}, {}, {}

    naive.defer = function(_, run) pending[#pending + 1] = run end
    naive.sessions.list = function(filter)
      t.eq(7, filter.id)
      return { { id = 7, cwd = "/work/project" } }
    end
    naive.image.cached = function() return false, false end
    naive.image.decode = function(input)
      decoded[#decoded + 1] = input
      return type(input) == "table" and { graphic = input.path } or { graphic = input }
    end
    video.frame = function(path, key)
      frames[#frames + 1] = { path = path, key = key }
      return "frame:" .. path
    end

    local text = "![Video](clip.mp4) ![Saved](/abs/saved.png) ![Legacy](media/legacy%20shot.jpg)"
      .. " ![Esc](foo\\(bar\\).png) ![Ang1](<foo(bar.png>) ![Ang2](<foo)bar.png>) ![Ent](a&amp;b.png)"
    local links = naive.markdown.links(text)
    t.eq(7, #links)
    local item = {
      kind = "message",
      data = {
        images = {
          { offset = links[1].offset, thumbnail = { graphic = "g-vid" }, video = "/work/project/clip.mp4" },
          { offset = links[2].offset, path = "/abs/saved.png", thumbnail = { graphic = "g-saved" } },
          { offset = links[3].offset, thumbnail = { graphic = "g-legacy" } },
          { offset = links[4].offset, thumbnail = { graphic = "g-esc" } },
          { offset = links[5].offset, thumbnail = { graphic = "g-ang1" } },
          { offset = links[6].offset, thumbnail = { graphic = "g-ang2" } },
          { offset = links[7].offset, thumbnail = { graphic = "g-ent" } },
          { offset = 1.5, thumbnail = { graphic = "g-frac" } },
        },
      },
    }
    local body = transcript.bodies.message(item, {
      session = 7,
      text = function() return text end,
    })
    t.eq(8, #body.images)
    naive.image.on_visible {}
    for _, key in ipairs { "g-vid", "g-saved", "g-legacy", "g-esc", "g-ang1", "g-ang2", "g-ent" } do
      naive.image.on_visible { [key] = { missing = true, animated = false } }
      t.eq(1, #pending)
      table.remove(pending, 1)()
    end
    naive.image.on_visible { ["g-frac"] = { missing = true, animated = false } }
    t.eq(0, #pending)
    t.eq({ { path = "/work/project/clip.mp4", key = nil } }, frames)
    t.eq("frame:/work/project/clip.mp4", decoded[1])
    t.eq({ path = "/abs/saved.png" }, decoded[2])
    t.eq({ path = "/work/project/media/legacy shot.jpg" }, decoded[3])
    t.eq({ path = "/work/project/foo(bar).png" }, decoded[4])
    t.eq({ path = "/work/project/foo(bar.png" }, decoded[5])
    t.eq({ path = "/work/project/foo)bar.png" }, decoded[6])
    t.eq({ path = "/work/project/a&b.png" }, decoded[7])

    video.frame = orig_frame
    naive.sessions.list = orig_sessions_list
    naive.image.cached = orig_cached
    naive.image.decode = orig_decode
    naive.defer = orig_defer
    naive.image.on_visible {}
  end)
end)

t.it("versions transcript projections by function until invalidation", function()
  local render = transcript.views.full
  local function wrapped(turn) return render(turn) end
  local full, custom = transcript.version(render)
  assert(not custom)
  local version, wrapped_custom = transcript.version(wrapped)
  assert(wrapped_custom and version ~= full)
  t.eq(version, transcript.version(wrapped))
  transcript.invalidate()
  assert(version ~= transcript.version(wrapped))
end)
