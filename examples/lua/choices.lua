-- A local backend that waits for a decision before formatting the prompt.
return {
  capabilities = { respond = true, interrupt = true },
  connect = function()
    local prompts = {}
    return {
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
      respond = function(run, id, action)
        local text = prompts[run]
        prompts[run] = nil
        run:resolved(id)
        run:final("reply", action == "upper" and text:upper() or text:lower())
        run:finish("completed")
      end,
      interrupt = function(run)
        prompts[run] = nil
        run:finish("interrupted")
      end,
    }
  end,
}
