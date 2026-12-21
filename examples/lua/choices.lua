-- A local backend that waits for a decision before formatting the prompt.
---@type Naive.Backend
local backend = {
  capabilities = { respond = true, interrupt = true },
  ---@return Naive.Handlers
  connect = function()
    ---@type table<Naive.Run, string>
    local prompts = {}
    return {
      ---@param run Naive.Run
      ---@param text string
      ---@param _ string
      ---@param native_id? string
      submit = function(run, text, _, native_id)
        prompts[run] = text
        run:started(native_id or ("choices-" .. run.session))
        run:request({
          id = "format",
          kind = "choice",
          title = "Format the prompt",
          description = "Choose the case for the reply",
          actions = {
            { id = "upper", label = "Uppercase" },
            { id = "lower", label = "Lowercase" },
          },
        })
      end,
      ---@param run Naive.Run
      ---@param id string
      ---@param action string
      respond = function(run, id, action)
        local text = prompts[run]
        prompts[run] = nil
        run:resolved(id)
        run:final("reply", action == "upper" and text:upper() or text:lower())
        run:finish("completed")
      end,
      ---@param run Naive.Run
      interrupt = function(run)
        prompts[run] = nil
        run:finish("interrupted")
      end,
    }
  end,
}
return backend
