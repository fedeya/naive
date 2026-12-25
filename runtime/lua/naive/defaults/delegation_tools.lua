local delegation = require("naive.delegation")

local function text(description) return { type = "string", description = description } end
local session_id = text("The session_id returned by delegate_task.")

local function register(name, description, properties, required, run, instructions)
  naive.tools.register(name, {
    description = description, instructions = instructions,
    input_schema = {
      type = "object", properties = properties, required = required, additionalProperties = false,
    },
    run = function(ctx, args)
      for key, value in pairs(args) do
        local field = assert(properties[key], "Unknown argument: " .. key)
        if field.type == "string" then
          assert(type(value) == "string" and value:find("%S"), "Invalid " .. key)
        else
          assert(type(value) == "table", "Invalid " .. key)
        end
      end
      for _, key in ipairs(required or {}) do assert(args[key], "Expected " .. key) end
      return run(ctx, args)
    end,
  })
end

register("list_agents", "List the agents, models and options available to delegate_task.", {
  agent = text("Only this agent, e.g. codex, claude or opencode."),
  model = text("Show the options for this model. Requires agent."),
  search = text("Filter models by ID or name."),
}, nil, delegation.agents)

register("delegate_task", "Start a task in the background with any agent and model. Returns at once. Naive sends you the result in a new message.", {
  task = text("Complete instructions. The task does not see this conversation."),
  agent = text("Agent ID from list_agents. Defaults to yours."),
  model = text("Model ID from list_agents. Defaults to yours for the same agent, or to the user's choice for another."),
  options = {
    type = "object", additionalProperties = { type = "string" },
    description = "Other option IDs and choices from list_agents, e.g. reasoning. Permissions cannot exceed yours.",
  },
  title = text("Short name shown to the user."),
}, { "task" }, delegation.delegate,
function(ctx)
  if ctx.links["naive:report"] and delegation.max_depth < 2 then return end
  return [[Use delegate_task to run a task with another agent or model, or several in parallel. Call list_agents first to choose a model. Tasks share your working directory, so never let two edit the same files. After delegating, finish other work or end your turn. Naive wakes you with each result.]]
end)

register("continue_task", "Send another message to a task that has finished. Naive sends you its new result.", {
  session_id = session_id, message = text("Follow-up instructions."),
}, { "session_id", "message" }, delegation.continue)

register("stop_task", "Stop a running task. It sends no result, but read_session still shows its progress.", {
  session_id = session_id,
}, { "session_id" }, delegation.stop)
