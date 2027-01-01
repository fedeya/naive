use super::events::turn_event;
use super::{Runtime, SessionEvent, Timer, Update, submission};
use mlua::{Function, LuaSerdeExt, Table, Value};
use naive_client::{App, Command, Effect, InputBuffer, Msg, SetupEvent, UiEvent, project_name};
use std::time::Instant;

impl Runtime {
    /// Run a one-shot UI action through the same update as a mapped key.
    /// The caller and the client can have separate Lua states.
    pub fn run_action(
        &mut self,
        app: &mut App,
        module: &str,
        method: &str,
        argument: &str,
    ) -> mlua::Result<(Update, String)> {
        let (update, output) = self.start_action(app, module, method, argument)?;
        let value = output.get::<Option<String>>("value")?.ok_or_else(|| {
            mlua::Error::runtime(
                app.notice()
                    .unwrap_or("Expected a string from UI action")
                    .to_owned(),
            )
        })?;
        Ok((update, value))
    }

    pub fn start_action(
        &mut self,
        app: &mut App,
        module: &str,
        method: &str,
        argument: &str,
    ) -> mlua::Result<(Update, Table)> {
        let output = self.lua.create_table()?;
        let action = self
            .lua
            .load(
                r#"
                local module, method, arg, out = ...
                return function() out.value = require(module)[method](arg) end
                "#,
            )
            .call((module, method, argument, &output))?;
        let id = self.next_callback;
        self.next_callback += 1;
        self.callbacks.insert(id, action);
        let update = self.update(app, Msg::Command(Command::Callback(id)));
        self.callbacks.remove(&id);
        Ok((update, output))
    }
    pub fn projection_changed(&mut self) {
        self.scene.refresh();
    }
    pub fn emit(&mut self, effect: Effect) {
        if effect != Effect::None {
            self.effects.push(effect);
        }
    }
    pub fn update(&mut self, app: &mut App, msg: Msg) -> Update {
        self.bind_hooks(app);
        let background_callback = matches!(
            msg,
            Msg::Worker(_)
                | Msg::Timer
                | Msg::Process(..)
                | Msg::Net(..)
                | Msg::Incomplete(_)
                | Msg::Backfilled(_)
        );
        let revision = self.scene.revision;
        if !background_callback {
            self.scene.invalidate(app, &msg);
        }
        let version = |app: &App| {
            let current = app.current().map(|s| {
                (
                    s.id,
                    s.draft_revision(),
                    s.options_revision,
                    app.anchor(s.id),
                )
            });
            (current, app.organized())
        };
        let previous = version(app);
        let created_from = Some(app.sessions().len());
        if let Msg::Terminal(events) = &msg {
            for event in events {
                if let Err(error) = self.emit_terminal(app, event) {
                    app.notify(format!("Lua · {error}"));
                }
            }
        }
        if let Msg::BackendOptions(name, _) = &msg {
            let emit = || -> mlua::Result<()> {
                let event = self.lua.create_table()?;
                event.set("backend", name.as_str())?;
                self.hooks
                    .get::<Function>("route")?
                    .call(("backend.options", event))
            };
            if let Err(error) = emit() {
                app.notify(format!("Lua · {error}"));
            }
        }
        if let Msg::BackendSignal(name, data) = &msg {
            let emit = || -> mlua::Result<()> {
                let event = self.lua.create_table()?;
                event.set("backend", name.as_str())?;
                event.set("data", self.lua.to_value(data)?)?;
                self.hooks
                    .get::<Function>("route")?
                    .call(("backend.signal", event))
            };
            if let Err(error) = emit() {
                app.notify(format!("Lua · {error}"));
            }
        }
        let event = turn_event(app, &msg);
        if let Msg::Agent(naive_client::AgentEvent::Signal { run, data }) = &msg
            && app
                .sessions()
                .get(run.session.index())
                .is_some_and(|s| !s.deleted && s.is_latest_run(*run))
        {
            self.emit_session(app, run.session, SessionEvent::Signal(data));
        }
        let reported = match &msg {
            Msg::Agent(naive_client::AgentEvent::Directory { run, path }) => app
                .sessions()
                .get(run.session.index())
                .filter(|s| s.is_latest_run(*run) && s.setup.is_none() && !s.deleted)
                .filter(|s| s.directory != std::path::Path::new(path))
                .map(|s| (s.id, path.clone())),
            _ => None,
        };
        let background = match &msg {
            Msg::Agent(naive_client::AgentEvent::Background { run, .. }) => {
                let index = run.session.index();
                app.sessions().get(index).map(|s| (s.id, s.background()))
            }
            _ => None,
        };
        if let Msg::Searched(token, result) = &msg
            && let Some((done, tool)) = self.lookups.remove(token)
        {
            let reply = result
                .as_ref()
                .map_err(String::clone)
                .and_then(|page| self.search_page(app, page).map_err(|e| e.to_string()));
            self.lookup_reply(app, done, tool, reply);
        }
        if let Msg::Related(token, result) = &msg
            && let Some((done, tool)) = self.lookups.remove(token)
        {
            let reply = result
                .as_ref()
                .map_err(String::clone)
                .and_then(|found| self.relation_list(app, found).map_err(|e| e.to_string()));
            self.lookup_reply(app, done, tool, reply);
        }
        let mut syncs = Vec::new();
        match &msg {
            Msg::HistorySynced(id, result) => syncs.push((*id, result.clone())),
            Msg::StorageFailed => {
                self.effects.retain(|e| {
                    !matches!(
                        e,
                        Effect::Search(..)
                            | Effect::Relations(..)
                            | Effect::Sync(_)
                            | Effect::Backfill(_)
                    )
                });
                for (_, (done, tool)) in std::mem::take(&mut self.lookups) {
                    self.lookup_reply(
                        app,
                        done,
                        tool,
                        Err::<Table, _>("Local history storage is unavailable".into()),
                    );
                }
                for s in app
                    .sessions()
                    .iter()
                    .filter(|s| s.syncing || self.syncing.contains_key(&s.id))
                {
                    syncs.push((s.id, Err("Local history storage is unavailable".into())));
                }
            }
            _ => {}
        }
        let reply = match &msg {
            Msg::Backfilled(result) => Some(result.clone().map(Value::Boolean)),
            Msg::Incomplete(Ok(rows)) => Some(
                self.candidates(app, rows)
                    .map(Value::Table)
                    .map_err(|e| e.to_string()),
            ),
            Msg::Incomplete(Err(e)) => Some(Err(e.clone())),
            Msg::StorageFailed => Some(Err("Local history storage is unavailable".into())),
            _ => None,
        };
        if let Msg::Worker(id) = &msg
            && let Some(done) = self.take_worker(*id)
            && let Err(error) = self.call(app, done, ())
        {
            app.notify(format!("Lua · {error}"));
            self.scene.refresh();
        }
        let client = app.update(msg);
        self.emit(client.effect);
        let mut update = Update {
            effects: Vec::new(),
            redraw: client.redraw,
            persist: client.persist,
        };
        if let Some(reply) = reply
            && let Some(done) = self.backfill.take()
        {
            self.history_reply(app, done, reply);
        }
        for (id, result) in syncs {
            self.emit_session(app, id, SessionEvent::Synced);
            if let Some(done) = self.syncing.remove(&id) {
                self.history_reply(app, done, result);
            }
        }
        if background_callback {
            update.redraw = false;
        }
        if let Some((id, before)) = background
            && app.sessions()[id.index()].background() != before
        {
            self.emit_session(app, id, SessionEvent::Background);
        }
        if let Some((id, path)) = reported {
            self.emit_session(app, id, SessionEvent::Directory(&path));
        }
        for (token, result) in app.take_moves() {
            if let Ok(Some(moved)) = &result {
                self.emit_session(
                    app,
                    moved.session,
                    SessionEvent::Moved {
                        from: &moved.from,
                        from_root: &moved.from_root,
                        followed: moved.followed,
                    },
                );
            }
            if let Err(error) = self.finish_move(app, token, result.err()) {
                app.notify(format!("Lua · {error}"));
            }
        }
        if let Some((id, event)) = event {
            self.emit_session(app, id, event);
        }
        loop {
            self.drain_tools(app);
            let setup = app.take_setup_events();
            let launched = app.take_launched();
            if setup.is_empty() && launched.is_empty() && self.effects.is_empty() {
                break;
            }
            for event in setup {
                if !self.role.has_daemon() {
                    continue;
                }
                let (id, result) = match event {
                    SetupEvent::Created(id) => {
                        let args = (id.index() + 1, app.awaiting_terminal(id));
                        (id, self.checkout_hook(app, "created", args))
                    }
                    SetupEvent::Submitted(id) => {
                        (id, self.checkout_hook(app, "on_submit", id.index() + 1))
                    }
                };
                if let Err(error) = result {
                    app.fail_setup(id, error.to_string());
                }
            }
            for (token, result) in launched {
                if let Err(error) = self.finish_launch(app, token, result) {
                    app.notify(format!("Lua · {error}"));
                }
            }
            for effect in std::mem::take(&mut self.effects) {
                match effect {
                    Effect::Ui(event) => {
                        let background = matches!(
                            event,
                            UiEvent::Process(..) | UiEvent::Net(..) | UiEvent::Timer
                        );
                        if let Err(err) = self.handle(app, event) {
                            update.redraw = true;
                            if !background {
                                app.close_float();
                            }
                            app.notify(format!("Lua · {err}"));
                        }
                    }
                    Effect::Agent(naive_client::Action::Submit(submit))
                        if self.role.has_daemon() =>
                    {
                        let run = submit.run;
                        if let Err(error) = self.begin_submit(app, submit) {
                            self.finish_locally(app, &mut update, run, Some(error));
                        }
                    }
                    Effect::Agent(naive_client::Action::Interrupt(run))
                        if self.interrupt_submit(app, run) =>
                    {
                        self.finish_locally(app, &mut update, run, None);
                    }
                    other => update.effects.push(other),
                }
            }
        }
        if app.float().is_none() {
            self.float = None;
        }
        if let Some(start) = created_from {
            for index in start..app.sessions().len() {
                self.emit_session(app, app.sessions()[index].id, SessionEvent::Create);
            }
        }
        if let Some(id) = app.current().map(|s| s.id)
            && previous.0.as_ref().map(|s| s.0) != Some(id)
        {
            self.emit_session(app, id, SessionEvent::Enter);
        }
        self.process_submissions(app, &mut update);
        update.persist |= previous != version(app);
        if background_callback {
            update.redraw |= update.persist || !update.effects.is_empty();
            if self.scene.revision != revision {
                update.redraw = true;
            } else if update.redraw {
                self.scene.refresh();
            }
        }
        update
    }
    fn handle(&mut self, app: &mut App, event: UiEvent) -> mlua::Result<()> {
        match event {
            UiEvent::Input(panel, action) => {
                let Some(handler) = self.scene.input_handler(panel, action) else {
                    return Ok(());
                };
                let Some(buffer) = app.panels.get(panel).and_then(|p| p.input()) else {
                    return Ok(());
                };
                let id = match buffer {
                    InputBuffer::Local(text) => return self.call(app, handler, text.clone()),
                    InputBuffer::Draft(id) => *id,
                };
                let Some(session) = app.current().filter(|s| s.id == id) else {
                    return Ok(());
                };
                let pending = self.invoke(app, handler, false, session.draft.clone())?;
                if action == naive_client::InputAction::Submit
                    && let mlua::Value::String(result) = pending.get("value")?
                    && result == "consume"
                {
                    app.dispatch(Command::SetDraft {
                        session: id,
                        text: String::new(),
                    });
                    if app.current().is_none_or(|s| !s.draft.is_empty()) {
                        return Ok(());
                    }
                }
                self.apply(app, pending)
            }
            UiEvent::Selected(text) => {
                let event = self.lua.create_table()?;
                event.set("text", text)?;
                self.hooks
                    .get::<Function>("route")?
                    .call::<()>(("selection.finish", event))?;
                Ok(())
            }
            UiEvent::SelectDocument(panel, range) => {
                let Some(doc) = self.scene.document(panel) else {
                    return Ok(());
                };
                let Some((callback, motion)) = doc.drag(&self.lua, &range)? else {
                    return Ok(());
                };
                app.dispatch(Command::FocusPanel(panel));
                self.call(app, callback, motion)
            }
            UiEvent::ReaderAction(id) => {
                let run = self.modal.take_action(id)?;
                self.call(app, run, ())
            }
            UiEvent::ListKey(panel, keys) => {
                let Some((callback, item)) = self.scene.document_key(app, panel, &keys) else {
                    return Ok(());
                };
                self.list_action(app, panel, callback, item)
            }
            UiEvent::Activate(panel, key, column) => {
                let window = app.panels.home_window(panel);
                if column.is_some()
                    && app.panels.window(window).is_some()
                    && window != app.panels.home_window(app.panel())
                    && self
                        .scene
                        .document(panel)
                        .is_some_and(|doc| doc.takes_clicks())
                {
                    app.dispatch(Command::FocusPanel(panel));
                }
                let Some((callback, item)) = self.scene.action(panel, key.as_ref()) else {
                    return Ok(());
                };
                if item.is_some() {
                    self.list_action(app, panel, callback, (item, column))
                } else {
                    self.call(app, callback, item)
                }
            }
            UiEvent::Projects => self.call(
                app,
                self.hooks.get::<Table>("pickers")?.get("projects")?,
                (),
            ),
            UiEvent::NewSession => self.call(
                app,
                self.hooks.get::<Table>("pickers")?.get("new_session")?,
                (),
            ),
            UiEvent::Modal(cmd, selection) => {
                if let Some(ticket) = cmd.callback {
                    let run = self.modal.take_action(ticket)?;
                    let value = selection
                        .map(|v| crate::modal::snapshot(&self.lua, v))
                        .transpose()?;
                    if let (Some(value), Some((start, end))) = (&value, cmd.span) {
                        let range = self.lua.create_table()?;
                        range.set("start", start)?;
                        range.set("end", end)?;
                        value.set("range", range)?;
                        value.set("count", cmd.count.max(1))?;
                        value.set("count_given", cmd.count != 0)?;
                    }
                    return self.call(app, run, value);
                }
                let args = crate::modal::Invocation { cmd, selection };
                self.call(app, self.modal.dispatch.clone(), args)
            }
            UiEvent::Callback(id) => {
                let callback = self
                    .expressions
                    .take(id)
                    .or_else(|| self.callbacks.get(&id).cloned())
                    .ok_or_else(|| mlua::Error::runtime("Unknown callback"))?;
                self.call(app, callback, ())
            }
            UiEvent::Float(action) => {
                let mode = app.float().map(|float| float.mode).unwrap_or_default();
                let float = self.float.as_ref();
                let handler = float.map(|f| f.handler(&self.lua, &action, mode));
                match handler.transpose()?.flatten() {
                    None => Ok(()),
                    Some((callback, arguments)) => self.call(app, callback, arguments),
                }
            }
            UiEvent::PassiveFloat(index, action) => {
                let Some(targets) = self.passive_targets.get(index) else {
                    return Ok(());
                };
                match crate::float::pointer_handler(&self.lua, targets, &action)? {
                    None => Ok(()),
                    Some((callback, arguments)) => self.call(app, callback, arguments),
                }
            }
            UiEvent::Timer if self.submissions.iter().any(submission::Pending::ready) => Ok(()),
            UiEvent::Timer if self.wait_due() => Ok(()),
            UiEvent::Timer => {
                let timer = self
                    .lua
                    .app_data_mut::<Vec<Timer>>()
                    .unwrap()
                    .pop_if(|timer| timer.due <= Instant::now());
                match timer {
                    Some(timer) => self.call(app, timer.callback, ()),
                    None => Ok(()),
                }
            }
            UiEvent::Process(id, event) => self.process(app, id, event),
            UiEvent::Net(id, event) => self.net(app, id, event),
            UiEvent::ProjectResolved(host, path) => {
                let resume = self
                    .lua
                    .globals()
                    .get::<Table>("naive")?
                    .get::<Table>("projects")?
                    .get("resume")?;
                self.call(app, resume, (host, path))
            }
            UiEvent::HostDiscovered(id, mut paths) => {
                let Some(done) = self.discoveries.remove(&id) else {
                    return Ok(());
                };
                paths.sort_by_cached_key(|p| project_name(p).to_lowercase());
                self.call(app, done, paths)
            }
            UiEvent::Discovered(mut paths) => {
                let Some(done) = self.discovery.take() else {
                    return Ok(());
                };
                paths.sort_by_cached_key(|p| project_name(p).to_lowercase());
                self.call(app, done, paths)
            }
        }
    }
}
