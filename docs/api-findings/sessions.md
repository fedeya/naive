# Sessions and messages

[All findings](README.md) · Reviewed at `b7ff1dfc`

## 01 Message delivery

A plugin answering a question needs to know whether the provider accepted **this message**. [`follow_up` and `steer`](../../crates/naive-runtime/src/runtime.lua#L1174) stage an action and return no identifier. A follow-up creates a [turn with a UUID](../../crates/naive-core/src/turn.rs#L989). A steering message gets [an item within the running turn](../../crates/naive-core/src/turn.rs#L773). Several messages can share that turn.

[Epic](../../runtime/pack/opt/epic/requests.lua#L75) adds a token to `origin.data`, checks the last turn and polls every 100 ms while the item is running. In a Lua probe with simulated history, the first check saw message A running. A completed and B began before the next check. Epic left A unconfirmed. With A still last, it saved the answer. A retry could send the same answer twice.

**Next check** Try returning a reference to the submission that can report acceptance or failure. Exercise an interrupted follow-up and two steering messages in one turn. Each result should identify the original message even after another starts. Keep provider acceptance separate from completion of the agent's work.

## 02 Turns in events

A [finished event](../../runtime/types/naive.lua#L1083) carries `turn_uuid`. A listener can run after the next turn starts. A board plugin reading `sessions.turns(id, { last = 1 })[1]` displayed `Stopped · working` for completed turn A when the probe started B before dispatching A's event.

[Delegation](../../runtime/lua/naive/delegation.lua#L606) already uses the following lookup for loaded history. It returned A in the same probe.

```lua
local turns = require("naive.turns")
local turn = turns.find(event.session.id, event.turn_uuid)
```

**Next check** Document [`turns.find`](../../runtime/lua/naive/turns.lua#L24) beside the events and reuse it. Cover a missing turn explicitly. The [back-to-back turns test](../../crates/naive-runtime/src/config/tests/delegation.rs#L483) is a useful model.

## 03 Creation and cancellation

Run this function in separate actions with the same dialog open. Pass nil in the first run and an empty callback in the second.

```lua
local function create(done)
  naive.sessions.create({ cwd = "/work" }, done)
end
```

[Lua](../../crates/naive-runtime/src/runtime.lua#L1319) sets `launch` when a callback is supplied. [Rust](../../crates/naive-runtime/src/runtime/sessions.rs#L131) selects either a cancellable directory lookup or a launch that survives input. A probe checked the Lua requests and exercised the two client paths separately. It simulated directory resolution with the dialog open and after closing it.

| Dialog at resolution | Callback omitted | Empty callback |
| --- | --- | --- |
| Open | Created and focused | Created and focused |
| Closed | Original session stayed focused, no creation | Created and focused |

**Next check** Choose cancellation from the caller's intent. Repeat both cases with and without an observer. Preserve the [picker's cancellation behavior](../../crates/naive-client/src/async_tests.rs#L596) and [background launches](../../crates/naive-client/src/async_tests.rs#L178).

## 04 Loading history

[`sessions.load(id)`](../../crates/naive-runtime/src/runtime.lua#L1047) waits until loading stops. The [runtime](../../crates/naive-runtime/src/runtime/tools.rs#L156) resumes the caller with no result, even on failure. [Epic](../../runtime/pack/opt/epic/requests.lua#L112) and [delegation](../../runtime/lua/naive/delegation.lua#L559) use a second read, sometimes `sessions.turns(id, { last = 0 })`, to check availability.

**Next check** Return success or a reason from the existing load operation. Cover an empty conversation, an unavailable history and a failed read. Recheck session eligibility after user input, since a successful load cannot guarantee that the session is still idle.

## 05 Draft submission

Calling `sessions.set_draft(id, text)` then `sessions.submit(id)` in one action raises `duplicate request: draft`. Both write the same [pending slot](../../crates/naive-runtime/src/runtime.lua#L127). [Epic](../../runtime/pack/opt/epic/client.lua#L646) schedules two successive callbacks to stage the text and then submit it.

**Next check** Try a single operation for submitting supplied text through the draft path. Test a rejected submission, undo and edits typed between actions. Preserve the separate [follow-up behavior](../../crates/naive-client/src/turns.rs#L71) for sending to an existing conversation while leaving its draft alone.

## 06 Session lookup

[`workspace.active_session`](../../runtime/types/naive.lua#L972) yields an ID. [`sessions.state`](../../runtime/lua/naive/workspace.lua#L35) expects a snapshot and keys it by ID, host and UUID. A caller typically needs `sessions.list({ id = id })[1]` between them and must handle disappearance.

**Next check** Try a single-session lookup that returns an optional snapshot, keeping the list filters for collections. Exercise deletion and remounting a host. A watcher must never silently start tracking a different session.

## 07 Plugin data and links

[Schedules](../../runtime/lua/naive/schedules.lua#L136) and [Epic](../../runtime/pack/opt/epic/daemon.lua#L82) serialize plugin state into string-valued session links. [`list_links`](../../runtime/lua/naive/defaults/tools.lua#L25) excludes keys beginning with `naive:` and entries whose state is `unlinked`. A third-party key such as `example:queue` with a JSON value passes that filter.

**Next check** Separate plugin-owned state from links meant for agents. Save an external link and a queue entry, restart and verify both survive while only the link appears in the tool. Account for existing stored keys before changing the format.
