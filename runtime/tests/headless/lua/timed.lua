return {
  connect = function(rpc)
    local run
    rpc:on("complete", function(params)
      run:item {
        id = "test",
        kind = "command",
        status = "completed",
        title = "Run tests",
        data = { command = "make test", duration_ms = 500 },
      }
      run:final("answer", "Tests passed")
      run:finish("completed", nil, params.duration_ms)
    end)
    return {
      submit = function(current)
        run = current
        run:started("thread")
      end,
    }
  end,
}
