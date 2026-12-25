-- Only load GitHub assets. A comment can name any URL, including a local
-- service. Validate each redirect separately and never forward credentials.
local ui = require("naive.ui")
local viewer = require("naive.images")
local M = {}

local hosts = {
  ["user-images.githubusercontent.com"] = true,
  ["private-user-images.githubusercontent.com"] = true,
  ["user-attachments.githubusercontent.com"] = true,
  ["raw.githubusercontent.com"] = true,
}

local function source(url)
  if #url > 8192 or url:find('[%c%s"\\]') then return end
  local host, path = url:match("^https://([%w.-]+)(/[^?#]+)")
  if not host or path:lower():match("%.svg$") then return end
  if hosts[host] then
    -- Signed attachment URLs can change with each poll.
    if host ~= "raw.githubusercontent.com" then return host .. path end
    return url
  end
  if host == "github.com" and (path:match("^/user%-attachments/assets/[%w%-]+$")
      or path:match("^/[%w_.-]+/[%w_.-]+/assets/%d+/[%w%-]+$")) then
    return host .. path, true
  end
end

local function fetch(url, resolve, done)
  -- Signed URLs stay out of the process list. Disable curlrc, URL globbing
  -- and automatic redirects even for the initial GitHub request.
  local args = { "curl", "--disable", "--silent", "--fail", "--globoff", "--proto", "=https",
    "--max-filesize", "16777216", "--config", "-" }
  if resolve then
    for _, arg in ipairs({ "--head", "--output", "/dev/null", "--write-out", "%{redirect_url}" }) do
      args[#args + 1] = arg
    end
  end
  return naive.system(args, {
    cwd = "/", stdin = 'url = "' .. url .. '"\n', timeout = 15000, binary = not resolve,
  }, done)
end

function M.new(changed)
  local cache, running, count, closed = {}, 0, 0, false
  local gallery = {}

  local function download(url, resolve, entry)
    if closed then return end
    local function finish(result)
      entry.process = nil
      if closed then return end
      if result.code == 0 and not result.error then entry.image = naive.image.decode(result.stdout) end
      running = running - 1
      if closed then return end
      changed()
    end
    if not resolve then
      entry.process = fetch(url, false, finish)
      return
    end
    entry.process = fetch(url, true, function(result)
      if closed then return end
      local target = result.stdout ~= "" and result.stdout or url
      if result.error or result.code ~= 0 or not source(target) then return finish({ code = 1 }) end
      entry.process = fetch(target, false, finish)
    end)
  end

  -- Called only by ui.list for visible rows. Finish the frame before
  -- starting any processes and leave the original label on failure.
  function gallery.load(item)
    for _, url in ipairs(item.line.images) do
      if closed or running >= 2 or count >= 16 then return end
      local key, resolve = source(url)
      if key and not cache[key] then
        local entry = {}
        cache[key], running, count = entry, running + 1, count + 1
        naive.defer(0, function() download(url, resolve, entry) end)
      end
    end
  end

  function gallery.close()
    closed = true
    for _, entry in pairs(cache) do
      if entry.process then entry.process:kill() end
    end
  end

  -- Keep the original item IDs stable when previews arrive or resize.
  -- Pixel rows share their source's navigation and thread actions.
  function gallery.insert(items, cells)
    if count == 0 then return items end
    local rows, images, seen = {}, {}, {}
    for _, item in ipairs(items) do
      rows[#rows + 1] = item
      for n, url in ipairs(item.line.images or {}) do
        local key = source(url)
        local image = cache[key] and cache[key].image
        if image and not seen[key] then
          seen[key] = true
          images[#images + 1] = image
          local index = #images
          local function open() viewer.show(images, index) end
          item.open_image = item.open_image or open
          local prefix = " " .. (item.line.indent or "")
          local width = math.max(1, cells + 1 - naive.str.width(prefix))
          for i, line in ipairs(ui.image_rows(image, width, 10)) do
            line[1] = ui.span(prefix, "muted")
            rows[#rows + 1] = {
              id = "image:" .. item.id .. ":" .. n .. ":" .. i,
              line = line, thread = item.thread, parent = item.parent, file = item.file, hunk = item.hunk,
              open_image = open,
            }
          end
        end
      end
    end
    table.move(rows, 1, #rows, 1, items)
    return items
  end

  return gallery
end

return M
