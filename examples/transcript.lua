-- Run with: naive --config examples/transcript.lua
-- Start compact and cycle the same views as :set verbosity=.
local transcript = naive.transcript
local views = transcript.views
local next_view = {
  [views.compact] = views.minimal,
  [views.minimal] = views.full,
  [views.full] = views.compact,
}

transcript.render = views.compact
naive.keymap.set("n", "<leader>v", function()
  transcript.render = next_view[transcript.render] or views.compact
end, { desc = "Cycle transcript detail" })
