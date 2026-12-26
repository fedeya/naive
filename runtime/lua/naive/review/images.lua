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

-- Reserve the same space for each comparison before any downloads start.
function M.column_width(info)
  for _, url in ipairs(info.images) do
    if source(url) then return 20 end
  end
end

local function fetch(url, method, done)
  -- Naive must see each redirect before anything follows it.
  return naive.net.request(url, { method = method, redirect = false, timeout = 15000 }, done)
end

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
      changed()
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

  -- Called only by ui.list for visible rows. Finish the frame before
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
  function gallery.insert(items, cells)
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

    local function append(item, suffix, line, open)
      rows[#rows + 1] = {
        id = "image:" .. item.id .. ":" .. suffix,
        line = line, thread = item.thread, parent = item.parent, file = item.file, hunk = item.hunk,
        open_image = open,
      }
    end

    local function comparison(first, last, columns)
      local item = items[last]
      local prefix = " " .. (item.line.indent or "")
      local start = naive.str.width(prefix)
      local frame = prefix .. string.rep(" ", columns[1].column - 2) .. "│"
      local strips, captions = {}, {}
      for _, cell in ipairs(columns) do
        frame = frame .. string.rep(" ", cell.width + 2) .. "│"
        local offset = start + cell.column
        local height = 0
        for _, url in ipairs(cell.images) do
          local image, open = preview(url)
          if image then
            local target = { left = offset, right = offset + cell.width, open = open }
            captions[#captions + 1] = target
            for _, line in ipairs(ui.image_rows(image, cell.width, 10)) do
              height = height + 1
              local strip = strips[height] or { graphics = {}, targets = {} }
              strips[height] = strip
              table.insert(strip.graphics, {
                column = offset + (cell.width - line.width) // 2, pixels = line.pixels,
              })
              table.insert(strip.targets, target)
            end
          end
        end
      end
      if #strips == 0 then return end
      -- Enter reopens the chosen cell after leaving the viewer.
      local selected
      local function activate(targets)
        return function(column)
          for _, target in ipairs(targets) do
            if column and column >= target.left and column < target.right then
              selected = target
              return target.open()
            end
            if not column and target == selected then return target.open() end
          end
          if not column then return targets[1].open() end
        end
      end
      local open = activate(captions)
      for i = first, last do items[i].open_image = open end
      for i, strip in ipairs(strips) do
        append(item, "row:" .. i, { ui.span(frame, "muted"), graphics = strip.graphics }, activate(strip.targets))
      end
    end

    local first = 1
    for index, item in ipairs(items) do
      rows[#rows + 1] = item
      local columns = item.line.cells
      if columns then
        if index == 1 or items[index - 1].line.cells ~= columns then first = index end
        if not items[index + 1] or items[index + 1].line.cells ~= columns then comparison(first, index, columns) end
      else
        for n, url in ipairs(item.line.images or {}) do
          if not positions[source(url)] then
            local image, open = preview(url)
            if image then
              item.open_image = item.open_image or open
              local prefix = " " .. (item.line.indent or "")
              local width = math.max(1, cells + 1 - naive.str.width(prefix))
              for i, line in ipairs(ui.image_rows(image, width, 10)) do
                line[1] = ui.span(prefix, "muted")
                append(item, n .. ":" .. i, line, open)
              end
            end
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
