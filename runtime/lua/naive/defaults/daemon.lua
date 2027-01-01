if naive.role == "daemon" then
  naive.defer(1000, function()
    naive.workspace.daemon_ready:set(true)
  end, true)
end
