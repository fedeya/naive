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
  if not host then return end
  if hosts[host] then
    if host ~= "raw.githubusercontent.com" then return host .. path end
    return url
  end
  if host == "github.com" and (path:match("^/user%-attachments/assets/[%w%-]+$")
      or path:match("^/[%w_.-]+/[%w_.-]+/assets/%d+/[%w%-]+$")) then
    return host .. path, true
  end
end

local function fetch(url, method, done)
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

  local request = ui.loader(function(key, spec)
    if closed or cache[key] or running >= 2 or count >= 16 then return end
    local entry = {}
    cache[key], running, count = entry, running + 1, count + 1
    download(spec.url, spec.resolve, entry)
  end, 2)

  function gallery.load(item)
    for _, url in ipairs(item.line.images) do
      if closed or running >= 2 or count >= 16 then return end
      local key, resolve = source(url)
      if key and not cache[key] then
        request(key, { url = url, resolve = resolve })
      end
    end
  end

  function gallery.close()
    closed = true
    for _, entry in pairs(cache) do
      if entry.request then entry.request:cancel() end
    end
  end

  function gallery.insert(items)
    local has_rendered = false
    for _, item in ipairs(items) do
      if item.rendered_image then
        has_rendered = true
        break
      end
    end
    if count == 0 and not has_rendered then return items end
    local rows, images, positions = {}, {}, {}

    local function register(key, image)
      if not image then return end
      local index = key and positions[key]
      if not index then
        images[#images + 1] = image
        index = #images
        if key then positions[key] = index end
      end
      return image, function() viewer.show(images, index) end
    end

    local function preview(url)
      local key = source(url)
      return register(key, cache[key] and cache[key].image)
    end

    local function append(item, id, image, open, alt)
      local indent = 1 + naive.str.width(item.line.indent or "")
      local media = { width_px = image.width, height_px = image.height, column = indent, max_rows = M.height, alt = alt or "Image" }
      local sizes = {}
      local function fit(width, cell, frame)
        local target = frame or image
        local w, h = cell and cell.width, cell and cell.height
        local column = math.max(0, math.min(indent, width - 1))
        local room = math.max(1, width - column)
        for _, size in ipairs(sizes) do
          if size.target == target and size.room == room and size.w == w and size.h == h then
            return size.lines, column
          end
        end
        local lines = ui.image_rows(target, room, media.max_rows, cell)
        table.insert(sizes, 1, { target = target, room = room, w = w, h = h, lines = lines })
        sizes[65] = nil
        return lines, column
      end
      rows[#rows + 1] = {
        id = id,
        line = {}, thread = item.thread, parent = item.parent, full = item.full, file = item.file, hunk = item.hunk,
        code_block = item.code_block, open_image = open, image = image, fit = fit, media = media,
      }
    end

    for _, item in ipairs(items) do
      if item.rendered_image then
        local spec = item.rendered_image
        local image, open = register(spec.image.graphic, spec.image)
        if image then append(item, item.id, image, open, spec.alt) end
      else
        rows[#rows + 1] = item
        for n, url in ipairs(item.line.images or {}) do
          local image, open = preview(url)
          if image then
            if not item.open_image then item.open_image, item.image = open, image end
            local alt = item.line.image_alts and item.line.image_alts[n] or "Image"
            append(item, "image:" .. item.id .. ":" .. n, image, open, alt)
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
