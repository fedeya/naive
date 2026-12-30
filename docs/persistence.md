# Session persistence

A Naive session has an identity independent of the agent process. You can open a project, type a draft, quit, and return to that draft before starting a conversation. Naive owns the local conversation archive. Backends execute prompts. Their [optional history readers](backends.md#optional-provider-history) can supply missing turns.

## Where the data lives

The [store](../crates/naive-store/src/lib.rs) opens `naive.db` under `$XDG_DATA_HOME/naive`, falling back to `~/.local/share/naive`. Set `NAIVE_DATA_DIR` to choose a different directory. SQLx requires a UTF-8 database path. On Unix, project paths inside the database can still contain arbitrary bytes. The database applies to the whole workspace, regardless of where you run the executable.

| Owner | Durable data |
|---|---|
| SQLite `sessions` | UUIDv7, optional parent UUID, internal row ID, resolved working directory, project if it is another directory, title, draft, reading anchor and window size, finished turn count, last result and read marker, chosen agent and options, stage, external links, and active conversation ID |
| SQLite `conversations` | Local conversation ID, owning session ID, provider, and the provider's native thread ID |
| SQLite `conversation_segments` | Ordered references to previous stretches of conversation and their ending activity counts |
| SQLite `navigation` | Active and previous session IDs |
| SQLite `turns_fts` | Searchable prefixes of saved prompts and replies |
| SQLite `turns` and `turn_items` | Prompts, replies, tool activity, status, timing and origin |
| SQLite `turn_relations` | Directed links between saved turns with plugin-defined kinds and data |
| SQLite `blobs` and `turn_blobs` | Content hashes, sizes and references from turns |
| `blobs/<blake3>` | Zstd-compressed images, image metadata and item text over 64 KiB |
| Provider | Native thread for execution and optional import, recovery, follow and sync |

Drafts and titles are stored as plain text. On Unix, Naive creates the data directory with mode `0700` and the database and lock files with mode `0600`. Another directory isolates both metadata and archived history. Codex and Claude Code still use their own profiles. Claude Code [deletes old conversations](https://code.claude.com/docs/en/data-usage) after 30 days unless you raise `cleanupPeriodDays`. Naive keeps the turns already archived locally. It cannot recover missing pages after the provider deletes them.

## Separate workspaces

Terminals normally [share one running workspace](server.md), so they need none of these rules. The rules apply to processes that use the same data directory independently, through `--standalone`, `--clean` or another `--config`. They share the session list, and a session created in one appears in the others.

**One process writes to each session.** The first edit or prompt takes an OS lock on `sessions/<id>.lock` and keeps it until that process exits, even after a crash. Other workspaces can read and scroll the session. Editing or submitting there leaves the draft unchanged and shows **Active in another Naive window · read only**. Without this rule, two App Servers could resume one thread and diverge. The [locks](../crates/naive-store/src/locks.rs) also translate between durable IDs and each client's own session order, because two processes can create sessions at the same time.

**Changes arrive by polling.** Every 250 ms the [writer](../crates/naive-cli/src/storage.rs) checks SQLite's [`data_version`](https://www.sqlite.org/pragma.html#pragma_data_version), which changes only after another connection commits. It then sends the saved sessions to the client, which adopts drafts, titles and conversations it does not own. The `activity` column counts finished turns. When it changes, a workspace showing that session refreshes its history from SQLite. Text that is still streaming, pending approvals and live status stay in the workspace running the turn.

**Each save writes only local changes.** Reading positions and the last active session are shared, so the last one to move wins. If a workspace exits and you edit its session in another before the next poll, the second can replace the final edit.

## Schema migrations

Each local workspace opens an asynchronous SQLx writer and holds a shared lock on `naive.lock`. Enabling SQLite write-ahead logging (WAL) and applying migrations both require the exclusive lock. This lets concurrent clients start against a new database without racing to change its journal mode. If one from an incompatible version is running, startup stops after two seconds and asks you to close it. The binary embeds the [SQL migrations](../crates/naive-store/migrations) at build time. Starting the workspace applies pending migrations automatically. Building and running Naive requires neither a development database nor the SQLx CLI.

Earlier releases recorded migrations 1 and 2 in SQLite's `user_version`. On first open, the [store](../crates/naive-store/src/lib.rs) registers those completed migrations with SQLx and applies any remaining ones in the same transaction. Later launches verify the checksums in `_sqlx_migrations`. A failed migration rolls back and stops startup.

To change the schema, add the next numbered file under `crates/naive-store/migrations/`, such as `006_example.sql`. Set `PRAGMA user_version = 6` at the end of that migration so older binaries can detect the newer format. Keep applied files unchanged. Run `cargo test -p naive-store` to exercise fresh installs and upgrades.

## Session titles

When the agent accepts the first prompt, Naive takes up to 80 characters from its first nonempty line. The title is saved alongside the conversation reference. Later prompts and draft edits leave it unchanged. On restart the sidebar reads titles from SQLite, even for sessions whose history is still unloaded.

By default, the [titles plugin](../runtime/lua/naive/titles.lua) also asks for a [short title](guide.md#ai-session-titles) in the language of the prompt. This follows T3 Code's approach of combining a [local title](https://github.com/pingdotgg/t3code/blob/0fe562125990f12d5e1eeffc2c19526fab56a22a/packages/client-runtime/src/operations/threadTitle.ts#L54-L59) with a [separate generation request](https://github.com/pingdotgg/t3code/blob/0fe562125990f12d5e1eeffc2c19526fab56a22a/apps/server/src/textGeneration/CodexTextGeneration.ts#L360-L404). For an untitled session it sends the project name and up to 8,000 characters of the first prompt with [`naive.agent.ask`](ui.md#ask-an-agent). Usually this happens on [`naive.sessions.events.started`](ui.md#event-listeners), when the agent accepts the prompt. For [worktree naming](projects.md#where-new-sessions-run), the selected agent receives the request during checkout preparation, even if the fetch or checkout later fails. Naive reuses the answer when the same agent accepts that prompt. It asks for two to four words and requests structured output that names the language of the prompt before the title. It waits up to 45 seconds.

Codex answers through `codex exec` with `gpt-6-luna` by default, in an ephemeral, read-only session with low reasoning effort and `--ignore-user-config`. It uses Codex authentication and can consume account quota. Custom providers defined in the user's Codex configuration do not apply. Claude Code answers with Haiku through `claude --print`, in safe mode and without built-in tools or session persistence. This uses Claude Code authentication and can consume quota. An agent without a [provider for questions](ui.md#ask-an-agent) gets no request.

The [OpenCode adapter](../runtime/lua/naive/backends/opencode/init.lua) listens for the native title in ACP’s `session_info_update`. OpenCode handles model selection, including its `small_model` setting. It can generate the title before the first token or after the answer. Naive finishes the turn immediately and keeps the process available for a late title for up to 45 seconds from the first prompt. Setting `naive.g.titles = false` stops the plugin and makes Naive ignore the suggestion. It does not change OpenCode’s own title generation.

Both paths accept a suggestion only if the original session still points to the same conversation and has the same provisional title. A successful replacement updates SQLite and the sidebar, even when another session is active. Failure, invalid output, or a timeout leaves the local title intact. Restoring a session never triggers generation. A plugin can rename a session at any time with [`naive.sessions.set_title`](ui.md#session-titles), and an agent with the [`rename_session` tool](agent-tools.md#session-titles).

The [version 2 migration](../crates/naive-store/migrations/002_titles.sql) adds an optional title to each session. Older sessions show **Saved session** until the first page containing their original prompt loads. Naive then derives the title from the earliest available prompt and saves it for future launches. This keeps startup independent of the number of remote histories.

## How IDs relate

Every session receives a UUIDv7 before its first save. Lua exposes it as `session.uuid`. Use this value for references that need to survive restarts or work across clients. The numeric `session.id` and `session.parent` are local handles for the current client.

[Migration 13](../crates/naive-store/migrations/013_session_parent.sql) adds a unique UUID and an optional `parent_uuid` foreign key. The store assigns UUIDs to existing rows in the migration transaction. SQLite keeps integer row IDs for locks, navigation, and conversation ownership. A child can only link to an existing session at creation. Promotion clears the link. Deleting a session clears the links of its direct children in the same transaction.

Suppose session 7 opens a project and sends its first prompt. SQLite gives the new conversation a local ID of 12. Session 7 points at conversation 12. Row 12 links back to session 7 and stores the pair `(codex, <native thread ID>)`. Only the native ID goes to Codex for history reads and resumption.

The [schema](../crates/naive-store/migrations/001_sessions.sql) uses a composite foreign key to ensure that a session can only select one of its own conversations. A provider and native ID pair belongs to one local session. Changing the active link preserves earlier rows. Durable session IDs follow the order in which clients save them. Several sessions can share a directory. Each keeps its own draft, reading anchor, and conversation link. [Conversation splits](ui.md#conversation-windows) keep separate anchors in memory. SQLite stores the last focused transcript’s anchor per session. Window IDs, split layouts, turn selections and zoom state are client-local.

[Migration 15](../crates/naive-store/migrations/015_conversation_segments.sql) records each [agent switch](guide.md#choose-an-agent) when the new agent accepts a prompt. The selected provider and its options are saved separately, so changing the selection or failing to send leaves the active thread intact. The session also stores explicit options for other providers in `provider_options`.

A segment ends when a different conversation accepts the next prompt. For example, after Codex, Claude and Codex again, two conversation rows and two completed segments describe three stretches of chat. The ending activity count tells Naive how many turns a returning agent missed. Only native replay needs to walk those segments backward and park a cursor when the same thread appears again. A complete archive reads by turn sequence and derives switch markers from adjacent conversation IDs, including across page boundaries.

T3 Code informed this separation. Its [application thread](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/persistence/Migrations/055_OrchestrationV2.ts#L55-L83) selects an active [provider thread](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/persistence/Migrations/055_OrchestrationV2.ts#L129-L175). Its [session manager](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSessionManager.ts#L458-L467) can identify a loaded thread by driver and native ID and [resume it when needed](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSessionManager.ts#L3040-L3056). Its [provider switch logic](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSwitchService.ts#L156-L176) distinguishes resumption from creating a conversation with a handoff. Naive keeps its running adapter and pending requests in memory.

## Saving and reading turns

When an agent accepts a prompt, the [writer](../crates/naive-cli/src/storage.rs) records a `running` turn with a UUIDv7, a session sequence number and the native turn ID when available. It stores the prompt, handoff context and plugin origin separately. Prompt and steer origins stay out of messages to the provider. Older histories with embedded origins still decode.

Streaming updates stay in memory. At completion the writer saves the final status, items, elapsed `duration_ms` when available and search entry together. Clients use the duration supplied by the daemon, including for remote sessions. The [blob store](../crates/naive-store/src/blobs.rs) caps each item text at 4 MiB, marks truncation and verifies the content hash on read. Keep the blobs directory with the database when moving the archive.

New sessions start complete (`history_complete = 1`). The [reader](../crates/naive-store/src/history.rs) selects finished, unsuperseded turns by descending `seq` and returns each page in chronological order. The oldest sequence in the window is the exclusive upper bound for the next page. A mounted session reads through its own daemon. Its turns stay out of the mounting workspace’s database.

## Importing history

The [history migration](../crates/naive-store/migrations/017_history.sql) marks existing conversations for import (`history_complete = 0`). A newly attached external thread also starts incomplete. Scrolling and the [daemon plugin](../runtime/lua/naive/backfill.lua) share a saved cursor. Each background round visits idle, incomplete sessions once, starting with Claude Code and then preferring recent activity within each group. The daemon requests 32 turns per page before adjusting for segment boundaries and overlap. It waits two seconds between requests, skips offline providers and retries transient failures after one minute, doubling the delay up to one hour. An unknown backend or one without history pauses import at that segment. Even when no turns have been imported yet, a backend without history can accept new prompts. Naive warns that earlier turns are unavailable and preserves the import cursor. Other sessions continue. Restarting with a compatible backend resumes from the saved cursor and clears retry delays.

Backfill saves older pages at sequence numbers up to zero. It leaves the open transcript and its reading position alone, defers to foreground loads and running turns, and never claims the session write lock. While a turn runs, foreground reads can show missing pages in memory without advancing the saved cursor. After a stored turn, newer external turns wait for manual sync.

After using an external CLI, run `:sync` in the idle, writable local session. This requires a backend with history support. Naive reads the active conversation back to a safe overlap, up to 64 pages. It appends new turns and updates activity and the last result together. If no turns are stored, sync can import a single conversation directly. For a session with multiple segments, let backfill load the active conversation first. Ambiguous history leaves the archive unchanged.

Temporary readers shut down after each request. Sync refreshes the open transcript. An idle Claude Code, OpenCode or Antigravity process may still have the old conversation in memory. Resume or restart that process before continuing if needed.

### Searching saved turns

[Migration 018](../crates/naive-store/migrations/018_history_fts.sql) builds a normal SQLite FTS5 table with the `unicode61` tokenizer. Its row ID is the turn ID. The migration reads up to 16,384 characters per field from prompts and inline items. It leaves existing compressed item text on disk and does not index it on open.

Finishing a turn, recovering an orphan, backfilling and syncing write the index in the same transaction as the turn. Each field keeps up to 64 KiB of UTF-8, including prefixes taken before large items move to blobs. The body joins messages and completed prompt items in order. Tool output, thoughts and images stay out of the index. Running turns enter only when they finish. Superseding a turn or deleting its session removes the corresponding entries.

The [Lua search API](ui.md#selection-api) uses a dedicated read-only connection with `query_only` enabled. WAL lets saves proceed during a search. SQLite orders matches by session activity, turn sequence and ID before paging. Rust extracts UTF-8 excerpts from the requested page. The `unicode61` tokenizer keeps contiguous CJK letters together without dictionary-based segmentation.

Search runs without opening provider conversations. A local client sends searches to its daemon only when it advertises `search_turns`. With older daemons the client reports that search is unavailable. Mounted remote histories stay outside this index.

### Relations between turns

[Migration 019](../crates/naive-store/migrations/019_turn_relations.sql) adds `turn_relations`, a table of directed links between two saved turns. Plugins choose each `kind` and its optional JSON `data` through the [Lua API](ui.md#selection-api). The store never interprets either one. It refuses `data` over 64 KiB or 64 nested levels before writing, and returns at most 500 relations per query, so that a reply always fits in one daemon frame. A pair of turns has at most one relation of each kind.

Both turns must be saved, so a relation can name a turn from the moment its agent accepts the prompt. Writes follow the turns already waiting for the same writer. They need no session lock, because a relation changes neither turn. Reads use the read-only search connection. Superseded turns are left out. Deleting either session removes its relations through indexed foreign keys.

The bundled plugins save these kinds:

| Kind | From | To |
| --- | --- | --- |
| `delegated` | The turn that called `delegate_task` | The first turn of the task |
| `spawned` | The turn that called `create_session`, or the latest accepted one before `/spawn` | The first turn of the new session |
| `branched` | The latest accepted turn before `/side` | The first turn of the side chat |
| `reported` | The last turn of a task | The turn that received its result |
| `messaged` | The turn that called `send_message` | The turn that received the message |

A new session has no turn to relate until its agent accepts a prompt. The [lineage module](../runtime/lua/naive/lineage.lua) keeps the source turn in a session link meanwhile, so a restart or a slow worktree does not lose it. If the relation cannot be saved, the link also keeps the first turn and Naive tries again when a turn of that session starts or ends. It gives up once either turn no longer exists. [`:promote`](projects.md) removes the parent but keeps this provenance. Reports and messages carry the UUID of their source turn in the saved prompt origin.

A local client sends these requests to its daemon only when it advertises `turn_relations`. With older daemons the client reports that relations are unavailable.

## Reading positions and results

The [version 3 migration](../crates/naive-store/migrations/003_anchor_item_id.sql) adds the backend item ID to the saved reading position. When history loads, Naive finds that ID within the saved turn, falling back to its ordinal if the ID changed. An older nonzero ordinal without an ID counts only assistant messages, so inserting commands before a reply preserves its location.

The [version 5 migration](../crates/naive-store/migrations/005_session_options.sql) adds the [options chosen for each session](backends.md#session-options) as a JSON object. Only explicit choices are stored. Everything else follows `init.lua` and the backend's defaults.

The [version 7 migration](../crates/naive-store/migrations/007_session_project.sql) adds the project of a session that [runs in another directory](projects.md#where-new-sessions-run). It is empty when both are the same, as in every older session.

The [version 8 migration](../crates/naive-store/migrations/008_session_pending.sql) marks sessions that still wait for that directory. If Naive stops before it is ready, the session returns with its draft and never starts an agent in the project by accident.

The [version 11 migration](../crates/naive-store/migrations/011_session_stage.sql) adds the [stage of a session](ui.md#session-stages) and marks deleted sessions. Deleting one clears its row, including the directory, and removes its conversation links. The empty row stays, so other workspaces notice the deletion and the ID never refers to another session.

The [version 12 migration](../crates/naive-store/migrations/012_session_result.sql) stores the last result, its completion time and the completion time of the last result the user saw. Opening a session acknowledges its result. Results that arrive in the current session are acknowledged immediately. Previewing a conversation leaves the marker alone. Sessions from older databases acquire their result on the first successful history read and start as read.

The saved anchor counts turns from the start of the loaded window. Naive records its size when older pages remain, so reopening can restore the same window. An absolute anchor, including one from an older database, requires reading the full history.

The [version 14 migration](../crates/naive-store/migrations/014_session_links.sql) adds a JSON object of [external links](ui.md#session-links-and-timers) to each session. Links and stage changes from one callback are saved in the same transaction. Deleting the session clears both.

The [version 16 migration](../crates/naive-store/migrations/016_session_context.sql) stores the last [context report](backends.md#turn-events) of the active conversation, so the status line can show it before the next turn. The session has no value until the agent reports one, and loses it when it moves to a different conversation.

## Restart behavior

1. The [client](../crates/naive-client/src/state.rs) restores the last active session in normal mode. With an empty database it opens the picker. Drafts and navigation work without an agent.
2. The sidebar reads results from SQLite. Naive loads the active conversation and [previews](projects.md#find-a-session) on demand. Only incomplete archives need provider history to fill missing pages. When opening an uncached session without a saved reading position, Naive requests the latest turn first. If the transcript has room left, Naive estimates how many more turns will fit from the wrapped row count and repeats until the panel is full or history runs out. While filling the panel, Naive leaves free rows above the latest turn so earlier messages and images can appear without moving it. The session picker requests up to four turns for previews. The [Codex adapter](../runtime/lua/naive/backends/codex/history.lua) uses `thread/turns/list`. The [Claude adapter](../runtime/lua/naive/backends/claude/history.lua) scans backwards to a prompt boundary in the local transcript. Scrolling up near the first loaded turn requests up to 10 earlier turns at a time. The [OpenCode adapter](../runtime/lua/naive/backends/opencode/history.lua) pages through the v2 message API and falls back to full ACP replay when that API is unavailable. The [Antigravity adapter](../runtime/lua/naive/backends/antigravity/history.lua) scans backwards through the local JSONL transcript and falls back to ACP replay when unavailable. The default view formats turns around the viewport as you scroll. Custom Lua projections can rearrange and hide blocks, so they format the loaded turns for each window. Loading history never submits a prompt.
3. The next explicit submission passes the native conversation ID to the backend. For example, Codex calls [`thread/resume`](https://learn.chatgpt.com/docs/app-server) with the saved native ID, project directory, model and permissions. The [router](../runtime/lua/naive/backends/codex/init.lua) checks the returned ID before sending `turn/start`. A missing or mismatched thread leaves the draft and reference intact. A failed history read can be retried with `Enter`.
4. The [writer](../crates/naive-cli/src/storage.rs) batches edits in 75 ms windows. A transaction saves the changed fields, conversation links, and navigation together. Individual streaming deltas stay in memory until the final snapshot. On normal exit the host waits for the last snapshot. A crash can lose uncommitted edits. A write failure displays a warning and produces an error on exit.

Detaching a terminal [keeps the workspace and its agents running](server.md). Stopping the workspace closes App Server. When opening a session with a running turn and no live owner, Naive asks that turn’s provider for a matching reply if it supports history. Without a native turn ID, a repeated prompt needs evidence of an additional copy. If the provider lacks history or no reply can be identified safely, Naive closes the turn as interrupted and loads the archive. An ordinary launch sends nothing automatically. A [restart](server.md#agents-keep-working) leaves running turns alone. Earlier builds requested ephemeral threads and kept no database, so they left no references to migrate.

## Verification

The [workspace history tests](../crates/naive-cli/src/storage/history_tests.rs) exercise a submit-only Lua backend across restarts, orphan recovery, incremental imports and switches between providers. The [store tests](../crates/naive-store/src/tests.rs) cover reopening, navigation, several clients, cross-session conflicts, schema versions, and file permissions. The [protocol tests](../crates/naive-backend/src/replay.rs) cover pagination, missing threads, incorrect resume IDs, and interrupted turns. The opt-in [live test](../crates/naive-backend/tests/live.rs) starts a second App Server, loads two histories from their saved references, and sends a follow-up to the first thread.
