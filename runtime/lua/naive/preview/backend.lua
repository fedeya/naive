-- A process-free provider. The controller sends notifications to the same
-- RPC dispatcher used by other adapters. Each client has its own runs.
return {
  capabilities = { interrupt = true, respond = true },
  connect = function(rpc)
    local runs, requests = {}, 0
    local function current(params)
      return assert(runs[params.session], "No active simulated turn")
    end
    rpc:on("image", function(params)
      current(params):item({
        id = "image", kind = "tool", title = "View    " .. params.name, status = "completed",
        text = params.name, data = { thumbnail = naive.thumbnail { base64 = params.base64 } },
      })
    end)
    rpc:on("reply", function(params)
      local run = current(params)
      run:final("answer", params.text)
      run:finish("completed")
      runs[params.session] = nil
    end)
    rpc:on("error", function(params)
      current(params):finish("failed", params.text)
      runs[params.session] = nil
    end)
    rpc:on("request", function(params)
      current(params):request(params.request)
    end)
    rpc:on("approval", function(params)
      requests = requests + 1
      current(params):request({
        id = "approval-" .. requests, kind = "approval", title = params.text,
        actions = { { id = "approve", label = "Approve" }, { id = "decline", label = "Decline" } },
      })
    end)
    return {
      submit = function(run, _, _, native_id)
        local session = run.session + 1
        runs[session] = run
        run:started(native_id or ("preview-" .. session))
      end,
      respond = function(run, id) run:resolved(id) end,
      interrupt = function(run)
        run:finish("interrupted")
        runs[run.session + 1] = nil
      end,
    }
  end,
}
