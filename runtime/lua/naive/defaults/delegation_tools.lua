local delegation = require("naive.delegation")
local prompts = require("naive.scheduled_prompts")
local pull_request = require("naive.waits.pull_request")
local turns = require("naive.waits.session")
local activity = require("naive.waits.activity")
local moves = require("naive.moves")

local function text(description) return { type = "string", description = description } end
local task_id = text("The session_id returned by delegate_task.")

local lua_types = { string = "string", integer = "number", array = "table", object = "table", boolean = "boolean" }

local function register(name, description, properties, required, run, instructions, annotations)
  naive.tools.register(name, {
    description = description, instructions = instructions, annotations = annotations,
    input_schema = {
      type = "object", properties = properties, required = required, additionalProperties = false,
    },
    run = function(ctx, args)
      for key, value in pairs(args) do
        local field = assert(properties[key], "Unknown argument: " .. key)
        assert(type(value) == lua_types[field.type]
          and (field.type ~= "string" or value:find("%S"))
          and (field.type ~= "integer" or math.type(value) == "integer"), "Invalid " .. key)
      end
      for _, key in ipairs(required or {}) do assert(args[key], "Expected " .. key) end
      return run(ctx, args)
    end,
  })
end

local function target(prompt, description)
  return {
    [prompt] = text(description),
    agent = text("Agent ID from list_agents. Defaults to yours."),
    model = text("Model ID from list_agents. Defaults to yours for the same agent, or to the user's choice for another."),
    options = {
      type = "object", additionalProperties = { type = "string" },
      description = "Other option IDs and choices from list_agents, e.g. reasoning. Permissions cannot exceed yours.",
    },
    isolation = {
      type = "string", enum = { "none", "worktree" },
      description = "worktree gives it a new Git branch and directory at your last commit, without your uncommitted changes. Defaults to your directory.",
    },
    title = text("Short name shown to the user."),
  }
end

register("list_agents", "List the agents, models and options available to delegate_task and create_session.", {
  agent = text("Only this agent, e.g. codex, claude or opencode."),
  model = text("Show the options for this model. Requires agent."),
  search = text("Filter models by ID or name."),
}, nil, delegation.agents, nil, {
  title = "List agents", read_only = true, destructive = false, idempotent = true, open_world = false,
})

register("delegate_task", "Start a task in the background with any agent and model. Returns at once. Naive sends you the result in a new message.",
  target("task", "Complete instructions. The task does not see this conversation."), { "task" }, delegation.delegate,
  [[Use delegate_task to run a task with another agent or model, specific options, isolation="worktree", or in the background. Use your native subagent tool only for same-agent, same-settings work in this directory, and start async delegate_task calls before any blocking native subagent. Call list_agents first to choose a model; if a requested agent or model is unavailable, say so instead of switching or falling back silently. For @[label](model:agent:id), use the specified agent and model ID when delegating. Tasks share your working directory; when two could edit the same files, pass isolation="worktree" instead of creating worktrees in the shell, give reviewers a reachable commit or patch, and ask editing tasks to commit so you can review and merge. If you are a delegated task yourself, do the work yourself and do not delegate subagents unless your task explicitly asks for them. After delegating, finish other work or end your turn. Naive wakes you with each result; do not poll with sleep, Monitor or ScheduleWakeup. Call wait_task only if you need a result to continue this turn.]],
  { title = "Delegate task", read_only = false, destructive = true, idempotent = false, open_world = true })

register("wait_task", "Wait for your running tasks and return the first results. Use it only when you cannot continue without them.", {
  session_ids = { type = "array", items = { type = "string" }, description = "Tasks to wait for. Defaults to all." },
  seconds = { type = "integer", minimum = 0, maximum = 45, description = "Defaults to 20." },
}, nil, delegation.wait, nil, {
  title = "Wait for tasks", read_only = true, destructive = false, idempotent = true, open_world = false,
})

register("stop_task", "Stop a running task. It sends no result, but read_session still shows its progress.", {
  session_id = task_id,
}, { "session_id" }, delegation.stop, nil, {
  title = "Stop task", read_only = false, destructive = true, idempotent = true, open_world = false,
})

register("interrupt_session", "Interrupt another running session within your permissions. For a delegated task you started, use stop_task instead.", {
  session_id = text("From create_session, list_sessions or an @ mention."),
}, { "session_id" }, delegation.interrupt, nil, {
  title = "Interrupt session", read_only = false, destructive = true, idempotent = true, open_world = false,
})

register("settle_session", "Settle or reopen a Naive session. Omit session_id for this session, which settles when your turn ends (cancelled if the turn fails or a follow-up runs).", {
  session_id = text("From list_sessions or an @ mention. Omit for this session."),
  settled = { type = "boolean", description = "True (default) to settle, false to reopen." },
}, nil, delegation.settle, nil, {
  title = "Settle session", read_only = false, destructive = false, idempotent = true, open_world = false,
})

register("send_message", "Send a message by session UUID to another session in any project. A running turn receives it at once if its agent allows it. An idle session starts a new turn. Your tasks report their new result to you. Other sessions do not.", {
  session_id = text("From delegate_task, create_session, list_sessions or an @ mention."),
  message = text("The message. Other sessions are told that it comes from an agent."),
}, { "session_id", "message" }, delegation.send, nil, {
  title = "Send message to session", read_only = false, destructive = true, idempotent = false, open_world = true,
})

register("create_session", "Start an independent session for the user, outside this conversation. It does not report to you. Use it only when the user asks for separate sessions, and delegate_task otherwise.",
  target("prompt", "The first prompt. The session does not see this conversation."), { "prompt" }, delegation.create, nil, {
    title = "Create session", read_only = false, destructive = true, idempotent = false, open_world = true,
  })

register("move_to_worktree", "Move this session to a new Git branch and worktree at its last commit. Uncommitted changes and commands in the background stay behind, so commit first what you need. Call it last and end your turn. Naive then sends you a message to continue there.",
  {}, nil, moves.request,
  [[When the user wants your work isolated in a worktree, call move_to_worktree instead of creating one yourself, so that Naive follows you there. Use delegate_task with isolation="worktree" for a task that another agent runs.]],
  { title = "Move session to worktree", read_only = false, destructive = true, idempotent = false, open_world = false })

register("move_to_project", "Move this session to another project directory, updating both its working directory and its project in Naive. Commands in the background do not move. Call it last and end your turn. Naive then sends you a message to continue there.",
  {
    path = text("Absolute path to the target project directory (or ~/...). Use list_projects to find a project path by name."),
  }, { "path" }, moves.project,
  [[When the user wants this session moved to a project (for example from a "No project" session to a repository), call list_projects if you need the path, then call move_to_project and end your turn so Naive updates both the working directory and the project.]],
  { title = "Move session to project", read_only = false, destructive = true, idempotent = false, open_world = false })

local function schedule(ctx, args)
  local count = 0
  for _, name in ipairs({ "every_minutes", "time", "run_at", "pull_request", "session_id" }) do
    if args[name] then count = count + 1 end
  end
  assert(count == 1, "Choose one of every_minutes, time, run_at, pull_request or session_id")
  assert(not args.days or args.time, "Days require a time")
  local wait, note
  if args.pull_request then
    wait = pull_request.wait(args.pull_request)
  elseif args.session_id then
    wait, note = turns.wait(args.session_id, ctx.session)
  end
  local reply = prompts.add(ctx, args, wait)
  reply.note = note
  return reply
end

register("schedule_prompt", "Send a prompt to this session later, repeatedly, or once a pull request merges or another session finishes a turn. Returns at once. Pass exactly one of every_minutes, time, run_at, pull_request or session_id.", {
  prompt = text("What to do on each run."),
  every_minutes = { type = "integer", minimum = 1, description = "Interval in minutes." },
  time = text("Local time as HH:MM, every day or on the given days."),
  days = { type = "array", items = { type = "integer", minimum = 1, maximum = 7 }, description = "1 is Monday and 7 is Sunday. Requires time." },
  run_at = text("Run once at a local time, as YYYY-MM-DD HH:MM."),
  pull_request = text("Run once when this pull request merges or closes. Full https://github.com/owner/repo/pull/number URL."),
  session_id = text("Run once when this session finishes a turn. From list_sessions or an @ mention."),
}, { "prompt" }, schedule,
  [[Use schedule_prompt with every_minutes, time or run_at only when the user asks. When the work cannot continue until a pull request merges or another session finishes, pass pull_request or session_id with what to do next, then end your turn. Naive wakes you with that prompt. Do not poll, sleep, or use gh --watch, Monitor or ScheduleWakeup.]],
  { title = "Schedule prompt", read_only = false, destructive = false, idempotent = false, open_world = false })

register("watch_pull_request", "Watch an open pull request for this session, and link it. Naive wakes you when its checks fail or pass, somebody comments or reviews, or it conflicts with its base. The watch stays on until the pull request merges or closes. Stop it with unwatch_pull_request.", {
  url = text("Full https://github.com/owner/repo/pull/number URL."),
}, { "url" }, activity.watch,
  [[When the user wants a pull request seen through, such as until its checks pass or its review is answered, push your changes first, then call watch_pull_request and end your turn. Do not poll, sleep, or use gh --watch, Monitor or ScheduleWakeup. Call it once per pull request, not on each wake. Before handing control back to the user, call unwatch_pull_request if you no longer need wakes.]],
  { title = "Watch pull request", read_only = false, destructive = false, idempotent = true, open_world = false })

register("unwatch_pull_request", "Stop watching a pull request for this session. The pull request stays linked.", {
  url = text("Full https://github.com/owner/repo/pull/number URL."),
}, { "url" }, activity.unwatch, nil, {
  title = "Stop watching pull request", read_only = false, destructive = false, idempotent = true, open_world = false,
})

register("list_schedules", "List this session's schedules and the current local time.", {}, nil, prompts.show, nil, {
  title = "List schedules", read_only = true, destructive = false, idempotent = true, open_world = false,
})

register("cancel_schedule", "Cancel a schedule of this session.", {
  schedule_id = text("From schedule_prompt or list_schedules."),
}, { "schedule_id" }, prompts.cancel, nil, {
  title = "Cancel schedule", read_only = false, destructive = true, idempotent = true, open_world = false,
})
