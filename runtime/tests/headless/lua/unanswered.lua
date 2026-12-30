local preview = require("naive.preview.backend")

return {
  capabilities = preview.capabilities,
  connect = function(rpc)
    local connection = preview.connect(rpc)
    connection.respond = function() end
    return connection
  end,
}
