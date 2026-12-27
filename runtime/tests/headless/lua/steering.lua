local history = require("history")
return {
  capabilities = { steer = true },
  connect = function(rpc)
    local api = history.connect(rpc)
    local settle
    rpc:on("settle", function()
      settle()
    end)
    function api.steer(_, _, done)
      settle = done
    end
    return api
  end,
}
