-- Drive checkout through the first prompt. Simulate external processes and the agent.
local function eventually(app, expected)
  for _ = 1, 30 do
    app:wait(10)
    if app:screen():find(expected, 1, true) then
      return
    end
  end
  error(app:screen())
end

local function start(scenario)
  local app = naive.headless.new { width = 92, height = 24 }
  app:lua(("scenario = %q"):format(scenario))
  app:lua([=[
    local checkouts = require("naive.checkouts")
    local env = { TEST = "value" }
    checkouts.create = checkouts.worktrunk({ base = "main", env = env })
    checkouts.branch = function() return "naive/feature" end
    switches, lists, saves = {}, 0, 0
    local original = naive.system
    naive.system = function(argv, opts, cb)
      if cb or not opts or opts.cwd ~= "/work/project" then return original(argv, opts, cb) end
      naive.sleep(1)
      local stdout = ""
      if argv[2] == "rev-parse" then
        stdout = "\n/work/project\n/work/project/.git\n1234\n"
      elseif argv[2] == "switch" then
        assert(opts.env == env and not env.WORKTRUNK_PROJECT_CONFIG_PATH)
        switches[#switches+1] = table.concat(argv, " ")
        if #switches == 1 or scenario == "again" then
          local message = scenario == "other" and "branch exists" or "Cannot prompt for approval in non-interactive environment"
          opts.on_stderr({"✗ " .. message})
          return { code = 1, stderr = "" }
        end
      elseif argv[2] == "worktree" then
        if #switches > 1 or scenario == "kept" then
          stdout = "worktree /work/tree\nbranch refs/heads/naive/feature\n"
        end
      elseif argv[1] == "cat" then
        assert(argv[2] == "/work/project/.config/wt.toml")
        stdout = "project config"
      elseif argv[3] == "approvals" then
        assert(opts.env.TEST == "value")
        if lists > 0 then
          assert(opts.env.WORKTRUNK_PROJECT_CONFIG_PATH == "/dev/stdin" and opts.stdin == "project config")
        end
        if argv[4] == "list" then
          lists = lists + 1
          assert(argv[5] == "--format=json")
          local command = scenario == "change" and lists == 2 and "changed" or "echo **literal**"
          stdout = naive.json.encode({state="approval_required", commands={
            {phase="post-start", name="setup", template="mise run setup", approved=false},
            {phase="pre-merge", template=command, approved=scenario == "single"},
            {phase="post-merge", template="already approved", approved=true},
          }})
          if scenario == "invalid" then stdout = "invalid" end
        else
          assert(argv[4] == "add" and argv[5] == "--yes" and lists == 2)
          saves = saves + 1
          if scenario == "fail" then return {code=1} end
        end
      else
        error(table.concat(argv, " "))
      end
      return {code=0, stdout=stdout, stderr=""}
    end
    naive.sessions.create({ cwd="/work/project", prepare=true })
  ]=])
  app:type("Fix keyboard navigation")
  app:feed("<CR>")
  return app
end

local function click(app, label)
  local y = 0
  for row in app:screen():gmatch("([^\n]*)\n") do
    local x = row:find(label, 1, true)
    if x then
      app:click(utf8.len(row:sub(1, x - 1)) + 1, y)
      return
    end
    y = y + 1
  end
  error(app:screen())
end

local function dialog(scenario)
  local app = start(scenario)
  eventually(app, "Review →")
  local card = app:screen()
  assert(card:find("Needs you") and card:find("Space r") and not card:find("Approve and remember"), card)
  assert(app:inspect().mode == "Insert")
  app:feed("<Esc><leader>r")
  eventually(app, "Trust 2 project commands?")
  local screen = app:screen()
  for _, text in ipairs { "/work/project", "mise run setup", "pre-merge", "echo **literal**", "› Cancel" } do
    assert(screen:find(text, 1, true), screen)
  end
  assert(not screen:find("already approved"))
  app:lua([[assert(naive.sessions.turns(1)[1].status == "queued" and #switches == 1 and saves == 0)]])
  return app
end

for _, scenario in ipairs { "approve", "skip" } do
  local app = dialog(scenario)
  app:feed(scenario == "approve" and "jj<CR>" or "<Down><CR>")
  eventually(app, "/work/tree")
  app:lua([[
    local command = "wt switch --create naive/feature --no-cd --base main"
    assert(#switches == 2 and switches[1] == command)
    if scenario == "approve" then
      assert(switches[2] == command and lists == 2 and saves == 1)
    else
      assert(switches[2] == command .. " --no-hooks" and lists == 1 and saves == 0)
    end
    local turns = naive.sessions.turns(1)
    assert(#turns == 1 and turns[1].status == "working" and turns[1].prompt == "Fix keyboard navigation")
  ]])
end

for scenario, reason in pairs {
  cancel = "Worktree creation canceled",
  change = "Worktrunk commands changed",
  fail = "Could not save approvals",
  again = "Cannot prompt for approval",
} do
  local app = dialog(scenario)
  app:feed(scenario == "cancel" and "<CR>" or "k<CR>")
  eventually(app, "Could not prepare this session")
  eventually(app, reason)
  app:lua([[
    assert(naive.sessions.draft(1) == "Fix keyboard navigation")
    assert(#switches == (scenario == "again" and 2 or 1))
    assert(saves == ((scenario == "fail" or scenario == "again") and 1 or 0))
  ]])
end

for scenario, reason in pairs {
  kept = "kept /work/tree",
  other = "branch exists",
  invalid = "wt config approvals add",
} do
  local app = start(scenario)
  eventually(app, "Could not prepare this session")
  eventually(app, reason)
  app:lua([[assert(#switches == 1 and saves == 0 and lists == (scenario == "invalid" and 1 or 0))]])
end

-- Never accept unseen commands in a small terminal.
local narrow = dialog("narrow")
narrow:resize(40, 12)
narrow:feed("jj<CR>")
assert(narrow:screen():find("Scroll to review", 1, true), narrow:screen())
narrow:lua([[assert(saves == 0 and #switches == 1)]])
narrow:feed("<C-f>")
assert(narrow:screen():find("echo **literal**", 1, true), narrow:screen())
narrow:feed("<CR>")
eventually(narrow, "/work/tree")
narrow:lua([[assert(saves == 1 and #switches == 2)]])

-- A short command can be answered directly while the next draft stays editable.
for _, label in ipairs { "Approve and remember", "Skip hooks", "Cancel" } do
  local app = start("single")
  eventually(app, "Approve and remember")
  local card = app:screen()
  assert(card:find("mise run setup") and not card:find("Review →"), card)
  assert(app:inspect().mode == "Insert")
  app:type("Second draft")
  click(app, label)
  if label == "Cancel" then
    eventually(app, "Worktree creation canceled")
    app:lua([[assert(naive.sessions.draft(1) == "Fix keyboard navigation\n\nSecond draft" and saves == 0)]])
  else
    eventually(app, "/work/tree")
    app:lua([[assert(naive.sessions.draft(1) == "Second draft")]])
    assert(app:lua("=saves") == (label == "Skip hooks" and "0" or "1"))
  end
end

-- Waiting for permission in the background never takes over another conversation.
local background = start("background")
background:lua([[naive.sessions.create({cwd = "/work/other"})]])
background:type("Unrelated draft")
eventually(background, "! 1")
assert(not background:screen():find("Review →") and background:inspect().session == 2, background:screen())
background:lua("naive.sessions.focus(1)")
eventually(background, "Review →")
click(background, "Review →")
assert(background:screen():find("Trust 2 project commands?"), background:screen())
background:feed("<Esc>")
assert(background:screen():find("Review →") and not background:screen():find("Worktrunk · Approval"))
background:lua([[assert(#switches == 1 and saves == 0 and naive.sessions.draft(2) == "Unrelated draft")]])
background:feed("<Esc>:here<CR>")
background:wait(20)
assert(not background:screen():find("Review →"), background:screen())
background:lua([[assert(#switches == 1 and saves == 0 and naive.sessions.turns(1)[1].status == "working")]])
