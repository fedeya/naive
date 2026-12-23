local t = require("test")

local function custom() return {} end
naive.transcript.render = custom

t.it("restores a custom transcript projection after switching verbosity", function(app)
  for _, view in ipairs { "compact", "custom" } do
    app:feed(":")
    app:filter("set verbosity=" .. view)
    app:feed("<CR>")
    t.eq(nil, app:dialog())
    t.eq(view == "custom", naive.transcript.render == custom)
  end
end)
