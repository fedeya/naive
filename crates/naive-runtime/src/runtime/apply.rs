use super::{Runtime, SessionEvent, relation_request, session_id, turn_search, with_client};
use super::{
    frame::direction,
    io::{parse_net, parse_process},
    sessions::{move_project, project_path, validate_terminal},
};
use crate::float::FloatSpec;
use crate::workspace::{RequestTarget, Resource};
use mlua::IntoLuaMulti;
use mlua::LuaSerdeExt;
use mlua::{Function, Table, Value};
use naive_client::{
    App, Command, Effect, Msg, OpenIntent, ProcessRequest, Response, SessionId, TerminalPlacement,
    TerminalSplit, WindowAction,
};

impl Runtime {
    pub fn try_zoom(&mut self, app: &mut App) -> Result<(), &'static str> {
        let zoom = self
            .hooks
            .get::<Function>("zoom")
            .map_err(|_| "Zoom unavailable")?;
        let pending = self
            .invoke(app, zoom, false, ())
            .map_err(|_| "Cannot zoom window")?;
        self.apply(app, pending).map_err(|_| "Cannot zoom window")?;
        self.scene.refresh();
        Ok(())
    }

    pub fn try_window_action(
        &mut self,
        app: &mut App,
        action: WindowAction,
    ) -> Result<(), &'static str> {
        app.window_action(action)?;
        self.scene
            .invalidate(app, &Msg::Command(Command::Window(action)));
        Ok(())
    }
    pub(crate) fn invoke(
        &self,
        app: &mut App,
        callback: Function,
        tool: bool,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Table> {
        let float = self.float.as_ref().filter(|_| app.float().is_some());
        let float = float.map(|float| float.spec.clone());
        with_client(&self.lua, &self.lent, app, || {
            let requests = self.scene.requests.clone();
            self.run.call((callback, requests, float, tool, args))
        })
    }

    pub(super) fn list_action(
        &mut self,
        app: &mut App,
        panel: naive_client::PanelId,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let pending = self.invoke(app, callback, false, args)?;
        let target = pending
            .get::<Option<Value>>("value")?
            .map(crate::workspace::item_key)
            .transpose()?;
        let effect = self.apply(app, pending)?;
        if let Some(target) = target
            && app.panel_available(panel)
        {
            app.dispatch(Command::FocusPanel(panel));
            app.panels.select(panel, Some(target));
        }
        Ok(effect)
    }

    pub(super) fn call(
        &mut self,
        app: &mut App,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let pending = self.invoke(app, callback, false, args)?;
        self.apply(app, pending)
    }

    pub(super) fn apply(&mut self, app: &mut App, pending: Table) -> mlua::Result<Effect> {
        let float = pending.get::<Option<Table>>("float")?;
        let discover = pending.get::<Option<Vec<Table>>>("discover")?;
        let open = pending.get::<Option<Table>>("open")?;
        let focus = pending.get::<Option<usize>>("focus")?;
        let draft = pending.get::<Option<Table>>("draft")?;
        let window = pending.get::<Option<Table>>("window")?;
        let options = pending.get::<Option<Vec<Table>>>("options")?;
        let backend = pending.get::<Option<Table>>("backend")?;
        let float = float.map(|spec| FloatSpec::parse(&spec)).transpose()?;
        let load = pending
            .get::<Option<Table>>("load")?
            .map(|spec| {
                mlua::Result::Ok((
                    session_id(app, spec.get("id")?)?,
                    spec.get("done")?,
                    spec.get::<Option<usize>>("older")?,
                ))
            })
            .transpose()?;
        let processes = pending
            .get::<Option<Vec<Table>>>("processes")?
            .unwrap_or_default()
            .iter()
            .map(parse_process)
            .collect::<mlua::Result<Vec<_>>>()?;
        let sockets = pending
            .get::<Option<Vec<Table>>>("net")?
            .unwrap_or_default()
            .iter()
            .map(parse_net)
            .collect::<mlua::Result<Vec<_>>>()?;
        if let Some(setup) = pending.get::<Option<Table>>("setup")? {
            self.scene.refresh();
            let id = session_id(app, setup.get("id")?)?;
            match setup.get::<Option<String>>("reason")? {
                Some(reason) => app.fail_setup(id, reason),
                None => app.report_setup(id, setup.get("step")?),
            }
        }
        let links = pending
            .get::<Option<Vec<Table>>>("links")?
            .unwrap_or_default()
            .iter()
            .map(|spec| {
                Ok((
                    session_id(app, spec.get("id")?)?,
                    spec.get("key")?,
                    spec.get("state")?,
                ))
            })
            .collect::<mlua::Result<Vec<_>>>()?;
        let stages = pending
            .get::<Option<Vec<Table>>>("stages")?
            .unwrap_or_default()
            .iter()
            .map(|spec| Ok((session_id(app, spec.get("id")?)?, spec.get("name")?)))
            .collect::<mlua::Result<Vec<_>>>()?;
        let titles = pending
            .get::<Option<Vec<Table>>>("titles")?
            .unwrap_or_default()
            .iter()
            .map(|spec| Ok((session_id(app, spec.get("id")?)?, spec.get("title")?)))
            .collect::<mlua::Result<Vec<(_, String)>>>()?;
        let deleted = pending
            .get::<Option<Vec<usize>>>("deleted")?
            .unwrap_or_default()
            .into_iter()
            .map(|id| session_id(app, id))
            .collect::<mlua::Result<Vec<_>>>()?;
        let focus = focus.map(|id| session_id(app, id)).transpose()?;
        if let Some(edits) = pending.get::<Option<Table>>("edits")? {
            self.apply_keymaps(&mut app.keymap, edits)?;
            self.scene.refresh();
        }
        if let Some(text) = pending.get("clipboard")? {
            self.clipboard = Some(text);
        }
        let mut acted = true;
        if pending.contains_key("close")? {
            self.scene.refresh();
            app.close_float();
        }
        if let Some(opts) = pending.get::<Option<Table>>("restart")? {
            return Ok(Effect::Restart {
                force: matches!(
                    opts.get::<mlua::Value>("force")?,
                    mlua::Value::Boolean(true)
                ),
                data: opts.get("data")?,
            });
        }
        if pending.contains_key("quit")? {
            return Ok(app.dispatch(Command::Quit));
        }
        let promote = pending.get::<Option<usize>>("promote")?;
        let organized = promote.is_some()
            || !links.is_empty()
            || !stages.is_empty()
            || !deleted.is_empty()
            || !titles.is_empty();
        if organized {
            self.scene.refresh();
        }
        if let Some(id) = promote
            && !app.promote(session_id(app, id)?)
        {
            return Ok(Effect::None);
        }
        for (id, key, state) in links {
            if !app.set_link(id, key, state) {
                return Ok(Effect::None);
            }
        }
        for (id, stage) in stages {
            if !app.set_stage(id, stage) {
                return Ok(Effect::None);
            }
        }
        for (id, title) in titles {
            let Some(title) = naive_client::valid_title(&title) else {
                continue;
            };
            if !app.set_title(id, title) {
                return Ok(Effect::None);
            }
        }
        let opened = app.current().is_some();
        let refused = deleted.into_iter().any(|id| !app.delete(id));
        let closed = opened && app.current().is_none();
        if refused || (closed && focus.is_none()) {
            let notice = app.notice().map(str::to_owned);
            let effect = if closed {
                app.focus_recent()
            } else {
                Effect::None
            };
            if let Some(notice) = notice {
                app.notify(notice);
            }
            return Ok(effect);
        }
        if let Some(releases) = pending.get::<Option<Table>>("releases")? {
            for release in releases.sequence_values::<Table>() {
                let release = release?;
                let key = release.get::<String>("key")?;
                if release.get::<bool>("split")? {
                    app.release_split(&format!("@divider:{key}"));
                } else {
                    app.release_window(&key).map_err(mlua::Error::runtime)?;
                }
                self.scene.refresh();
            }
        }
        if let Some(key) = pending.get::<Option<String>>("focus_group")? {
            app.focus_group(key);
            self.scene.refresh();
        }
        if let Some(name) = pending.get::<Option<String>>("panel")?
            && let Some(command) = app.navigate(direction(&name)?)
        {
            app.dispatch(command);
            self.scene.refresh();
        }
        let effect = if pending.get::<bool>("edit")? {
            app.edit_session()
        } else if let Some(spec) = backend {
            let session = session_id(app, spec.get("id")?)?;
            let from: String = spec.get("from")?;
            if app.current().map(|s| s.id) != Some(session) || app.backend(session) != from {
                return Err(mlua::Error::runtime(
                    "Session changed before switching agents",
                ));
            }
            let effect = app.dispatch(Command::SetBackend {
                session,
                backend: spec.get("name")?,
                remember: spec.get("remember")?,
                options: spec.get("options")?,
            });
            if app.backend(session) != from {
                self.emit_session(app, session, SessionEvent::BackendChanged(&from));
            }
            effect
        } else if let Some(choices) = options {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || discover.is_some()
                || pending.contains_key("response")?
            {
                return Err(mlua::Error::runtime(
                    "Session options must change on their own",
                ));
            }
            let session = app
                .current()
                .ok_or_else(|| mlua::Error::runtime("Open a session first"))?
                .id;
            let choices = choices
                .iter()
                .map(|spec| Ok((spec.get("id")?, spec.get("value")?)))
                .collect::<mlua::Result<Vec<_>>>()?;
            for (option, value) in choices {
                app.dispatch(Command::SetOption {
                    session,
                    option,
                    value,
                });
            }
            Effect::None
        } else if let Some(spec) = pending.get::<Option<Table>>("interrupt")? {
            app.dispatch(Command::Interrupt(naive_client::RunId {
                session: session_id(app, spec.get("id")?)?,
                index: spec.get("index")?,
            }))
        } else if let Some(spec) = pending.get::<Option<Table>>("response")? {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || float.is_some()
                || discover.is_some()
            {
                return Err(mlua::Error::runtime(
                    "A request response must run on its own",
                ));
            }
            let handle = spec.get::<mlua::AnyUserData>("handle")?;
            let target = handle.borrow::<RequestTarget>()?;
            let response = Response {
                run: target.run,
                request: target.id.clone(),
                action: spec.get("action")?,
                text: spec.get("text")?,
            };
            app.dispatch(Command::Respond(response))
        } else if let Some(spec) = window {
            if draft.is_some()
                || focus.is_some()
                || open.is_some()
                || float.is_some()
                || discover.is_some()
            {
                return Err(mlua::Error::runtime("A window action must run on its own"));
            }
            let action = spec.get::<String>("action")?;
            if action == "set_resource" {
                let resource = spec
                    .get::<mlua::AnyUserData>("resource")?
                    .borrow::<Resource>()?
                    .id;
                let id = app
                    .set_window_resource(spec.get("id")?, resource)
                    .map_err(crate::workspace::resource_error)?;
                if let Some(mounted) = spec.get::<Option<Function>>("mounted")? {
                    mounted.call::<()>(id.get())?;
                }
                if let naive_client::ResourceId::Conversation(session) = resource {
                    app.connect_agent(session)
                } else {
                    Effect::None
                }
            } else if action == "focus_window" {
                app.focus_window(spec.get("id")?)
                    .map_err(mlua::Error::runtime)?;
                Effect::None
            } else if action == "follow" {
                let target = spec.get::<mlua::AnyUserData>("target")?;
                let (window, session) = *target.borrow::<(naive_client::PanelId, SessionId)>()?;
                if self.scene.visible_panels().any(|id| id == window) {
                    app.dispatch(Command::Read {
                        window,
                        session,
                        anchor: None,
                    })
                } else {
                    Effect::None
                }
            } else {
                app.dispatch(Command::Window(match action.as_str() {
                    "resize" => WindowAction::Resize(spec.get("amount")?),
                    "resize_cells" => WindowAction::ResizeCells(
                        direction(&spec.get::<String>("direction")?)?,
                        spec.get("amount")?,
                    ),
                    _ => return Err(mlua::Error::runtime("Unknown window action")),
                }))
            }
        } else if let Some(draft) = draft {
            if focus.is_some() || open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot edit or submit a draft and navigate together",
                ));
            }
            let id = draft.get::<usize>("id")?;
            let origin = match draft.get::<Option<Table>>("origin")? {
                Some(origin) => Some(naive_client::Origin(
                    self.lua.from_value(mlua::Value::Table(origin))?,
                )),
                None => None,
            };
            if let Some(text) = draft.get::<Option<String>>("follow_up")? {
                let effect = app.follow_up(session_id(app, id)?, text, origin);
                if effect == Effect::None {
                    return Err(mlua::Error::runtime(
                        "Cannot send follow-up to this session",
                    ));
                }
                effect
            } else if let Some(text) = draft.get::<Option<String>>("steer")? {
                let effect = app.steer(session_id(app, id)?, text, origin);
                if effect == Effect::None {
                    return Err(mlua::Error::runtime("Cannot add to this session's turn"));
                }
                effect
            } else {
                let session = app
                    .current()
                    .filter(|s| s.id.index() + 1 == id)
                    .ok_or_else(|| mlua::Error::runtime("Draft requires the active session"))?
                    .id;
                if draft.get::<bool>("submit")? {
                    app.dispatch(Command::SubmitDraft(session))
                } else {
                    let multiline = self.scene.modal_input(app.panels.prompt());
                    let text = draft.get::<String>("text")?.replace("\r\n", "\n").replace(
                        |c: char| c.is_control() && !(multiline && matches!(c, '\n' | '\t')),
                        " ",
                    );
                    if multiline && draft.get::<bool>("undo")? {
                        app.edit_draft(session, text)
                    } else {
                        app.dispatch(Command::SetDraft { session, text })
                    }
                }
            }
        } else if let Some(id) = focus {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot focus a session and open another view together",
                ));
            }
            if pending.get::<bool>("follow")? {
                app.focus_live(id)
            } else {
                app.dispatch(Command::Focus(id))
            }
        } else if let Some(id) = pending.get::<Option<usize>>("prepare")? {
            let id = session_id(app, id)?;
            if self.role.has_daemon() && app.begin_setup(id) {
                self.prepare(app, id).unwrap_or_else(|error| {
                    app.fail_setup(id, error.to_string());
                    Effect::None
                })
            } else {
                Effect::None
            }
        } else if let Some(place) = pending.get::<Option<Table>>("place")? {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot place a session and open another view together",
                ));
            }
            let id = session_id(app, place.get("id")?)?;
            app.place(id, place.get("cwd")?, project_path(&place)?)
                .map_err(|e| mlua::Error::runtime(super::sessions::session_error(e)))?
        } else if let Some(to) = pending.get::<Option<Table>>("move")? {
            if open.is_some() || float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot move a session and open another view together",
                ));
            }
            let id = session_id(app, to.get("id")?)?;
            let project = move_project(&to)?;
            let done = to.get::<Option<Function>>("done")?;
            match (
                app.relocate(id, to.get("cwd")?, project, to.get("followed")?),
                done,
            ) {
                (Ok((token, effect)), done) => {
                    if let Some(done) = done {
                        self.moving.insert(token, done);
                    }
                    effect
                }
                (Err(reason), Some(done)) => self.call(app, done, (false, reason))?,
                (Err(reason), None) => {
                    app.notify(format!("Could not move session · {reason}"));
                    Effect::None
                }
            }
        } else if let Some(open) = open {
            if float.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot open a directory and a dialog together",
                ));
            }
            if let Some(handle) = open.get::<Option<mlua::AnyUserData>>("resource")? {
                let id = handle.borrow::<Resource>()?.id;
                let terminal = app
                    .terminals()
                    .iter()
                    .find(|t| t.resource == id)
                    .ok_or_else(|| mlua::Error::runtime("Terminal has exited"))?;
                let split = open
                    .get::<Option<String>>("split")?
                    .map(|direction| TerminalSplit {
                        target: app.panels.owner(app.panel()),
                        side_by_side: direction == "right",
                    });
                Effect::Terminal(terminal.spec.clone(), TerminalPlacement::Resume(id, split))
            } else if open.contains_key("inherit")? {
                let (result, effect) = self.create_child(app, &open)?;
                match open.get::<Option<Function>>("done")? {
                    Some(done) => {
                        self.deferred.push_back(effect);
                        self.call(app, done, result)?
                    }
                    None => {
                        if let Some(reason) = result.1 {
                            app.notify(reason);
                        }
                        effect
                    }
                }
            } else if open.contains_key("create")? {
                self.create_session(app, &open)?
            } else {
                let intent = if let Some(argv) = open.get::<Option<Vec<String>>>("argv")? {
                    validate_terminal(&argv)?;
                    let placement = if open.get::<bool>("window")? {
                        TerminalPlacement::Window
                    } else if let Some(direction) = open.get::<Option<String>>("split")? {
                        let fresh = open.get::<bool>("fresh")?;
                        let focused = app.panels.owner(app.panel());
                        let target = if fresh && app.panels.window(focused).is_none() {
                            app.panels.transcript()
                        } else {
                            focused
                        };
                        let split = TerminalSplit {
                            target,
                            side_by_side: direction == "right",
                        };
                        if fresh {
                            TerminalPlacement::NewSplit(split)
                        } else {
                            TerminalPlacement::Split(split)
                        }
                    } else {
                        TerminalPlacement::Reuse
                    };
                    OpenIntent::Terminal(argv, placement)
                } else {
                    OpenIntent::Resume
                };
                app.resolve_on_host(open.get("path")?, intent, open.get("host")?)
            }
        } else {
            acted = false;
            Effect::None
        };
        if let Some(cursor) = pending.get::<Option<Table>>("list_cursor")?
            && let Some(panel) = app.panels.list_id(&naive_client::PanelKey::parse(
                &cursor.get::<String>("list")?,
            ))
            && app.panel_available(panel)
        {
            let target = crate::workspace::item_key(cursor.get("id")?)?;
            let anchor = cursor.get::<Option<Value>>("anchor")?;
            let anchor = anchor.map(crate::workspace::item_key).transpose()?;
            app.dispatch(Command::FocusPanel(panel));
            app.panels.select(panel, Some(target));
            app.panels.set_anchor(panel, anchor);
            acted = true;
        }
        if acted || float.is_some() || pending.contains_key("redraw")? {
            self.scene.refresh();
        }
        if let Some((spec, float)) = float {
            app.open_float(float);
            self.float = Some(spec);
        }
        if let Some(id) = pending.get::<Option<usize>>("prefetch")? {
            app.set_prefetch(if id == 0 {
                None
            } else {
                Some(session_id(app, id)?)
            });
        }
        if let Some(connect) = pending.get::<Option<Table>>("connect")? {
            self.deferred
                .push_back(Effect::Connect(connect.get("name")?, connect.get("host")?));
        }
        if let Some(scans) = discover {
            for spec in scans {
                let done = spec.get("done")?;
                let scan = if let Some(host) = spec.get::<Option<String>>("host")? {
                    let (id, effect) = app.discover_on(host);
                    self.discoveries.insert(id, done);
                    effect
                } else {
                    self.discovery = Some(done);
                    app.discover()
                };
                self.enqueue(scan);
            }
        }
        if let Some(spec) = pending.get::<Option<Table>>("search")? {
            let query = turn_search(app, &spec)?;
            self.queue_search(app, query, spec.get("done")?, None);
        }
        for spec in pending
            .get::<Option<Vec<Table>>>("relations")?
            .unwrap_or_default()
        {
            let request = relation_request(&self.lua, app, &spec)?;
            self.queue_relations(app, request, spec.get("done")?, None);
        }
        if let Some(spec) = pending.get::<Option<Table>>("backfill")? {
            let id = spec
                .get::<Option<usize>>("id")?
                .map(|id| session_id(app, id))
                .transpose()?;
            let done = spec.get("done")?;
            if self.backfill.is_some() || app.storage_failed() {
                let reason = if app.storage_failed() {
                    "Local history storage is unavailable"
                } else {
                    "History backfill is busy"
                };
                let reply = self.call(app, done, (Value::Nil, reason))?;
                self.enqueue(reply);
            } else {
                self.backfill = Some(done);
                self.enqueue(Effect::Backfill(id));
            }
        }
        if let Some(spec) = pending.get::<Option<Table>>("sync")? {
            let id = session_id(app, spec.get("id")?)?;
            let done = spec.get("done")?;
            let check = app.sync_target(id).and_then(|_| {
                if self.syncing.contains_key(&id) {
                    Err("Session is busy".into())
                } else {
                    Ok(())
                }
            });
            if let Err(reason) = check {
                let reply = self.call(app, done, (Value::Nil, reason))?;
                self.enqueue(reply);
            } else {
                self.syncing.insert(id, done);
                self.enqueue(Effect::Sync(id));
            }
        }
        let effect = match load {
            Some(load) => self.queue_history(app, load, None, effect),
            None => effect,
        };
        for (request, callbacks) in processes {
            if let ProcessRequest::Start(id, _) = request {
                self.processes.insert(id, callbacks);
            }
            self.requested.push(request);
        }
        if let Some(ids) = pending.get::<Option<Vec<u64>>>("close_terminals")? {
            for id in ids {
                self.enqueue(Effect::CloseTerminal(id));
            }
        }
        self.sockets.extend(sockets);
        Ok(effect)
    }
}
