local title = require("naive.backends.title")
-- The host runs this job in a fresh, private directory outside the project.
---@param model string
---@param project string
---@param prompt string
---@return Naive.TitleJob
return function(model, project, prompt)
  return {
    command = {
      "codex", "exec", "--ephemeral", "--thread-source", "thread_title",
      "--ignore-user-config", "--skip-git-repo-check", "--sandbox", "read-only",
      "--disable", "plugins", "--disable", "hooks", "--disable", "shell_tool",
      "--disable", "multi_agent", "-c", 'web_search="disabled"',
      "-c", 'model_reasoning_effort="low"', "--model", model,
      "--output-schema", "schema.json", "--output-last-message", "result.json", "-",
    },
    files = { ["schema.json"] = title.schema },
    output = "result.json",
    stdin = title.input(project, prompt),
  }
end
