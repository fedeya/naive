-- A process-free provider. The controller sends notifications to the same
-- RPC dispatcher used by other adapters. Each client has its own runs.
return {
  capabilities = { history = true, interrupt = true, respond = true },
  connect = function(rpc)
    local runs, requests = {}, 0
    local function current(params)
      return assert(runs[params.session], "No active simulated turn")
    end
    local agents = {}
    rpc:on("agent", function(params)
      local id = "child-" .. params.session .. "-" .. params.text
      agents[id] = params.text
      current(params):item({
        id = id, kind = "agent", title = "Agent   " .. params.text, status = "running",
        data = { agent = { provider = "codex", id = id, title = params.text, spawn = true } },
      })
    end)
    -- A Naive session that the agent started with a tool.
    rpc:on("task", function(params)
      current(params):item({
        id = "task-" .. params.id, kind = "agent", title = "Agent   " .. params.text, status = "completed",
        data = { agent = { session = params.id, title = params.text, spawn = true } },
      })
    end)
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
      history = function(id, done, _, _, _, follow)
        local prompt = agents[id]
        if not prompt then return done(nil, "Unknown preview thread") end
        if not follow then return done({}) end
        done({}, nil, nil, function(run)
          runs[run.session + 1] = run
          run:final("intro", "I’ll check the implementation and the tests.")
        end, prompt)
      end,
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
