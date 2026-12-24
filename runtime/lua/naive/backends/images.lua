-- Only completed assistant messages can introduce local illustrations.
local worker = naive --[[@as Naive.Worker]]
local target = require("naive.link_target")
local extensions = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

return function(text, cwd)
  if not text:find("[", 1, true) then return end
  local images, seen, attempts = {}, {}, 0
  for _, link in ipairs(worker.markdown_links(text)) do
    local path = target(link.url, true)
    if path and path:sub(1, 2) == "./" then
      path = cwd and (cwd .. "/" .. path:sub(3))
    end
    local ext = path and path:lower():match("%.([a-z]+)$")
    if ext and extensions[ext] and not seen[path] and not path:lower():match("^https?://") then
      seen[path] = true
      attempts = attempts + 1
      local thumbnail = worker.thumbnail { path = path }
      if thumbnail then
        images[#images + 1] = { offset = link.offset, thumbnail = thumbnail }
      end
      if attempts == 8 or #images == 4 then break end
    end
  end
  if #images > 0 then return { images = images } end
end
