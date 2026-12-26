-- A saved child session with an image in its previous turn.
local backend = require("naive.preview.backend")
local connect = backend.connect
function backend.connect(rpc)
  local api = connect(rpc)
  api.history = function(_, done, before)
    if not before then
      return done({ {
        prompt = "How did the export go?", status = "completed",
        messages = { { id = "answer", text = "Both versions are ready." } },
      } }, nil, "previous")
    end
    done({ {
      prompt = "Show the screenshot", status = "completed",
      messages = { { id = "preview", text = "![Design](one%20shot.png)" } },
    } })
  end
  return api
end
return backend
