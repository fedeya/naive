# Session persistence

A Naive session has an identity independent of the agent process. You can open a project, type a draft, quit, and return to that draft before starting a conversation. Once Codex accepts a turn, Naive records which conversation belongs to the session.

## Where the data lives

The [store](../crates/naive-store/src/lib.rs) opens `naive.db` under `$XDG_DATA_HOME/naive`, falling back to `~/.local/share/naive`. Set `NAIVE_DATA_DIR` to choose a different directory. SQLx requires a UTF-8 database path. On Unix, project paths inside the database can still contain arbitrary bytes. The database applies to the whole workspace, regardless of where you run the executable.

| Owner | Durable data |
|---|---|
| SQLite `sessions` | Local ID, resolved working directory, title, draft, reading anchor, and active conversation ID |
| SQLite `conversations` | Local conversation ID, owning session ID, provider, and the provider's native thread ID |
| SQLite `navigation` | Active and previous session IDs |
| Codex | The thread and its original turns and messages |

Drafts and titles are stored as plain text. On Unix, Naive creates the data directory with mode `0700` and the database and lock file with mode `0600`. A process holds an OS lock on `naive.lock` while it owns the workspace. A second process using that directory reports the conflict. Another directory isolates Naive's metadata. Codex still uses its own profile.

## Schema migrations

Naive opens a single asynchronous SQLx connection after acquiring the workspace lock. The binary embeds the [SQL migrations](../crates/naive-store/migrations) at build time. Starting the workspace applies pending migrations automatically. Building and running Naive requires neither a development database nor the SQLx CLI.

Earlier releases recorded migrations 1 and 2 in SQLite's `user_version`. On first open, the [store](../crates/naive-store/src/lib.rs) registers those completed migrations with SQLx and applies any remaining ones in the same transaction. Later launches verify the checksums in `_sqlx_migrations`. A failed migration rolls back and stops startup.

To change the schema, add the next numbered file under `crates/naive-store/migrations/`, such as `003_example.sql`. Set `PRAGMA user_version = 3` at the end of that migration so older binaries can detect the newer format. Keep applied files unchanged. Run `cargo test -p naive-store` to exercise fresh installs and upgrades.

## Session titles

When Codex accepts the first prompt, Naive takes up to 80 characters from its first nonempty line. The title is saved alongside the conversation reference. Later prompts and draft edits leave it unchanged. On restart the sidebar reads titles from SQLite, even for sessions whose history is still unloaded.

With [AI titles enabled](../README.md#optional-ai-session-titles), the client also requests a short English title. This follows T3 Code's approach of combining a [local title](https://github.com/pingdotgg/t3code/blob/0fe562125990f12d5e1eeffc2c19526fab56a22a/packages/client-runtime/src/operations/threadTitle.ts#L54-L59) with a [separate generation request](https://github.com/pingdotgg/t3code/blob/0fe562125990f12d5e1eeffc2c19526fab56a22a/apps/server/src/textGeneration/CodexTextGeneration.ts#L360-L404). The [Naive adapter](../runtime/lua/naive/backends/codex/title.lua) sends the project name and up to 8,000 characters of the first prompt to `codex exec` over stdin. It asks for two to four words and requests structured output. The operation runs in a temporary directory with an ephemeral, read-only session, low reasoning effort and `--ignore-user-config`. It uses Codex authentication and can consume account quota. Custom providers defined in the user's Codex configuration do not apply.

The client accepts a suggestion only if the original session still points to the same conversation and has the same provisional title. A successful replacement updates SQLite and the sidebar, even when another session is active. Failure, invalid output, or a 45-second timeout leaves the local title intact. Restoring a session never triggers generation.

The [version 2 migration](../crates/naive-store/migrations/002_titles.sql) adds an optional title to each session. Older sessions show **Saved session** until their history first loads successfully. Naive then derives the title from the earliest available prompt and saves it for future launches. This keeps startup independent of the number of remote histories.

## How IDs relate

Suppose session 7 opens a project and sends its first prompt. SQLite gives the new conversation a local ID of 12. Session 7 points at conversation 12. Row 12 links back to session 7 and stores the pair `(codex, <native thread ID>)`. Only the native ID goes to Codex for history reads and resumption.

The [schema](../crates/naive-store/migrations/001_sessions.sql) uses a composite foreign key to ensure that a session can only select one of its own conversations. A provider and native ID pair belongs to one local session. Changing the active link preserves earlier rows. Session IDs currently follow append order and the loader checks that order. Several sessions can share a directory. Each keeps its own draft, reading anchor, and conversation link. [Conversation splits](ui.md#conversation-windows) keep separate anchors in memory. SQLite stores the last focused transcript’s anchor per session. Window IDs, split layouts, turn selections and zoom state are client-local. Switching providers and combining histories are future work.

T3 Code informed this separation. Its [application thread](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/persistence/Migrations/055_OrchestrationV2.ts#L55-L83) selects an active [provider thread](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/persistence/Migrations/055_OrchestrationV2.ts#L129-L175). Its [session manager](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSessionManager.ts#L458-L467) can identify a loaded thread by driver and native ID and [resume it when needed](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSessionManager.ts#L3040-L3056). Its [provider switch logic](https://github.com/pingdotgg/t3code/blob/9528e0d2342a04286a254194fe3db202ea9ba93f/apps/server/src/orchestration-v2/ProviderSwitchService.ts#L156-L176) distinguishes resumption from creating a conversation with a handoff. Naive keeps its running adapter and pending requests in memory. The current schema covers durable links only.

## Restart behavior

1. The [client](../crates/naive-client/src/state.rs) restores the last active session in normal mode. With an empty database it opens the picker. Drafts and navigation work without an agent.
2. The first time a linked session receives focus, the [adapter](../runtime/lua/naive/backends/codex/history.lua) reads its history using `thread/turns/list` in ascending pages of 50 turns. The TUI displays user text and agent messages. Other sessions load when selected, even within the same project. Loading history never submits a prompt.
3. The next explicit submission calls [`thread/resume`](https://learn.chatgpt.com/docs/app-server) with the saved native ID, project directory, and read-only policy. The [router](../runtime/lua/naive/backends/codex/init.lua) checks the returned ID before sending `turn/start`. A missing or mismatched thread leaves the draft and reference intact. A failed history read can be retried with `Enter`.
4. The [writer](../crates/naive-cli/src/storage.rs) batches edits in 75 ms windows. A transaction saves changed sessions, conversation links, and navigation together. Streamed text stays out of SQLite. On normal exit the host waits for the last snapshot. A crash can lose uncommitted edits. A write failure displays a warning and produces an error on exit.

Exiting closes App Server. The next launch reads saved turns and treats any unfinished turn as interrupted. Nothing resends automatically. A daemon that keeps agents working after the TUI closes remains part of [phase 2](../roadmap.md#phase-2-directing-agents). Earlier builds requested ephemeral threads and kept no database, so they left no references to migrate.

## Verification

The [store tests](../crates/naive-store/src/tests.rs) cover reopening, navigation, cross-session conflicts, schema versions, and file permissions. The [protocol tests](../crates/naive-backend/src/replay.rs) cover pagination, missing threads, incorrect resume IDs, and interrupted turns. The opt-in [live test](../crates/naive-backend/tests/live.rs) starts a second App Server, loads two histories from their saved references, and sends a follow-up to the first thread.
