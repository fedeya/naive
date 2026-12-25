-- Only a headless controller can create clients. UI plugins run inside the
-- client and cannot recursively construct another workspace.
return function(create)
  local M = {}
  function M.new(opts)
    opts = opts or {}
    local app = create({
      width = opts.width or 100, height = opts.height or 30,
      cwd = opts.cwd or "/work", projects = opts.projects or {},
      backend = opts.backend or "naive.preview.backend",
      cell = opts.cell,
    })
    -- Replayed input (including fixtures and MCP keys) is data, never code.
    if opts.replay then app:lua("require('naive.eval').interactive = false") end
    return app
  end
  return M
end
