local t = require("test")

package.path = package.path .. ";" .. package.path:match("^(.*)/%?%.lua") .. "/../lua/?.lua"
local transcript = require("naive.backends.acp.transcript")
local history = require("naive.backends.antigravity.history")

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

t.it("extracts Antigravity user prompts without wrapper tags or Naive instructions", function()
  local rules = "<naive-instructions>\nYou are running in Naive.\n</naive-instructions>"
  t.eq(
    "Fix steering",
    history.extract_prompt(
      "<USER_REQUEST>\nFix steering" .. rules .. "\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>"
    )
  )
  t.eq(
    "Keep <naive-instructions>\nexample\n</naive-instructions> text",
    history.extract_prompt(
      "<USER_REQUEST>\nKeep <naive-instructions>\nexample\n</naive-instructions> text"
        .. rules
        .. "\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>"
    )
  )
  t.eq(
    "Mentions </USER_REQUEST> literally",
    history.extract_prompt(
      "<USER_REQUEST>\nMentions </USER_REQUEST> literally\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>"
    )
  )
  local legacy = "You are running in Naive. Naive tools operate on this session.\n\n"
    .. "After creating or pushing to a GitHub pull request, link it."
  t.eq(
    "Legacy prompt",
    history.extract_prompt("<USER_REQUEST>\nLegacy prompt" .. legacy .. "\n</USER_REQUEST>")
  )
end)

t.it("pages Antigravity local JSONL history backwards across chunks", function()
  local dir = assert(naive.fs.tempdir(nil, "agy-history-"))
  local path = dir .. "/transcript_full.jsonl"
  local padding = string.rep("x", 70000)
  local lines = {
    naive.json.encode({
      step_index = 0,
      created_at = "2026-12-26T13:59:00-03:00",
      type = "USER_INPUT",
      source = "USER_EXPLICIT",
      status = "DONE",
      content = "<USER_REQUEST>\nFirst turn<naive-instructions>\nHidden\n</naive-instructions>\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>",
    }),
    naive.json.encode({
      step_index = 1,
      type = "PLANNER_RESPONSE",
      status = "DONE",
      thinking = "Inspecting files",
      tool_calls = {
        { name = "run_command", args = { CommandLine = "git status", toolSummary = "Git status" } },
        { name = "edit_file", args = { Path = "/repo/a.lua", Target = "old", Replacement = "new" } },
        {
          name = "call_mcp_tool",
          args = { ServerName = "naive", ToolName = "delegate_task", Arguments = { title = "Audit" } },
        },
      },
    }),
    naive.json.encode({
      step_index = 2,
      type = "GENERIC",
      status = "DONE",
      exit_code = 0,
      content = "Created At: 2026-12-26T17:00:00Z\nCompleted At: 2026-12-26T17:00:01Z\nclean\n" .. padding,
    }),
    naive.json.encode({
      step_index = 3,
      type = "GENERIC",
      status = "DONE",
      content = "Created At: 2026-12-26T17:00:01Z\nEdited",
    }),
    naive.json.encode({
      step_index = 4,
      type = "GENERIC",
      status = "DONE",
      content = 'Created At: 2026-12-26T17:00:02Z\nCompleted At: 2026-12-26T17:00:03Z\n{"session_id":"0194b3e5-0000-7000-8000-000000000001","agent":"codex","model":"gpt-5"}',
    }),
    naive.json.encode({
      step_index = 5,
      created_at = "2026-12-26T17:00:23Z",
      type = "PLANNER_RESPONSE",
      status = "DONE",
      content = "Done first",
    }),
    naive.json.encode({
      step_index = 6,
      type = "CHECKPOINT",
      status = "DONE",
      content = "Summary",
    }),
    naive.json.encode({
      step_index = 7,
      type = "SYSTEM_MESSAGE",
      status = "DONE",
      content = "Background notice",
    }),
    naive.json.encode({
      step_index = 8,
      created_at = "2026-12-26T17:01:00Z",
      type = "USER_INPUT",
      source = "USER_EXPLICIT",
      status = "DONE",
      content = "<USER_REQUEST>\nSecond turn\n</USER_REQUEST>",
    }),
    naive.json.encode({
      step_index = 9,
      type = "PLANNER_RESPONSE",
      status = "DONE",
      tool_calls = {
        { name = "run_command", args = { CommandLine = "cargo test" } },
      },
    }),
    naive.json.encode({
      step_index = 10,
      type = "GENERIC",
      status = "RUNNING",
      content = "Created At: 2026-12-26T17:01:00Z\nTool is running as a background task",
    }),
    naive.json.encode({
      step_index = 11,
      created_at = "2026-12-26T17:00:59Z",
      type = "PLANNER_RESPONSE",
      status = "DONE",
      content = "Second reply",
    }),
    naive.json.encode({
      step_index = 12,
      type = "USER_INPUT",
      source = "USER_EXPLICIT",
      status = "DONE",
      content = "<USER_REQUEST>\nInterrupted turn\n</USER_REQUEST>",
    }),
  }
  naive.fs.write(path, table.concat(lines, "\n") .. "\n")

  local last, err, cursor = history.read(path, nil, 1)
  t.eq(nil, err)
  t.eq(1, #last)
  t.eq("Interrupted turn", last[1].prompt)
  t.eq("interrupted", last[1].status)
  assert(cursor ~= nil)

  local older, err2, cursor2 = history.read(path, cursor, 2)
  t.eq(nil, err2)
  t.eq(nil, cursor2)
  t.eq(2, #older)
  t.eq("First turn", older[1].prompt)
  t.eq("completed", older[1].status)
  t.eq("thinking", older[1].items[1].kind)
  t.eq("command", older[1].items[2].kind)
  t.eq(0, older[1].items[2].data.exit_code)
  t.eq("edit", older[1].items[3].kind)
  assert(older[1].items[3].text:find("-old", 1, true))
  assert(older[1].items[3].text:find("+new", 1, true))
  t.eq("agent", older[1].items[4].kind)
  t.eq("0194b3e5-0000-7000-8000-000000000001", older[1].items[4].data.agent.session)
  t.eq("message", older[1].items[5].kind)
  t.eq("Done first", older[1].items[5].text)
  t.eq(83000, older[1].items[5].data.turn_elapsed_ms)
  t.eq("integer", math.type(older[1].items[5].data.turn_elapsed_ms))
  t.eq(nil, older[1].duration_ms)
  t.eq("compaction", older[1].items[6].kind)

  t.eq("Second turn", older[2].prompt)
  t.eq("completed", older[2].status)
  t.eq("completed", older[2].items[1].status)
  t.eq("Second reply", older[2].items[2].text)
  t.eq(nil, older[2].items[2].data)

  local all, err3, cursor3 = history.read(path, nil, 0)
  t.eq(nil, err3)
  t.eq(nil, cursor3)
  t.eq(3, #all)
  naive.fs.remove(dir, { recursive = true })
end)
