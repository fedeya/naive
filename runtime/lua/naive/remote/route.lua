return function(value, source)
  local message = source .. " must supply a TCP address or command"
  assert(type(value) == "table", message)
  local tcp, command = value.tcp, value.command
  if tcp ~= nil then
    assert(type(tcp) == "string" and utf8.len(tcp), message)
    tcp = tcp:match("^%s*(%S.-)%s*$")
  end
  if command ~= nil then
    assert(type(command) == "table", message)
    command = { table.unpack(command) }
    for _, arg in ipairs(command) do
      assert(type(arg) == "string" and utf8.len(arg), message)
    end
    if #command == 0 then
      command = nil
    else
      assert(command[1]:find("%S"), message)
    end
  end
  assert(tcp or command, message)
  local route = { tcp = tcp, command = command }
  if value.env then
    route.env = {}
    for k, v in pairs(value.env) do
      assert(
        type(k) == "string" and type(v) == "string" and utf8.len(k) and utf8.len(v),
        "expected a UTF-8 environment"
      )
      route.env[k] = v
    end
  end
  return route
end
