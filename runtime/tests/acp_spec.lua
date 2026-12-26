local t = require("test")

-- Backend modules normally run in a separate Lua state.
package.path = package.path .. ";" .. package.path:match("^(.*)/%?%.lua") .. "/../lua/?.lua"
local transcript = require("naive.backends.acp.transcript")

t.it("keeps visible prompt chunks when ACP preserves the audience", function()
  local state = { turns = {} }
  local function chunk(text, audience)
    transcript.update(state, {
      sessionUpdate = "user_message_chunk",
      messageId = "q",
      content = { type = "text", text = text, annotations = { audience = audience } },
    })
  end

  chunk("Check ")
  chunk("the build", { "user", "assistant" })
  chunk("Private rules", { "assistant" })
  transcript.flush(state)
  t.eq(1, #state.turns)
  t.eq("Check the build", state.turns[1].prompt)
end)
