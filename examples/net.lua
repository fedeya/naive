-- Run with: naive --config examples/net.lua
-- Then, from any terminal: echo "Build finished" | nc -U /tmp/naive-notes.sock
naive.defer(0, function()
  naive.net.listen({ path = "/tmp/naive-notes.sock" }, {
    on_connection = function(socket)
      local rest = ""
      return {
        on_data = function(data)
          rest = rest .. data
          for line in rest:gmatch("([^\n]*)\n") do naive.notify(line) end
          rest = rest:match("[^\n]*$")
        end,
        on_end = function()
          socket:write("ok\n")
          socket:close()
        end,
      }
    end,
    on_close = function(reason) if reason then naive.notify(reason) end end,
  })
end)
