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
    if opts.replay then app:lua("require('naive.eval').interactive = false") end
    return app
  end
  return M
end
