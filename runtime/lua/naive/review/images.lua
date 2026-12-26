-- Only load GitHub assets. A comment can name any URL, including a local
-- service. Validate each redirect separately and never forward credentials.
local ui = require("naive.ui")
local viewer = require("naive.images")
local M = { height = 10 }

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

local function fetch(url, method, done)
  -- Naive must see each redirect before anything follows it.
  return naive.net.request(url, { method = method, redirect = false, timeout = 15000 }, done)
end

M.source = source

function M.new(changed)
  local cache, running, count, closed = {}, 0, 0, false
  local gallery = {}

  local function download(url, resolve, entry)
    if closed then return end
    local function finish(result)
      entry.request = nil
      if closed then return end
      if result.status == 200 and not result.error then entry.image = naive.image.decode(result.body) end
      running = running - 1
      if closed then return end
      changed(entry.image and source(url))
    end
    if not resolve then
      entry.request = fetch(url, "GET", finish)
      return
    end
    entry.request = fetch(url, "HEAD", function(result)
      if closed then return end
      local target = result.headers.location or url
      if result.error or result.status >= 400 or not source(target) then return finish({}) end
      entry.request = fetch(target, "GET", finish)
    end)
  end

  -- Called only by the document renderer for visible rows. Finish the frame before
  -- starting any requests and leave the original label on failure.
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
      if entry.request then entry.request:cancel() end
    end
  end

  -- Keep original item IDs stable as downloads complete. Each strip shares
  -- the navigation and thread actions of the caption above it.
  function gallery.insert(items)
    if count == 0 then return items end
    local rows, images, positions = {}, {}, {}

    local function preview(url)
      local key = source(url)
      local image = cache[key] and cache[key].image
      if not image then return end
      local index = positions[key]
      if not index then
        images[#images + 1] = image
        index = #images
        positions[key] = index
      end
      return image, function() viewer.show(images, index) end
    end

    -- One stable placeholder per image. Fit strips to each reader and keep
    -- a bounded cache so alternating widths do not resample every frame.
    local function append(item, n, image, open)
      local indent = 1 + naive.str.width(item.line.indent or "")
      local sizes = {}
      local function fit(width, cell)
        local w, h = cell and cell.width, cell and cell.height
        local column = math.max(0, math.min(indent, width - 1))
        local room = math.max(1, width - column)
        for _, size in ipairs(sizes) do
          if size.room == room and size.w == w and size.h == h then return size.lines, column end
        end
        local lines = ui.image_rows(image, room, M.height, cell)
        table.insert(sizes, 1, { room = room, w = w, h = h, lines = lines })
        sizes[5] = nil
        return lines, column
      end
      rows[#rows + 1] = {
        id = "image:" .. item.id .. ":" .. n,
        line = {}, thread = item.thread, parent = item.parent, report = item.report, file = item.file, hunk = item.hunk,
        open_image = open, image = image, fit = fit,
      }
    end

    for _, item in ipairs(items) do
      rows[#rows + 1] = item
      for n, url in ipairs(item.line.images or {}) do
        local image, open = preview(url)
        if image then
          if not item.open_image then item.open_image, item.image = open, image end
          append(item, n, image, open)
        end
      end
    end
    table.move(rows, 1, #rows, 1, items)
    return items
  end

  return gallery
end

return M
