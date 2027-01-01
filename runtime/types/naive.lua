---@meta


---@alias Naive.Status "preparing"|"new"|"saved"|"loading"|"sending"|"working"|"needs_input"|"done"|"interrupted"|"error"
---@alias Naive.Split "right"|"down"
---@alias Naive.SessionId integer One-based UI session ID.
---@alias Naive.Mapping function|string
---Chooses the action for a key before the program receives it. Return nil to pass the key through.
---@alias Naive.KeyExpression fun(): Naive.Mapping?

---@class Naive.Settings
---@field mcp? boolean Expose Naive tools to agent sessions.
---@field statusline_icons? boolean Use Nerd Font glyphs for Git and section edges.
---@field statusline_git? boolean Show Git branches in the sidebar and the branch and unstaged line counts in the status line.
---@field sounds? boolean Play sounds for agent requests and successful turns.
---@field schedules? boolean Run schedules, such as the prompts that agents schedule.
---@field github? boolean Automatically discover and refresh GitHub PRs in worktrees.
---@field github_review? boolean Open GitHub PR links inside Naive.
---@field auto_settle? boolean Settle when the last open GitHub PR merges.
---@field mapleader string Printable character for <leader> in normal mode.
---@field default_tab "agent"|"shell"
---@field prefix? string Global Ctrl chord for <prefix>, or nil to disable.
---@field backend string
---@field recap? boolean Prepare a recap when away from a conversation.
---@field titles? boolean Let an agent replace the title taken from the first prompt.
---@field inactive_dim? number
---@field hide_sidebar? boolean
---@field insert_timeout integer Milliseconds to wait for the next key in an insert mapping.
---@field which_key_delay? integer Milliseconds before a partial mapping shows its continuations.

---Use <prefix> at the start for a global shortcut. Normal-mode <leader> mappings are independent.
---@alias Naive.MapMode "n"|"i"|"t"|"v"|"x"|"o"

---@class Naive.MapOptions
---@field desc? string
---@field buffer? Naive.Document
---@field default? boolean
---@field expr? boolean
---@field remap? boolean
---@field repeat_ms? integer
---@field target? "item"

---@class Naive.Keymap
---@field set fun(mode: Naive.MapMode|Naive.MapMode[], keys: string, action: Naive.Mapping, opts?: Naive.MapOptions)
---@field del fun(mode: Naive.MapMode|Naive.MapMode[], keys: string, opts?: Naive.MapOptions)
---@field hint fun(action: Naive.Mapping): string?
---@field group fun(keys: string, name: string): fun()
---@field groups fun(): table<string, string>

---Directories that hold `lua/`, `doc/` and other plugin files. The directory of init.lua comes first.
---@class Naive.RuntimePath
---@field add fun(path: string) Append an existing directory. Accepts an absolute path or one starting with `~/`. Backends only see directories added while init.lua runs.
---@field list fun(): string[] Directories in search order. Bundled modules come after them and have no directory.
---@field find fun(pattern: string): string[] Existing paths that match in every directory, in search order. `*` matches within one name, as in `doc/*.md`.

---@class Naive.Project
---@field name string
---@field path string
---@field open? boolean
---@field host? string Mounted computer that has it. Nil for the primary.

---@class Naive.Projects
---@field current fun(): string? Where the active session runs.
---@field list (fun(): Naive.Project[])|(fun(done: fun(projects: Naive.Project[]), opts?: {host?: string|boolean})) Open projects first, then every source in `require("naive.projects")`. The primary by default, a mounted computer by name, or true for all of them.
---@field scan (fun(): string[])|(fun(done: fun(paths: string[]), opts?: {host?: string})) Directories directly under the search roots.
---@field open fun(path: string, opts?: {host?: string})

---@class Naive.IncompleteSession
---@field id Naive.SessionId
---@field provider string
---@field updated_at integer
---@field offline boolean

---@class Naive.SessionSetup
---@field state "deferred"|"running"|"failed"
---@field seconds? integer
---@field step? string
---@field error? string

---@class Naive.LatestTurn
---@field index integer Stable turn identifier within this session.
---@field status "queued"|"sending"|"running"|"completed"|"interrupted"|"failed"
---@field requests boolean Whether a request is pending.
---@field progress? string
---@field activity? string
---@field error? string Failure reason.
---@field duration_ms? integer Elapsed milliseconds on completion, when known.
---@field interruptible boolean Whether the backend can interrupt this turn.
---@field items table<string, {id: string, bytes: integer}> Last item of each kind, with its UTF-8 body length in bytes.

---@class Naive.Session
---@field conversation Naive.Conversation
---@field options Naive.SessionOption[] Empty until the backend connects.
---@field draft_resource Naive.Draft
---@field requests Naive.Request[]
---@field native_id? string
---@field id Naive.SessionId
---@field uuid string Stable UUIDv7 across clients and restarts.
---@field host? string Mounted computer that runs it. Nil for the primary.
---@field parent? Naive.SessionId Direct parent in this client.
---@field depth? integer Indentation assigned by the bundled session list.
---@field waiting? boolean Work continues automatically, assigned by the bundled session list.
---@field section? Naive.SessionSection Which one it matches, assigned by the bundled session list.
---@field active boolean
---@field title? string
---@field preview? string
---@field project string Short name of the project.
---@field root string Path of the project. Sessions in different directories can share it.
---@field cwd string Where the agent runs.
---@field provider string
---@field conversation_provider? string Agent that accepted the latest prompt.
---@field previous_conversations? {provider: string, native_id: string}[] Conversations it used before switching agents. It still owns them.
---@field send_failed boolean The last submission failed before acknowledgement.
---@field loaded_turns integer Number of loaded turns, including the active one.
---@field has_older boolean Earlier history is available.
---@field older_failed boolean Reading an earlier page failed.
---@field unseen_turns? integer Turns missed by the selected thread, or nil for a fresh thread.
---@field status Naive.Status
---@field unread boolean
---@field finished boolean
---@field ready boolean Whether the session has its directory.
---@field queued boolean A submitted prompt is waiting for the directory.
---@field setup? Naive.SessionSetup
---@field setup_seconds? integer Elapsed seconds while preparing the directory.
---@field setup_step? string Latest progress reported by the checkout source.
---@field history? "unloaded"|"loading"|"ready"|"failed"
---@field advertised? "queued"|"sending"|"running"|"needs_input"
---@field last_result? "completed"|"interrupted"|"failed"
---@field active_turn? boolean
---@field latest_turn? Naive.LatestTurn Summary of the latest loaded turn, without item bodies.
---@field saved boolean
---@field updated_at integer Unix microseconds of last activity, or zero when unknown.
---@field visited integer Higher for sessions focused more recently. Zero before the first visit.
---@field links table<string, string> Plugin-defined link keys and states.
---@field busy boolean
---@field steerable boolean Another message can join the running turn.
---@field background integer Commands and subagents that the latest turn left running.
---@field context? {used: integer, limit: integer} Tokens in the conversation and in the model's window, once the agent reports them. Absent while a switch to another agent is pending.
---@field has_draft boolean
---@field stage? string Where the session is in your workflow. The bundled sidebar uses `settled`.

---@class Naive.Turn
---@field uuid string Matches SearchHit.turn_uuid and the UUIDs in turn relations.
---@field run integer Stable within this session as older turns are loaded.
---@field structure integer Changes when output may have been replaced.
---@field notice? string
---@field duration_ms? integer Elapsed milliseconds for a finished turn, when known.
---@field accepted boolean The provider acknowledged this prompt.
---@field index integer
---@field prompt string
---@field prompt_item Naive.TranscriptItem Delivery status and origin of the prompt.
---@field status "queued"|"sending"|"working"|"done"|"interrupted"|"error"
---@field progress? string Delivery progress key until the agent confirms the prompt or follow-up.
---@field error? string
---@field items Naive.TurnItem[]
---@field requests? Naive.Request[] Only for a turn in progress.

---What a plugin says about a prompt that it sends. It travels with the prompt,
---so it is still there when the history loads.
---@class Naive.Origin
---@field kind string Such as `my-plugin.build`.
---@field continues? boolean Whether this prompt continues earlier work automatically.
---@field source_turn? string|string[] Turn UUID(s) that started the work this prompt continues.
---@field data? any JSON value.

---@class Naive.TurnItem: Naive.TranscriptItem
---@field offset? integer Number of source bytes omitted.
---@field revision? integer
---@field text? string Always present for messages.

---@class Naive.SessionOption
---@field id string
---@field name string
---@field value string
---@field label string
---@field choices {id: string, label: string, detail: string}[]

---@alias Naive.ActiveSession Naive.Session

---@class Naive.CreateSession
---@field native_id? string Attach an unowned backend conversation to a new child, or to an independent session with cwd and backend.
---@field title? string Initial title.
---@field links? table<string,string> Initial links.
---@field cwd? string Omit with parent to inherit its checkout, agent and options.
---@field host? string Mounted computer that runs it. A child uses the one of its parent.
---@field parent? Naive.SessionId
---@field project? string
---@field backend? string
---@field options? table<string,string> Initial backend choices. They replace the inherited ones without cwd.
---@field prepare? boolean Let `naive.checkouts` choose the directory instead of sharing the parent's.
---@field detached? boolean Inherit from parent without becoming its child. Not with cwd.
---@field background? boolean Leave focus where it is.
---@field prompt? string Send as the first message.
---@field consume? string Clear this exact active parent draft on creation. Not with cwd.

---@class Naive.SearchOptions
---@field sessions? (Naive.SessionId|string)[] Session IDs or UUIDs. An empty list matches nothing.
---@field limit? integer Defaults to 20, capped at 100.
---@field offset? integer Number of matches to skip.

---@class Naive.SearchHit
---@field uuid string Session UUID.
---@field session? Naive.SessionId
---@field turn_uuid string
---@field seq integer
---@field offset integer Number of newer turns when the query ran.
---@field match_in "prompt"|"body"
---@field snippet string
---@field history_complete boolean

---@class Naive.SearchPage
---@field matches Naive.SearchHit[] Most recently active sessions first, newest turns first within each session.
---@field has_more boolean

---@alias Naive.SearchCallback fun(page: Naive.SearchPage?, reason: string?)

---@class Naive.NewTurnRelation
---@field from string Turn UUID.
---@field to string Turn UUID.
---@field kind string Chosen by the plugin, such as `my-plugin.retried`. At most 256 bytes.
---@field data? any JSON value of up to 64 KiB and 64 nested levels. Omit it to keep the data already saved.

---@class Naive.TurnRelation
---@field from_turn_uuid string
---@field from_session_uuid string
---@field from_session? Naive.SessionId Nil when the session is not in this workspace.
---@field to_turn_uuid string
---@field to_session_uuid string
---@field to_session? Naive.SessionId
---@field kind string
---@field data? any
---@field created_at integer Unix milliseconds when the relation was first saved.

---@class Naive.TurnRelationQuery
---@field turns? string[] Turn UUIDs.
---@field sessions? (Naive.SessionId|string)[] Session IDs or UUIDs. Selects all their turns.
---@field direction? "outgoing"|"incoming"|"both" Seen from the selected turns. Defaults to both.
---@field kind? string
---@field limit? integer Defaults to 200 and caps at 500.
---@field offset? integer Relations to skip. Defaults to zero.

---@alias Naive.RelateCallback fun(relation: Naive.TurnRelation?, reason: string?)
---@alias Naive.TurnRelationsCallback fun(relations: Naive.TurnRelation[]?, reason: string?)

---@class Naive.Sessions
---@field events Naive.SessionEvents
---@field before_submit Naive.Hook<Naive.SubmitEvent>
---@field set_checkout fun(provider: {prepare: fun(id: Naive.SessionId, path: string), created?: fun(id: Naive.SessionId, terminal: boolean), on_submit?: fun(id: Naive.SessionId)}): fun()
---@field set_pickers fun(provider: {projects: fun(), new_session: fun()}): fun()
---@field before_prepare Naive.Hook<Naive.PrepareEvent>
---@field before_backend_change Naive.Hook<Naive.BackendChange>
---@field before_enter Naive.Hook<Naive.SessionEnterEvent>
---@field before_delete Naive.Hook<Naive.SessionDeleteEvent>
---@field state fun(session: Naive.Session): Naive.Observable<Naive.SessionState>
---@field search fun(query: string, opts?: Naive.SearchOptions|Naive.SearchCallback, done?: Naive.SearchCallback): Naive.SearchPage?, string?
---@field relate_turns fun(relation: Naive.NewTurnRelation, done?: Naive.RelateCallback): Naive.TurnRelation?, string? Save a directed relation between two saved local turns.
---@field turn_relations fun(query: Naive.TurnRelationQuery, done?: Naive.TurnRelationsCallback): Naive.TurnRelation[]?, string? One page with the relations of the selected turns, oldest first.
---@field edit fun()
---@field alternate fun() Switch to the previously visited session.
---@field list fun(opts?: {writable?: boolean, link_prefix?: string, id?: Naive.SessionId, active?: boolean, uuid?: string}): Naive.Session[] In creation order.
---@field turns fun(id: Naive.SessionId, opts?: {last?: integer, through?: integer, items?: integer, output?: boolean, offsets?: table<integer,table>}): Naive.Turn[]?, string? The latest turns, or why there are none yet. Set items to keep only the latest ones across those turns, and output for the text of tools.
---@field revisions fun(id: Naive.SessionId): integer, integer Current session and history revisions.
---@field revision fun(id: Naive.SessionId): integer Changes with the turns or the state of their history. Use it to avoid reading them in every frame.
---@field prefetch fun(id?: Naive.SessionId) Preload a session after 150 ms, or none. A dialog keeps its own request until it closes.
---@field load fun(id: Naive.SessionId, done?: fun()) Read a saved conversation without focusing it. Runs done even if that fails.
---@field promote fun(id: Naive.SessionId) Remove the link to the parent.
---@field create fun(opts: Naive.CreateSession, done?: fun(session?: Naive.Session, reason?: string)) Calls done with the new session or why it was refused. Run in cwd. Set project to an absolute path when the session belongs to another directory. Set prepare to let `naive.checkouts` assign the working directory.
---@field prepare fun(id: Naive.SessionId) Start the checkout source for a waiting session. Does nothing if already running or ready.
---@field place fun(id: Naive.SessionId, checkout: Naive.Checkout) Finish preparing a session.
---@field move fun(id: Naive.SessionId, opts: {cwd: string, project?: string|boolean, followed?: boolean}, done?: fun(moved: boolean, reason?: string)) Work in another directory from the next turn on. The callback receives true once it does, or false and why not. Keeps the session's project unless project is true (use the resolved cwd) or an absolute path. Open terminals stay where they are. Set followed if its agent is already there.
---@field report fun(id: Naive.SessionId, step: string) Show progress while a session waits for its directory.
---@field fail fun(id: Naive.SessionId, reason: string) Stop preparing. The user can try again.
---@field set_backend fun(name: string, options?: table<string,string>) Choose who answers the next prompt between turns.
---@field incomplete fun(done?: fun(rows: Naive.IncompleteSession[]?, reason: string?)): Naive.IncompleteSession[]?, string? List incomplete local histories in the daemon, skipping missing and unsupported readers detected by backfill.
---@field backfill fun(id: Naive.SessionId, done?: fun(saved: boolean?, reason: string?)): boolean?, string? Archive one page in the daemon. False when deferred, skipped or complete.
---@field sync fun(id: Naive.SessionId, done?: fun(count: integer?, reason: string?)): integer?, string? Append external turns to an idle local conversation. Requires provider history.
---@field load_older fun(id: Naive.SessionId, limit: integer, done?: fun(changed: boolean, more: boolean)): boolean, boolean Wait for an earlier page. Returns whether it loaded and whether more remain.
---@field focus fun(id: Naive.SessionId, opts?: {follow?: boolean}) Set follow to request a live snapshot of an idle thread. Live snapshots require provider history.
---@field set_link fun(id: Naive.SessionId, key: string, state?: string) Omit the state to remove the link.
---@field set_stage fun(id: Naive.SessionId, name?: string) Record a stage, or clear it without a name.
---@field set_title fun(id: Naive.SessionId, title: string): string Rename with a single line of up to 80 characters. Returns the title as stored.
---@field delete fun(id: Naive.SessionId) Delete a session and its local archive. Provider records and project files stay in place.
---@field follow_up fun(id: Naive.SessionId, text: string, opts?: {origin?: Naive.Origin}) Send without changing focus or draft. Requires a loaded, idle conversation.
---@field steer fun(id: Naive.SessionId, text: string, opts?: {origin?: Naive.Origin}) Add to the running turn without changing focus or draft. Requires steerable.
---@field interrupt fun(id?: Naive.SessionId): boolean Whether an interrupt was requested for the active turn of this session, or of the current one.
---@field submit fun(id: Naive.SessionId)
---@field draft fun(id: Naive.SessionId): string
---@field set_draft fun(id: Naive.SessionId, text: string, opts?: {undo?: boolean})
---@field options fun(backend?: string, overrides?: table<string,string>, session?: Naive.SessionId, opts?: {host?: string|false}): Naive.SessionOption[] Preview backend choices, of a mounted computer with host, or read the active session.
---@field connect fun(name: string, opts?: {host?: string|false}) Request a catalog on the active host, a named mount or the primary (false).
---@field set_option fun(id: string, value: string) Applies to the next prompt of the active session.

---Stable handles shared by the session, window, provider and event APIs.
---@alias Naive.ResourceEventName "visible"|"hidden"|"dispose"
---@alias Naive.ResourceListener fun(event: {resource: Naive.Resource})
---@class Naive.Resource
---@field id string Opaque client-local identity.
---@field session? Naive.SessionId Session associated with the resource, if any.
---@field uri string
---@field kind string URI scheme.
---@field on fun(self: Naive.Resource, event: Naive.ResourceEventName, callback: Naive.ResourceListener, opts?: Naive.ListenerOptions): fun()

---@class Naive.WindowResource: Naive.Resource
---@class Naive.Conversation: Naive.WindowResource
---@field kind "conversation"
---@class Naive.Draft: Naive.Resource
---@field kind "draft"
---@class Naive.TerminalResource: Naive.WindowResource
---@field kind "terminal"
---@class Naive.RequestHandle

---@class Naive.Request: Naive.RequestSpec
---@field session Naive.SessionId
---@field turn integer
---@field description string
---@field responding boolean
---@field handle Naive.RequestHandle

---@class Naive.Requests
---@field list fun(): Naive.Request[]
---@field respond fun(item: Naive.Request, action: string, text?: string)
---@field approve fun() Approve the first pending request once.
---@field decline fun()

---@class Naive.Tab
---@field key? string
---@field name string
---@field active boolean

---@class Naive.TabOptions
---@field scope? "root"|"focused" Defaults to the focused pane's nearest tab group. Root selects numbered session windows.

---@alias Naive.DisplayRule fun(request: Naive.PaneRequest): Naive.PanePlacement?

---@class Naive.DisplayOptions
---@field scope? Naive.Lifetime Remove the rule when this scope closes or is replaced.
---@field desc? string Description shown in :events.

---@class Naive.Display
---@field register fun(rule: Naive.DisplayRule, opts?: Naive.DisplayOptions): fun() Newest rule runs first. Return nil to delegate. Call the returned function to unregister early.
---@field remove_context fun() Disable the default right-hand context group for PRs, Goals and local diffs.

---@class Naive.Tabs
---@field tree fun(id?: integer): Naive.PaneTree?
---@field layout Naive.LayoutProvider
---@field install fun(root: Naive.Root, tab: function)
---@field restore fun(id: integer, tree: Naive.PaneTree): Naive.PaneTree
---@field render fun(ctx: Naive.Context, render?: Naive.WindowRenderer, bar?: Naive.Node|false): Naive.Responsive
---@field key fun(id?: integer): string?
---@field workspace fun(ctx: Naive.Context): string, Naive.Conversation
---@field list fun(id_or_opts?: integer|Naive.TabOptions, opts?: Naive.TabOptions): Naive.Tab[]
---@field visible fun(id_or_opts?: integer|Naive.TabOptions, opts?: Naive.TabOptions): boolean
---@field shell_only fun(id: integer): boolean
---@field agent fun()
---@field is_terminal fun(): boolean
---@field current fun(opts?: Naive.TabOptions): integer
---@field count fun(opts?: Naive.TabOptions): integer
---@field toggle_bar fun(opts?: Naive.TabOptions)
---@field select fun(number: integer, opts?: Naive.TabOptions)
---@field last fun(opts?: Naive.TabOptions)
---@field previous fun(opts?: Naive.TabOptions)
---@field next fun(opts?: Naive.TabOptions)
---@field close fun(opts?: Naive.TabOptions)
---@field rename fun(name: string, opts?: Naive.TabOptions)

---@class Naive.TerminalOptions
---@field resource? Naive.TerminalResource
---@field window? boolean Launch a terminal in an independent window.
---@field tab? boolean Alias for window.
---@field fresh? boolean Launch an independent process for a split.
---@field cwd? string
---@field host? string|false Mounted computer that runs it. Defaults to that of the active session. False is the primary.
---@field command? string[] Program followed by arguments. Empty starts the shell.
---@field split? Naive.Split

---@class Naive.Terminal: Naive.TerminalOptions
---@field id integer
---@field cwd string
---@field command string[]
---@field resource Naive.TerminalResource
---@field process? string Name of the foreground program, or nil if the host cannot tell. Reading a new record refreshes it.

---@class Naive.Terminals
---@field bell Naive.Topic<Naive.TerminalEvent>
---@field notification Naive.Topic<Naive.TerminalNotification>
---@field open_requested Naive.Topic<Naive.TerminalOpenEvent>
---@field toggle Naive.Hook<Naive.TerminalToggleEvent>
---@field text fun(resource: Naive.TerminalResource, opts?: {lines?: integer}): string? Trimmed active screen, or nil without a live emulator. Read from an action or picker preview.
---@field close fun(resource: Naive.TerminalResource): boolean Request process shutdown from an action. False for an expired handle.
---@field title fun(resource: Naive.TerminalResource): string? Read the foreground title during text rendering.
---@field list fun(): Naive.Terminal[]
---@field current fun(): Naive.Terminal? The terminal in the focused window.
---@field open fun(opts?: Naive.TerminalOptions)

---@class Naive.ResourceSpec
---@field title? string
---@field render fun(win: Naive.ResourceView): Naive.Node
---@field setup? fun(resource: Naive.WindowResource)
---@field on_close? fun(id: integer, state: table) Runs once per retired window.

---@class Naive.DocumentSpan: Naive.Span
---@field action? string Destination for on_link.
---@field underline? boolean Underline the cells covered by the action.

---@class Naive.DocumentMedia
---@field id? string|integer Nonempty key echoed on every strip in pos.media.
---@field action? string Destination for clicks within the image.
---@field width_px integer Positive pixel width.
---@field height_px integer Positive pixel height.
---@field max_rows integer Visual height limit from 1 to 1000.
---@field max_columns? integer Width limit after the inset, from 1 to 1000. Defaults to 1000.
---@field column? integer Zero-based starting column, clamped to the last available cell.
---@field alt? string Single-line UTF-8 label exported once per media line.

---@class Naive.DocumentLine
---@field background? Naive.Style Highlight behind all display rows of this line.
---@field wrap_words? boolean Override the item wrapping preference.
---@field padding? boolean Reserve one cell on each side of the text when space permits.
---@field media? Naive.DocumentMedia One logical stop at byte zero.
---@field version? string|integer Include export metadata in selection validation.
---@field id string
---@field text? string Supply text, spans or media.
---@field spans? Naive.DocumentSpan[] Concatenated source with inline styles.
---@field prefix? Naive.Span|Naive.Span[] Decoration before the first display row.
---@field continuation? Naive.Span|Naive.Span[] Decoration of independent width on wrapped rows. Defaults to spaces matching the prefix.
---@field fill? Naive.Span One cell repeated across an empty line.
---@field style? Naive.Style

---@alias Naive.MarkdownKind "paragraph"|"heading"|"code"|"quote"|"list"|"table"|"rule"|"html"

---@class Naive.DocumentItem
---@field kind? Naive.MarkdownKind Top-level kind in a Markdown patch.
---@field start_byte? integer Zero-based start in the complete Markdown source.
---@field block? userdata Opaque prepared document item.
---@field by_width? table<integer, Naive.DocumentItem> Alternate presentations keyed by inner reader width.
---@field deferred? integer Number of consecutive unloaded pages represented by this item.
---@field gap? integer Empty display rows above the item.
---@field padding_top? integer Decorated rows before the first line.
---@field virt_lines? {above?: Naive.Span[][], below?: Naive.Span[][]} Decorative rows inside the padding on either or both sides of the item.
---@field padding_bottom? integer Decorated rows after the last line.
---@field line_count? integer Number of logical lines in a prepared item.
---@field expanded? Naive.Span[] Open header replacing the closed header and its preview lines.
---@field resolve? fun(): Naive.DocumentItem Supply the item lazily with the same ID and parent.
---@field end_byte? integer Exclusive source byte after a prepared Markdown block.
---@field code? boolean Whether a prepared Markdown block is code.
---@field id string
---@field lines? Naive.DocumentLine[] Supply lines or markdown_table.
---@field media? Naive.MarkdownMedia[] Previews inside markdown_table.
---@field markdown_table? string One Markdown table. Row IDs start at "1". Tabs separate cells in each logical line.
---@field parent? string ID of an earlier item.
---@field folded? boolean Initial fold state in each reader.
---@field foldable? boolean Set false to disable folding this item.
---@field wrap_words? boolean Prefer breaks after spaces.
---@field marker? {open: Naive.Span, closed?: Naive.Span, leaf?: Naive.Span}
---@field preview? Naive.Span Suffix on a folded one-row preview.

---@class Naive.DocumentPatch
---@field unmatched_media? table<string|integer, boolean> Markdown media IDs with no match in the full input so far. Omitted when empty.
---@field updated? Naive.DocumentItem[]
---@field removed? string[]
---@field moved? {id: string, index?: integer}[]
---@field inserted? {item: Naive.DocumentItem, index?: integer}[]

---@class Naive.Document
---@field decorate fun(self: Naive.Document, name: string, render: Naive.DocumentDecorator|nil, opts?: {priority?: integer}) Set or remove a named provider across all readers. Additive fields concatenate in priority order; scalar fields let higher priorities win.
---@field patch fun(self: Naive.Document, base_rev: integer, ops: Naive.DocumentPatch): integer?
---@field key string
---@field resource Naive.WindowResource
---@field revision integer
---@field replace fun(self: Naive.Document, items: Naive.DocumentItem[]): integer

---@class Naive.DocumentPosition
---@field item string
---@field line string
---@field byte integer Zero-based byte at a grapheme boundary in the logical line.
---@field source_byte? integer Original zero-based Markdown byte (message-relative for streams) on a table character.

---@class Naive.DocumentTarget: Naive.DocumentPosition
---@field revision integer

---@class Naive.DocumentReader
---@field load fun(self: Naive.DocumentReader, item: string, offset?: integer, count?: integer) Resolve pages before computing positions for a mapping.
---@field next_item fun(self: Naive.DocumentReader, pos: Naive.DocumentPosition, count: integer): Naive.DocumentPosition?
---@field item_bounds fun(self: Naive.DocumentReader, item: string, count: integer): Naive.DocumentPosition?, Naive.DocumentPosition?
---@field slice fun(self: Naive.DocumentReader, first: Naive.DocumentPosition, last: Naive.DocumentPosition): string
---@field link fun(self: Naive.DocumentReader, pos?: Naive.DocumentPosition): string? Action destination at pos, or at the cursor.
---@field line fun(self: Naive.DocumentReader, pos?: Naive.DocumentPosition): string? Logical line text at pos, or at the cursor.
---@field advance_bytes fun(self: Naive.DocumentReader, pos: Naive.DocumentPosition, bytes: integer): Naive.DocumentPosition?
---@field find fun(self: Naive.DocumentReader, query: string, opts?: Naive.FindOptions): Naive.DocumentMatch? Search visible content without moving.

---@class Naive.FindOptions
---@field from? Naive.DocumentPosition|Naive.RestoredPosition Defaults to the cursor. A match there comes last.
---@field backward? boolean
---@field count? integer Take the nth match.
---@field wrap? boolean Continue past the ends. Defaults to true.
---@field case? "smart"|"ignore"|"match" Smart ignores case unless the query has an uppercase letter.

---@class Naive.DocumentMatch: Naive.DocumentPosition
---@field end_byte integer Exclusive end in the same line. Equal to `byte` on a media label.
---@field wrapped boolean The search passed an end of the document.

---@class Naive.HighlightOptions
---@field case? "smart"|"ignore"|"match"
---@field style? Naive.Style Defaults to `search`. The match at the cursor adds `.current`.
---@field keep? boolean Stay on when the cursor moves.

---@class Naive.SavedView Opaque.

---@class Naive.RestoredPosition: Naive.DocumentPosition
---@field gap? "before"|"after" The saved line is gone. It was before or after this one.

---@class Naive.ReaderId Opaque. Unique to a reader until its mount goes away.

---@class Naive.ReaderActions
---@field id Naive.ReaderId
---@field follow fun(self: Naive.ReaderActions, enabled?: boolean): boolean
---@field open_link fun(self: Naive.ReaderActions, pos?: Naive.DocumentPosition): boolean Invoke the document's on_link handler at pos, or at the cursor.
---@field jump fun(self: Naive.ReaderActions, item: string) Move to the start of an item on the next mount.
---@field move fun(self: Naive.ReaderActions, pos: Naive.DocumentPosition, opts?: {extend?: boolean, center?: boolean}) Extend keeps the selection. Center applies when the row is offscreen.
---@field highlight fun(self: Naive.ReaderActions, query?: string, opts?: Naive.HighlightOptions) Mark the matches of a query, or nil to clear them.
---@field save fun(self: Naive.ReaderActions): Naive.SavedView
---@field restore fun(self: Naive.ReaderActions, saved: Naive.SavedView): Naive.RestoredPosition? Return the saved cursor, or the line next to it if its own is gone.
---@field copy fun(self: Naive.ReaderActions): string? Visual selection using its copy policy. Nil when unavailable or stale.
---@field select fun(self: Naive.ReaderActions, range: table)
---@field reveal fun(self: Naive.ReaderActions, pos: Naive.DocumentPosition)
---@field folded fun(self: Naive.ReaderActions, item: string): boolean
---@field fold fun(self: Naive.ReaderActions, item: string, closed: boolean)

---@class Naive.OperatorSnapshot
---@field text string
---@field source string
---@field range {start: integer, ["end"]: integer} Zero-based, half-open byte offsets.
---@field count integer
---@field count_given boolean
---@field register? string
---@field kind "character"|"line"|"block"
---@field revision integer
---@field buffer? Naive.Document

---@class Naive.RangeSource
---@field buffer Naive.Document
---@field revision integer
---@field first Naive.DocumentPosition
---@field last Naive.DocumentPosition
---@field shape "character"|"line"|"block"
---@field text string Plain text of the range.
---@field lines {item: string, line: string, text: string}[] Whole logical lines that the range touches.

---@class Naive.RangeOptions
---@field export fun(source: Naive.RangeSource): string? Text for a yank or an operator. Anything but valid UTF-8 text cancels it.
---@field validate? fun(source: Naive.RangeSource): boolean? Runs before the export. Anything but true cancels.

---@class Naive.DocumentAction
---@field column? integer Panel column for a click.
---@field selection? {anchor: Naive.DocumentPosition, head: Naive.DocumentPosition, shape: string}
---@field reader Naive.ReaderActions
---@field document Naive.DocumentReader
---@field buffer Naive.Document
---@field key string Qualified mount key for `naive.ui.document_action` and `document_row`.
---@field cursor? Naive.DocumentPosition
---@field anchor? Naive.DocumentPosition
---@field top? Naive.DocumentPosition
---@field revision integer
---@field count integer
---@field count_given boolean
---@field mode "n"|"x"|"o"
---@field register? string
---@field motion fun(self: Naive.DocumentAction, to: Naive.DocumentPosition, shape: string, rule: string): table
---@field range fun(self: Naive.DocumentAction, first: Naive.DocumentPosition, last: Naive.DocumentPosition, shape: string, rule: string, opts?: Naive.RangeOptions): table
---@field operator string|fun(self: Naive.DocumentAction, run: fun(value: Naive.OperatorSnapshot), opts?: {default?: string}): table
---@field no_target fun(self: Naive.DocumentAction): table
---@field handled fun(self: Naive.DocumentAction): table
---@field host integer|"root"
---@field window? Naive.Window
---@field mount string
---@field target? Naive.DocumentTarget
---@field shape? "character"|"line"|"block" Present during visual selection.

---@class Naive.MarkdownStream
---@field resize fun(self: Naive.MarkdownStream, width: integer, extra?: integer[]) Queue reflow at a positive column count.
---@field append fun(self: Naive.MarkdownStream, text: string, actions?: Naive.TranscriptAction[], offset?: integer) Queue a UTF-8 delta.
---@field poll fun(self: Naive.MarkdownStream, index?: integer): Naive.DocumentPatch?, boolean Returns the next patch and whether all queued input has been processed.
---@field close fun(self: Naive.MarkdownStream) Discard pending work.

---@class Naive.Buffers
---@field after_setup fun(run: fun(buf: Naive.Document)): fun() Run once per existing and future buffer after the owner finishes setting it up.
---@field prepare_item fun(item: Naive.DocumentItem): Naive.DocumentItem Validate and snapshot an eager item before publication.
---@field markdown fun(opts: {prefix: string, width: integer, media?: Naive.MarkdownMedia[], gap?: integer, parent?: string, defer_layout?: boolean, disable_links?: boolean}): Naive.MarkdownStream
---@field markdown_blocks fun(text: string, opts: {prefix: string, width: integer, media?: Naive.MarkdownMedia[], gap?: integer, parent?: string, disable_links?: boolean, actions?: Naive.TranscriptAction[]}): Naive.DocumentPatch
---@field get_or_create fun(resource: Naive.WindowResource, key: string): Naive.Document

---@class Naive.Placement
---@field float? boolean
---@field maximized? boolean
---@field split? Naive.Split

---@class Naive.OpenWindow: Naive.Placement
---@field tab? boolean
---@field replace? integer ID of a visible window.
---@field reuse? boolean Reveal an existing view before attempting placement.
---@field state? table Initial state for a new window.

---@class Naive.ResourceProvider
---@field open fun(uri: string): Naive.ResourceSpec|Naive.Resource|nil
---@field render? fun(win: Naive.ResourceView): Naive.Node
---@field title? string|fun(resource: Naive.Resource): string
---@field save? fun(state: table): any Return a small non-secret JSON value, or nil to skip.
---@field restore? fun(uri: string, saved: any): Naive.OpenWindow? Return nil to skip.

---@class Naive.NamedResource
---@field uri string
---@field scope? "session"|"client"
---@field title? string
---@field render? fun(win: Naive.ResourceView): Naive.Node Omit to use the registered provider.
---@field setup? fun(resource: Naive.WindowResource)
---@field on_close? fun(id: integer, state: table)

---@class Naive.Resources
---@field visibility fun(resource: Naive.Resource): Naive.Observable<boolean>
---@field scope fun(resource: Naive.Resource): Naive.Lifetime
---@field get_or_create fun(spec: Naive.NamedResource): Naive.Resource
---@field register fun(scheme: string, provider: Naive.ResourceProvider): fun()
---@field states fun(resource: Naive.Resource): table<integer, table> Window ID to live state.
---@field visible fun(resource: Naive.Resource): boolean
---@field on fun(resource: Naive.Resource, event: Naive.ResourceEventName, callback: Naive.ResourceListener, opts?: Naive.ListenerOptions): fun()
---@field create fun(spec: Naive.ResourceSpec): Naive.WindowResource
---@field title fun(resource: Naive.Resource): string?

---@class Naive.Window
---@field width? integer Last mounted width.
---@field height? integer Last mounted height.
---@field primary? Naive.Document
---@field floating boolean
---@field id integer
---@field resource Naive.WindowResource
---@field focused boolean
---@field visible boolean
---@field group string
---@field tab_group? string Named tab group in the active layout.
---@field independent boolean Whether the group has its own tab in the default layout.
---@field uri string
---@field state table Local state for this window.
---@field following? boolean
---@field zoomed? boolean True for the zoomed leaf in the bundled Lua tree.
---@field cursor? integer
---@field anchor_item? integer Zero for the prompt, one-based for source items.
---@field anchor_key? string Key of the block at the anchor, if a plugin added it.
---@field saved_turn? integer One-based turn at the top of a saved reading position.
---@field anchor_turn? integer
---@field selection_start? integer

---@class Naive.SessionEnterEvent: Naive.SessionEntry
---@field start? boolean|string[] Set false to stay idle, true/nil to connect, or an argv list to launch a program.
---@field cancelled? boolean

---@class Naive.SessionDeleteEvent
---@field session_id Naive.SessionId
---@field release string[] Window group keys to release.
---@field cancelled? boolean

---@class Naive.WindowSplitEvent
---@field key string
---@field candidate? string
---@field handled boolean
---@field cancelled? boolean

---@class Naive.WindowOpenEvent
---@field session integer
---@field key string
---@field startup boolean
---@field target? string
---@field direction? Naive.Split
---@field cancelled? boolean

---@class Naive.WindowCloseEvent
---@field session integer
---@field key string
---@field cancelled? boolean

---@class Naive.TerminalToggleEvent
---@field session_id integer
---@field cancelled? boolean

---@class Naive.SessionEntry
---@field id integer
---@field parent? integer
---@field saved boolean
---@field turns integer
---@field has_draft boolean
---@field backend? string

---@alias Naive.Direction "left"|"down"|"up"|"right"
---@alias Naive.ScrollStep "up"|"down"|"half_up"|"half_down"|"page_up"|"page_down"|"top"|"bottom"

---What the user sees in the last frame, including the sidebar and the prompt.
---@class Naive.Panels
---@field current fun(): {title: string, terminal_id?: integer}?
---@field focus fun(direction: Naive.Direction): boolean Move to the closest panel, before other changes in the same action. Returns false and stays without one.
---@field neighbor fun(direction: Naive.Direction): boolean Whether there is a panel on that side.
---@field insert fun() Enter insert or terminal mode on the focused panel, or focus the prompt.
---@field normal fun() Return to normal mode.
---@field scroll fun(step: Naive.ScrollStep) Scroll the focused document, terminal or scrollable text panel.
---@field toggle_fold fun() Toggle the fold at the cursor in the focused document.

---@class Naive.LayoutView
---@field key? string Required when tracking or encoding the view.
---@field resource Naive.WindowResource
---@field initial? table
---@field primary? Naive.Document

---@alias Naive.DecodeView fun(token: table): Naive.LayoutView?, (fun(id: integer))?

---@class Naive.LayoutProvider
---@field name? string Stable identifier for restart.
---@field open? fun(resource: Naive.WindowResource, opts: Naive.OpenWindow, primary?: Naive.Document): boolean
---@field close? fun(win: Naive.Window): boolean
---@field place? fun(win: Naive.Window, mode: "right"|"down"|"tab"|"float"|"maximized"): boolean?
---@field action? fun(action: "swap"|"zoom", moving?: Naive.Direction): boolean
---@field reveal? fun(win: Naive.Window)
---@field decorate? fun(win: Naive.Window|Naive.WindowLeaf)
---@field destination? fun(resource: Naive.WindowResource): string?
---@field compose? Naive.Root
---@field save? fun(session: Naive.Session, encode: fun(view: Naive.LayoutView): table): table?
---@field restore? fun(session: Naive.Session, data: table, decode: Naive.DecodeView)

---@class Naive.Windows
---@field reading fun(win: Naive.Window, height?: integer)
---@field track fun(spec: Naive.LayoutView, validate?: fun(resource: Naive.WindowResource))
---@field untrack fun(spec: Naive.LayoutView)
---@field opened Naive.Topic<{ session: integer, key: string, startup: boolean }>
---@field closed Naive.Topic<{ session: integer, key: string }>
---@field open fun(resource: Naive.WindowResource|Naive.Document, opts?: Naive.OpenWindow)
---@field place fun(id: integer, opts: Naive.Placement)
---@field move fun(mode: "right"|"down"|"tab"|"float") Reposition the focused workspace window.
---@field set_resource fun(id: integer, resource: Naive.WindowResource|Naive.Document, state?: table) Rebind a window without changing its ID or taking focus.
---@field list fun(): Naive.Window[] All leaves in this client, including hidden tabs.
---@field get fun(id: integer): Naive.Window?
---@field find fun(filter: {resource?: Naive.WindowResource, primary?: Naive.Document, uri?: string, group?: string, visible?: boolean}): Naive.Window?
---@field focus fun(id: integer)
---@field on_reveal fun(callback: fun(win: Naive.Window)): function?
---@field visible fun(id: integer): boolean
---@field resource fun(key: string): Naive.WindowResource? Current resource of the single window mounted at this key.
---@field before_split Naive.Hook<Naive.WindowSplitEvent> Accept a terminal split or identify a reusable window in the same tree.
---@field split_size fun(key: string): number?, string?
---@field open_group Naive.Hook<Naive.WindowOpenEvent>
---@field close_group Naive.Hook<Naive.WindowCloseEvent>
---@field session fun(): integer Focused session ID, zero on Home.
---@field focus_group fun(key: string) Restore focus on the next composition if mounted.
---@field release_split fun(key: string) Forget the size of a workspace split.
---@field release fun(key: string)
---@field current fun(): Naive.Window?
---@field split fun(direction: Naive.Split)
---@field resize fun(amount: integer)
---@field in_layout_split fun(): boolean
---@field resize_cells fun(direction: Naive.Direction, cells: integer) Move the nearest divider on this axis.
---@field close fun(id?: integer)
---@field swap fun()
---@field zoom fun()
---@field previous_turn fun()
---@field next_turn fun()
---@field select_turn fun()
---@field set_turn fun(cursor: integer, selection?: integer)

---@class Naive.Backends
---@field options_ready Naive.Observable<table<string, boolean>>
---@field options_changed Naive.Stream<string> Backend name on every catalog publication, including the first.
---@field register fun(id: string, module: string)
---@field list fun(host?: string): string[] Registered IDs in alphabetical order.
---@field setup fun(id: string, options: table<string, string|boolean>) Session choice defaults and boolean connection flags. The ID "*" covers every backend.

---@class Naive.ProcessOptions
---@field foreground? boolean Give the local terminal to this command until it exits.
---@field service? boolean Background daemon process that does not block stop or restart.
---@field cwd? string Defaults to the current project.
---@field env? table<string, string> Added to the inherited environment.
---@field stdin_path? string Regular file relative to cwd or absolute. Mutually exclusive with stdin.
---@field stdin? string|true Write text once or use true with an exit callback to allow multiple writes.
---@field timeout? integer Milliseconds.
---@field binary? boolean Preserve raw stdout bytes. With on_stdout, receive them as they arrive.
---@field on_stdout? fun(output: string[]|string) Receive lines, or raw bytes with binary. The result leaves them out.
---@field on_stderr? fun(lines: string[])

---@class Naive.ProcessResult
---@field code? integer Absent when a signal ended the process or it never started.
---@field signal? integer
---@field stdout string
---@field stderr string
---@field error? string Why Naive could not start the process or had to stop it.

---@class Naive.Process
---@field id integer
---@field writable boolean Whether the process was started with stdin = true.
---@field write fun(self: Naive.Process, text: string) Queue bytes as-is, without adding a newline.
---@field close_stdin fun(self: Naive.Process) Send EOF after all queued writes.
---@field kill fun(self: Naive.Process) Stop it with its descendants. `on_exit` still runs.

---Set either `path` or `port`.
---@class Naive.Address
---@field host? string Name or IP. Defaults to 127.0.0.1.
---@field port? integer Zero lets the system choose when listening or opening a UDP socket.
---@field path? string Absolute path of a Unix socket.

---@class Naive.SocketHandlers
---@field on_data? fun(data: string) Bytes in order, split anywhere.
---@field on_end? fun() The other side sends nothing more. Without it, the socket closes after its queued writes.
---@field on_close? fun(reason?: string) Runs once, with a reason after a failure.

---@class Naive.ConnectOptions: Naive.SocketHandlers
---@field on_open? fun(address: Naive.Address)
---@field timeout? integer Milliseconds to connect. Defaults to 10000.
---@field tls? boolean Encrypt the connection and check the server's certificate. Needs a host and a port.

---@class Naive.ListenOptions
---@field on_connection fun(socket: Naive.Socket): Naive.SocketHandlers? Return handlers to start reading, or nil to refuse it.
---@field on_open? fun(address: Naive.Address) Listening, with the port that the system chose.
---@field on_close? fun(reason?: string)

---@class Naive.Listener
---@field id integer
---@field close fun(self: Naive.Listener) Refuse new connections. Accepted ones stay open.

---@class Naive.Socket
---@field id integer
---@field write fun(self: Naive.Socket, data: string) Queue bytes, even before it opens.
---@field close fun(self: Naive.Socket) Send what is queued, then close.

---@class Naive.RequestOptions
---@field method? string Defaults to POST with a body and to GET without one.
---@field headers? table<string, string|number>
---@field body? string Bytes to send as they are.
---@field timeout? integer Milliseconds for the whole request, or until the response starts with `on_data`. Defaults to 30000.
---@field max_bytes? integer Fail on a larger body. Defaults to 16 MiB. Not used with `on_data`.
---@field redirect? boolean Follow up to 10 redirects. Defaults to true.
---@field on_data? fun(data: string, response: Naive.Response) Receive the body as it arrives, split anywhere.

---@class Naive.Response
---@field status? integer Nil if no response arrived. A status such as 404 is not an error.
---@field url? string Final address, after redirects.
---@field headers table<string, string> Names in lowercase. Repeated headers are joined with ", ".
---@field body? string Empty with `on_data` or after an error. Nil inside `on_data`.
---@field error? string Why the request failed, without its address.

---@class Naive.HttpRequest
---@field id integer
---@field cancel fun(self: Naive.HttpRequest) Stop it. `done` still runs, with an error.

---@class Naive.UdpOptions
---@field on_open? fun(address: Naive.Address) Ready, with the port that the system chose.
---@field on_message? fun(data: string, from: Naive.Address) One whole datagram and who sent it.
---@field on_error? fun(reason: string) A datagram could not be sent or received. The socket stays open.
---@field on_close? fun(reason?: string)
---@field broadcast? boolean Allow sending to a broadcast address.

---@class Naive.Datagrams
---@field id integer
---@field send fun(self: Naive.Datagrams, data: string, to: Naive.Address) Queue one datagram, even before it opens.
---@field close fun(self: Naive.Datagrams) Send what is queued, then close.

---@class Naive.Net
---@field connect fun(address: Naive.Address, handlers: Naive.ConnectOptions): Naive.Socket
---@field listen fun(address: Naive.Address, handlers: Naive.ListenOptions): Naive.Listener
---@field request fun(url: string, opts?: Naive.RequestOptions, done?: fun(response: Naive.Response)): Naive.Response|Naive.HttpRequest Wait for the response, or return at once with `done`.
---@field udp fun(address: Naive.Address, handlers: Naive.UdpOptions): Naive.Datagrams

---@class Naive.Strings
---@field lower fun(text: string): string
---@field width fun(text: string): integer Terminal cells.
---@field truncate fun(text: string, width: integer, from?: "start"|"end"): string Cut the end by default.

---@class Naive.AskOptions
---@field prompt string
---@field input? unknown JSON-compatible data, kept apart from the instructions.
---@field schema? table|string JSON Schema of an object, or its JSON text to keep the order of its properties. Without one, the answer is text.
---@field agent? string Defaults to `naive.agent.default()`.
---@field model? string Needs `agent`.
---@field timeout? integer Milliseconds.

---@class Naive.AgentContext
---@field session Naive.SessionId
---@field cwd string
---@field project string
---@field root string
---@field backend string
---@field model? string
---@field links table<string, string>
---@field tools table<string, boolean>

---@class Naive.ToolAnnotations
---@field title? string Human-readable title shown by MCP clients.
---@field read_only? boolean True when the tool does not modify state (sent as MCP readOnlyHint).
---@field destructive? boolean True when updates may be destructive (sent as MCP destructiveHint).
---@field idempotent? boolean True when repeating a call has no extra effect (sent as MCP idempotentHint).
---@field open_world? boolean True when the tool interacts with external entities (sent as MCP openWorldHint).

---@class Naive.Tool
---@field cwd? string Restrict the tool to one absolute session directory.
---@field program? string Fixed absolute executable. Requires cwd and a run callback returning argument strings.
---@field description string
---@field annotations? Naive.ToolAnnotations MCP tool annotations.
---@field input_schema? table JSON Schema for the tool arguments.
---@field instructions? string|fun(ctx: Naive.AgentContext): string?
---@field run fun(ctx: Naive.AgentContext, args: table): unknown

---@class Naive.Skill
---@field name string
---@field description? string Absent when there is a problem.
---@field path string Absolute path of its SKILL.md.
---@field dir string The folder of the skill.
---@field problem? string Why agents do not see it.

---@class Naive.Observable<T>
---@field get fun(self: Naive.Observable<T>): T

---@class Naive.Atom<T>: Naive.Observable<T>
---@field set fun(self: Naive.Atom<T>, value: T)
---@field update fun(self: Naive.Atom<T>, fn: fun(value: T): T)

---@class Naive.WatchOptions
---@field name? string Label for a described scope watch.
---@field desc? string Show this scope watch in :events.
---@field immediate? boolean
---@field equals? fun(previous: any, next: any): boolean

---@alias Naive.Source Naive.Observable<any>|(fun(): any)

---@class Naive.State
---@field atom fun(initial: any, opts?: {equals?: function}): Naive.Atom<any>
---@field computed fun(fn: function, opts?: {equals?: function}): Naive.Observable<any>
---@field shallow_equal fun(a: any, b: any): boolean
---@field effect fun(fn: fun(): function?): fun()
---@field watch fun(source: Naive.Source, fn: function, opts?: Naive.WatchOptions): fun()
---@field batch fun(fn: function): any ...

---@class Naive.SessionEvents
---@field created Naive.Topic<Naive.SessionEvent>
---@field started Naive.Topic<Naive.StartEvent>
---@field finished Naive.Topic<Naive.FinishEvent>
---@field synced Naive.Topic<Naive.SessionEvent>
---@field moved Naive.Topic<Naive.MoveEvent>
---@field directory_requested Naive.Topic<Naive.DirectoryEvent>
---@field signal Naive.Topic<Naive.SignalEvent>
---@field request Naive.Topic<Naive.RequestEvent>
---@field idle Naive.Topic<Naive.IdleEvent>
---@field deleted Naive.Topic<{ session_id: Naive.SessionId }>

---@class Naive.Hook<T>
---@field add fun(self: Naive.Hook<T>, fn: fun(event: T), opts?: Naive.ListenerOptions): fun()
---@field run fun(self: Naive.Hook<T>, event: T): T
---@field has fun(self: Naive.Hook<T>): boolean

---@class Naive.Hooks
---@field new fun(opts?: { name?: string, reverse?: boolean }): Naive.Hook<any>

---@class Naive.JumpHook: Naive.Hook<Naive.JumpEvent>
---@overload fun(loc: Naive.Location): boolean

---@class Naive.Stream<T>
---@field on fun(self: Naive.Stream<T>, fn: fun(value: T), opts?: Naive.ListenerOptions): fun()
---@field next fun(self: Naive.Stream<T>, predicate?: fun(value: T): boolean): T
---@field filter fun(self: Naive.Stream<T>, predicate: fun(value: T): boolean): Naive.Stream<T>
---@field debounce fun(self: Naive.Stream<T>, ms: integer): Naive.Stream<T>

---@class Naive.Topic<T>: Naive.Stream<T>
---@field emit fun(self: Naive.Topic<T>, value: T)

---@class Naive.Streams
---@field new fun(opts?: { name?: string, deferred?: boolean }): Naive.Topic<any>

---@class Naive.Lifetime
---@field muted boolean
---@field closed boolean
---@field spawn fun(self: Naive.Lifetime, fn: function): Naive.Task?
---@field latest fun(self: Naive.Lifetime, source: Naive.Source|Naive.Stream<any>, fn: function, opts?: Naive.WatchOptions): fun()
---@field hook fun(self: Naive.Lifetime, target: Naive.Hook<any>, fn: function, opts?: Naive.ListenerOptions): fun()
---@field on fun(self: Naive.Lifetime, target: Naive.Hook<any>|Naive.Stream<any>, fn: function, opts?: Naive.ListenerOptions): fun()
---@field effect fun(self: Naive.Lifetime, fn: function): fun()
---@field watch fun(self: Naive.Lifetime, source: Naive.Source, fn: function, opts?: Naive.WatchOptions): fun()
---@field defer fun(self: Naive.Lifetime, fn: function): fun()
---@field child fun(self: Naive.Lifetime): Naive.Lifetime
---@field close fun(self: Naive.Lifetime)
---@field clear fun(self: Naive.Lifetime)

---@class Naive.WorkspaceState
---@field storage_ready Naive.Observable<boolean>
---@field started Naive.Observable<boolean>
---@field daemon_ready Naive.Observable<boolean>
---@field attached Naive.Observable<boolean>
---@field focused Naive.Observable<boolean>
---@field active_session Naive.Observable<Naive.SessionId?>

---@class Naive.SessionState
---@field id Naive.SessionId
---@field uuid string
---@field host? string
---@field cwd string
---@field ready boolean
---@field provider string
---@field conversation_provider? string
---@field status Naive.Status
---@field busy boolean
---@field background integer
---@field visited integer
---@field revision integer Advances on submit, start, backend change and finish.

---@class Naive.Task
---@field join fun(self: Naive.Task): any ... Wait for the result or raise the task error.
---@field cancel fun(self: Naive.Task) Stop a suspended task.

---@class Naive.Tasks
---@field is_cancelled fun(err: any): boolean
---@field timeout fun(ms: integer, fn: function): any ...
---@field retry fun(opts: {times?: integer, delay?: integer|(fun(attempt: integer, err: any): integer), when?: fun(err: any): boolean}, fn: function): any ...
---@field every fun(ms: integer|(fun(): integer), fn: fun(): integer?)
---@field spawn fun(fn: function): Naive.Task Start immediately and return a handle.
---@field all fun(tasks: function[]): any ... Return each first result in input order.
---@field race fun(tasks: function[]): any ... Return the first completion and cancel the rest.
---@field wait fun(start: fun(done: function): function?): any ... Adapt a callback with optional cancellation.

---@class Naive.ListenerOptions
---@field once? boolean Run only on the first emission.
---@field desc? string Description shown in :events.

---@class Naive.TerminalOpenEvent
---@field session_id integer Session requesting the terminal, or zero on Home.

---@class Naive.EventTerminal: Naive.Terminal
---@field visible boolean Shown in the current layout.
---@field focused boolean Has the keyboard in an active window.

---@class Naive.TerminalEvent
---@field terminal Naive.EventTerminal

---@class Naive.TerminalNotification: Naive.TerminalEvent
---@field title string Empty when the program sent only a body.
---@field body string

---@class Naive.Register
---@field text string
---@field kind? string `character`, `line`, `block` or the name of an object. `character` by default.
---@field session? integer
---@field [string] any

---@class Naive.Registers
---@field put Naive.Hook<Naive.PutEvent>
---@field yank Naive.Topic<Naive.YankEvent>
---@field get fun(name?: string): Naive.Register? Copy of a register from `a` to `z`. The unnamed one by default.
---@field set fun(value: Naive.Register, name?: string) Store a copy in the unnamed register and an optional named one.

---@class Naive.YankEvent
---@field text string
---@field kind string
---@field register? string Nil for the unnamed register.
---@field partial boolean A folded preview hid part of the text.
---@field session integer
---@field buffer? Naive.Document Absent outside documents.

---@class Naive.PutEvent
---@field value? Naive.Register Nil for an empty register.
---@field register? string
---@field before boolean
---@field count integer
---@field session integer
---@field buffer Naive.Document
---@field cancelled? boolean Skip the remaining listeners and the rest of the mapping.

---@class Naive.JumpEvent
---@field location Naive.Location Origin location recorded before moving elsewhere.
---@field cancelled? boolean Stop remaining listeners.

---@class Naive.Locations
---@field current fun(opts?: {session?: Naive.Session, window?: Naive.Window, doc?: table, tab?: string|false, ctx?: Naive.DocumentAction}): Naive.Location?
---@field same fun(a?: Naive.Location, b?: Naive.Location): boolean
---@field valid fun(loc?: Naive.Location): boolean
---@field describe fun(loc: Naive.Location, session?: Naive.Session, win?: Naive.Window): string, string?
---@field mark fun(loc?: Naive.Location): boolean Dispatch a `jump` event with this origin (or the current location).
---@field jump Naive.JumpHook Navigate to a location without triggering re-entrant `jump` events.
---@field navigating fun(): boolean Whether `jump` is currently restoring a saved location.

---@class Naive.SelectionEvent
---@field text string Wrapped rows are joined and line numbers are left out.

---@class Naive.SessionEvent
---@field session Naive.Session

---@class Naive.RequestEvent
---@field session Naive.Session Snapshot when the request arrived.
---@field request_id string

---@class Naive.StartEvent
---@field session Naive.Session Snapshot when the agent accepted the prompt.
---@field turn_uuid string The accepted turn. The session can be in a later one when the listener runs.
---@field untitled boolean The session had no title, and Naive took one from this prompt.

---@class Naive.FinishEvent
---@field session Naive.Session Snapshot when the turn ended.
---@field turn_uuid string The turn that ended. The session can be in a later one when the listener runs.
---@field outcome Naive.Outcome

---@class Naive.IdleEvent: Naive.FinishEvent
---@field turn_uuid? string Nil when an older daemon reports the turn.
---@field delegated boolean Another session was waiting for this turn.
---@field announce boolean Whether the bundled sounds and notifications should announce this result.

---@class Naive.MergeEvent
---@field session Naive.Session
---@field urls string[] Pull requests that changed from open to merged.

---@class Naive.SubmitEvent: Naive.SessionEvent
---@field text string Outgoing user message.
---@field context? string Extra text framed separately from the prompt.
---@field resume? boolean Resume the selected agent's previous thread on a switch, or set false to start a fresh thread.
---@field cancelled? boolean Stop the submission.

---@class Naive.PrepareEvent: Naive.SessionEvent
---@field source Naive.CheckoutSource Replace it to choose the directory of this session.

---@class Naive.SignalEvent: Naive.SessionEvent
---@field data table

---@class Naive.DirectoryEvent: Naive.SessionEvent
---@field cwd string Where the agent says that it works.

---@class Naive.MoveEvent: Naive.SessionEvent
---@field from string Previous directory.
---@field from_root string Previous project root.
---@field followed boolean Whether the agent was already there.

---@class Naive.BackendEvent: Naive.SessionEvent
---@field from string

---@class Naive.BackendChange: Naive.BackendEvent
---@field to string
---@field remember? boolean Save and restore per-agent settings.
---@field cancelled? boolean Keep the current agent.

---@class Naive.AgentLabel: Naive.SessionEvent
---@field label string

---@class Naive.DraftOptions
---@field conceallevel 0|1
---@field concealcursor ""|"n"|"i"|"ni"

---@class Naive.BufferOptions: Naive.DraftOptions
---@field [integer] Naive.DraftOptions

---@class Naive.Host
---@field role "daemon"|"client"|"combined" Which side of the workspace this Lua state is. A single process is both.
---@field on_daemon fun(fn: fun(): ...): ... Run now if this side has the sessions, agents and tools. Otherwise do nothing.
---@field on_client fun(fn: fun(): ...): ... Run now if this side has a screen and a keyboard. Otherwise do nothing.
---@field bridge Naive.Bridge Messages between the daemon and its clients.
---@field hosts Naive.Hosts The computers in this workspace. Not available in the daemon.
---@field host Naive.HostServices Files and programs of the computer where the sessions run.
---@field defaults {setup: fun(opts?: Naive.Components)} The bundled layout. Loaded on first use.
---@field checkouts table Where new sessions run. The same table as `require("naive.checkouts")`.
---@field schedules table The same table as `require("naive.schedules")`.
---@field o Naive.DraftOptions Global defaults for modal drafts.
---@field bo Naive.BufferOptions Effective values by session ID or current draft in an action. Assign nil to inherit.
---@field traceback fun(message: string): string
---@field task Naive.Tasks
---@field state Naive.State
---@field scope fun(name?: string, opts?: {clear?: boolean, role?: "client"|"daemon"}): Naive.Lifetime
---@field hook Naive.Hooks
---@field stream Naive.Streams
---@field workspace Naive.WorkspaceState
---@field sleep fun(ms: integer) Suspend this action for a delay.
---@field g Naive.Settings
---@field keymap Naive.Keymap
---@field motions table<string, function>
---@field registers Naive.Registers Shared by drafts, documents, conversations and lists.
---@field commands Naive.Commands
---@field tools Naive.Tools
---@field instructions Naive.Instructions
---@field skills Naive.Skills
---@field pack Naive.Pack
---@field runtimepath Naive.RuntimePath
---@field projects Naive.Projects
---@field sessions Naive.Sessions
---@field resources Naive.Resources
---@field buffers Naive.Buffers
---@field windows Naive.Windows
---@field mode fun(): "normal"|"insert"|"visual"|"visual_line"|"visual_block"|"replace"|"terminal"
---@field notice fun(): string?
---@field statusline Naive.Statusline
---@field panels Naive.Panels
---@field terminals Naive.Terminals
---@field try_action fun(callback: function): boolean, unknown, boolean
---@field after_action fun(callback: fun())
---@field tabs Naive.Tabs
---@field display Naive.Display
---@field locations Naive.Locations
---@field requests Naive.Requests
---@field backends Naive.Backends
---@field agent {ask: (fun(opts: Naive.AskOptions): unknown, string?), default: (fun(): string), defaults: {agent?: string, models: table<string, string>, timeout: integer}, providers: table<string, fun(question: Naive.Question): unknown, string?>} Ask an installed agent one question from a suspendable action.
---@field str Naive.Strings
---@field clipboard {write: fun(text: string)} Copy to the clipboard of the terminal in use when the action succeeds.
---@field fs Naive.HostFiles
---@field paths Naive.Paths
---@field json Naive.Json
---@field net Naive.Net
---@field colorscheme (fun(): string)|(fun(name: string, opts?: {overrides?: table<string, Naive.Highlight>}))
---@field ui Naive.UI
---@field diff {parse: fun(patch: string): Naive.DiffLine[]}
---@field syntax {search: fun(text: string): Naive.StyledLine[], shell: fun(text: string, width?: integer): Naive.StyledLine[], highlight: fun(text: string, language: string, width?: integer): Naive.StyledLine[], language: fun(path?: string): string}
---@field fuzzy Naive.Fuzzy
---@field markdown Naive.Markdown
---@field image {on_missing?: (fun(rows: table<string, boolean>)), cached: (fun(graphic: string): boolean, boolean), decode: (fun(source: string|Naive.ImageSource|{path: string, key?: string}|{graphic: string}): Naive.Thumbnail?), original: (fun(thumbnail: Naive.Thumbnail): Naive.Thumbnail?), frames: (fun(source: string|Naive.Thumbnail|Naive.ImageSource|{path: string, key?: string}|{graphic: string}): Naive.ImageAnimation?), resolution: (fun(thumbnail: Naive.Thumbnail): integer?, integer?)} Decode, original and frames suspend the calling action.
---@field now_ms fun(): integer Monotonic milliseconds since startup, frozen within a single render pass.
---@field transcript Naive.Transcript
---@field remote Naive.Remote
---@field config_args string[] Flags selecting the local configuration.
---@field socket? string Workspace socket in a running daemon.
---@field executable? string Absolute path of the running workspace executable at startup.
---@field keeps_agents boolean Whether running turns continue through naive.restart. Set after init.lua.
---@field restarted Naive.Stream<string> Emits data passed across a restart.
---@field restart fun(opts?: {force?: boolean, data?: string}) Restart the workspace. Force ends active turns, programs and terminals.
---@field quit fun() Leave the workspace as with the normal quit key.
---@field notify fun(content: string|Naive.Node, opts?: Naive.NotificationOptions): Naive.Notification? Replaceable notification provider.
---@field cancel_timer fun(callback: fun()) Cancel the pending timer for this callback.
---@field defer fun(ms: integer, callback: fun()) Run once after a delay. Reusing a callback resets its timer.
---@field system (fun(command: string[], opts?: Naive.ProcessOptions): Naive.ProcessResult)|(fun(command: string[], opts: Naive.ProcessOptions?, on_exit: fun(result: Naive.ProcessResult)): Naive.Process) Wait for exit or pass a callback for a process handle.

---@class Naive.FuzzyOptions
---@field paths? boolean Prefer file path separators and shorter paths on ties.
---@field case? "smart"|"ignore"|"respect" Case sensitivity. Defaults to `"smart"`.
---@field normalize? boolean Fold Unicode diacritics when the query is ASCII. Defaults to true.

---@class Naive.FuzzySearchOptions: Naive.FuzzyOptions
---@field limit? integer Maximum number of results to return.
---@field positions? boolean Include sorted 1-based Unicode character positions for each match.

---@class Naive.FuzzyMatch
---@field index integer 1-based index in the input array.
---@field score integer Match score, higher is better.
---@field positions? integer[] Sorted 1-based character positions in the candidate text.

---@class Naive.FuzzyCorpus
---@field search fun(self: Naive.FuzzyCorpus, query: string, opts?: Naive.FuzzySearchOptions): Naive.FuzzyMatch[]
---@field len fun(self: Naive.FuzzyCorpus): integer

---@class Naive.Fuzzy
---@field match fun(text: string, query: string, opts?: Naive.FuzzySearchOptions): integer?, integer[]? Match one candidate and return its score and optional 1-based positions.
---@field filter fun(items: string[], query: string, opts?: Naive.FuzzySearchOptions): Naive.FuzzyMatch[] Filter and rank an array of candidates in one call.
---@field new fun(items: string[], opts?: Naive.FuzzyOptions): Naive.FuzzyCorpus Prepare a reusable UTF-32 corpus for repeated searches.

---@class Naive.CodeBlock
---@field id? integer Block sequence number within a rendered Markdown or HTML fragment.
---@field language string Lowercased language tag of the fenced code block.
---@field text string Raw code block source without the closing newline.
---@field indent? integer Leading prefix columns when nested inside a list or quote.

---@class Naive.FencedBlockContext
---@field language string Lowercased language tag.
---@field colors {dark: boolean, background: string, surface: string, panel: string, text: string, muted: string, border: string, accent: string, info: string, special: string} Active palette hex colors.
---@field scheme? string Active colorscheme name.

---@class Naive.FencedBlockResult
---@field image? Naive.Thumbnail Inline image to display in place of the fenced block.
---@field alt? string Accessible label for the rendered image.
---@field lines? Naive.Line[] Styled text lines to display in place of the fenced block.

---@alias Naive.FencedBlockRenderer fun(source: string, ctx: Naive.FencedBlockContext): Naive.FencedBlockResult?

---@class Naive.Markdown
---@field layout fun(text: string, width?: integer, tail?: integer, logical?: boolean, actions?: Naive.TranscriptAction[]): Naive.StyledLine[]
---@field links fun(text: string): {url: string, image: boolean, offset: integer}[]
---@field blocks table<string, Naive.FencedBlockRenderer>
---@field register fun(language: string, renderer?: Naive.FencedBlockRenderer): Naive.FencedBlockRenderer?
---@field on_change fun(listener: fun(language?: string, key?: string)): fun()
---@field clear fun()
---@field lookup fun(language: string, source: string): Naive.FencedBlockResult?
---@field resolve fun(language: string, source: string): Naive.FencedBlockResult?
---@field find_image fun(graphic: string): Naive.Thumbnail?

---@class Naive.ImageSource
---@field video? boolean The bundled renderer extracts a frame before decoding.
---@field path string
---@field key string Identifies the file version measured by the worker.

---@class Naive.Thumbnail
---@field source? Naive.ImageSource Decode this source to replace a placeholder.
---@field graphic? string|Naive.OriginalImage Opaque handle to the preview in the workspace cache, or to pixels from `naive.image.original` / `naive.image.frames`.
---@field animated? boolean True when the decoded source contains multiple animation frames.
---@field width integer Original width.
---@field height integer Original height.
---@field columns integer Sample width.
---@field rows integer Sample height.
---@field rgba string Base64-encoded RGBA8 samples in row order.

---@class Naive.AnimationFrame: Naive.Thumbnail
---@field delay_ms integer Frame duration in milliseconds.

---@class Naive.ImageAnimation
---@field width integer Original width.
---@field height integer Original height.
---@field loops integer Total plays (`0` loops indefinitely).
---@field frames Naive.AnimationFrame[]
---@field release fun(self: Naive.ImageAnimation) Free all frame pixels without waiting for the garbage collector.

---@class Naive.OriginalImage
---@field release fun(self: Naive.OriginalImage) Free the pixels without waiting for the garbage collector.

---@alias Naive.FileType "file"|"directory"|"link"|"other"
---@alias Naive.FileError "not_found"|"exists"|"denied"|"not_empty"|"not_directory"|"is_directory"|"other_device"|"locked"|"invalid"|"other"

---@class Naive.FileStat
---@field type Naive.FileType Only `link` with follow = false.
---@field size integer Size in bytes.
---@field mode string Octal permissions such as `644`.
---@field mtime? integer Modification time in nanoseconds since the Unix epoch.

---@class Naive.DirectoryEntry
---@field name string
---@field type Naive.FileType A symlink is a `link`, whatever its target.

---@class Naive.WriteOptions
---@field append? boolean Add to the end instead of replacing the file.
---@field exclusive? boolean Fail with `exists` if there is a file already.
---@field mode? string Octal permissions such as `600`.

---@class Naive.FileLock
---@field release fun(self: Naive.FileLock) Also runs at the end of a `<close>` variable.

---Files and paths. Paths are absolute. A failure returns nil, a message and a code.
---@class Naive.Files
---@field stat fun(path: string, opts?: {follow?: boolean}): Naive.FileStat?, string?, Naive.FileError? Follow symlinks by default.
---@field list fun(path: string): Naive.DirectoryEntry[]?, string?, Naive.FileError? Direct entries sorted by name.
---@field read fun(path: string): string?, string?, Naive.FileError? All the bytes of a regular file.
---@field write fun(path: string, data: string, opts?: Naive.WriteOptions): true?, string?, Naive.FileError? Replace a file in one step.
---@field mkdir fun(path: string, opts?: {mode?: string}): true?, string?, Naive.FileError? Create a directory with its parents.
---@field tempdir fun(parent?: string, prefix?: string): string?, string?, Naive.FileError? Create a private directory with a unique name.
---@field remove fun(path: string, opts?: {recursive?: boolean}): true?, string?, Naive.FileError? Remove a file, symlink or empty directory.
---@field rename fun(from: string, to: string): true?, string?, Naive.FileError? Replace a file at the destination.
---@field copy fun(from: string, to: string): true?, string?, Naive.FileError? Copy one regular file with its permissions.
---@field symlink fun(target: string, path: string): true?, string?, Naive.FileError? The target can be relative to the link.
---@field readlink fun(path: string): string?, string?, Naive.FileError?
---@field realpath fun(path: string): string?, string?, Naive.FileError? Resolve every symlink of an existing path.
---@field chmod fun(path: string, mode: string): true?, string?, Naive.FileError?
---@field lock fun(path: string): Naive.FileLock?, string?, Naive.FileError? Fail with `locked` while someone else has it.
---@field join fun(...: string): string
---@field normalize fun(path: string, base?: string): string Expand `~` and resolve dots without reading the disk.
---@field basename fun(path: string): string
---@field dirname fun(path: string): string
---@field extension fun(path: string): string? Without the dot.
---@field relative fun(path: string, directory: string): string? Nil outside the directory.
---@field root fun(path: string, markers: string|string[]): string? Nearest directory with any marker.

---@class Naive.HostFiles: Naive.Files
---@field index fun(path: string): fun(query: string, limit: integer): string[] Search relative paths from a suspendable action.

---Each function creates and returns a private directory for a plugin name.
---@class Naive.Paths
---@field data fun(name?: string): string Files to keep.
---@field state fun(name?: string): string Files that are safe to lose, such as logs.
---@field cache fun(name?: string): string Files that a plugin can create again.
---@field config fun(): string Where Naive looks for init.lua by default.

---Backend workers have their own Lua state with only these fields.
---@class Naive.Worker
---@field after fun(ms: integer, callback: fun()): fun() Run callback once after a delay in milliseconds. Returns a cancel function.
---@field uuid fun(): string Generate a lowercase hyphenated UUIDv7 string.
---@field thumbnail fun(source: {path: string, root?: string, placeholder?: integer[]}|{base64: string}|{bytes: string}): Naive.Thumbnail?
---@field system? fun(command: string[], opts?: {stdin_path?: string, timeout?: integer}): Naive.ProcessResult Wait for a short command and capture binary stdout and stderr.
---@field fs Naive.Files
---@field markdown_links fun(text: string): {url: string, image: boolean, offset: integer}[]
---@field message_data? fun(text: string, cwd?: string, restored?: boolean): table? Metadata for final and restored assistant messages.
---@field version string
---@field json Naive.Json
---@field spawn fun(command: string[], opts: Naive.WorkerProcessOptions): Naive.WorkerProcess Start a program that speaks one JSON object per line.

---@type Naive.Host
naive = ...
