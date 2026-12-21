//! UI callbacks stay on the UI thread. Workers exchange ordinary Rust values with the client.
use std::{collections::HashSet, path::PathBuf};

use crate::workspace::{RequestTarget, Resource, Scene};
use mlua::{Function, IntoLuaMulti, Lua, Table};
use naive_client::{
    App, Binding, Choice, Command, Effect, InputBuffer, LiveTerminal, Msg, OpenIntent, OptionSpec,
    Panels, Picker, ResourceId, Response, TerminalSplit, UiEvent, Update, WindowAction,
    project_name,
};

/// Lent to action callbacks with the current values of the active session.
struct SessionOptions(Vec<(OptionSpec, String)>);

pub struct Runtime {
    pub(crate) lua: Lua,
    pub(crate) scene: Scene,
    run: Function,
    pickers: Table,
    callbacks: Vec<Function>,
    picker: Option<Table>,
    discovery: Option<Function>,
}

impl Runtime {
    pub fn load(lua: Lua) -> mlua::Result<Self> {
        let preload: Table = lua.globals().get::<Table>("package")?.get("preload")?;
        for (name, source) in include!(concat!(env!("OUT_DIR"), "/modules.rs")) {
            preload.set(name, lua.load(source).set_name(name).into_function()?)?;
        }
        let api: Table = lua.globals().get("naive")?;
        let strings = lua.create_table()?;
        strings.set(
            "lower",
            lua.create_function(|_, text: String| Ok(text.to_lowercase()))?,
        )?;
        strings.set(
            "width",
            lua.create_function(|_, text: String| {
                Ok(unicode_width::UnicodeWidthStr::width(text.as_str()))
            })?,
        )?;
        api.set("str", strings)?;
        let ui = lua.create_table()?;
        ui.set(
            "panel",
            lua.create_function(|lua, spec: Table| {
                let title = spec.get::<String>("title")?;
                if title.trim().is_empty() || title.chars().any(char::is_control) {
                    return Err(mlua::Error::runtime(
                        "Panel titles must be nonempty single lines",
                    ));
                }
                let text = spec.get::<String>("text")?;
                let mut panels = lua
                    .app_data_mut::<Panels>()
                    .ok_or_else(|| mlua::Error::runtime("Panel registration unavailable"))?;
                Ok(panels.add_text(title, text).get())
            })?,
        )?;
        api.set("ui", ui)?;
        let terminals = lua.create_table()?;
        terminals.set(
            "list",
            lua.create_function(|lua, ()| match lua.app_data_ref::<Vec<LiveTerminal>>() {
                Some(live) => crate::workspace::terminal_list(lua, &live),
                None => lua.create_table(),
            })?,
        )?;
        api.set("terminals", terminals)?;
        // The host and runtime.lua populate the same namespaces before init.lua runs.
        for namespace in ["projects", "windows", "requests", "sessions"] {
            api.set(namespace, lua.create_table()?)?;
        }
        let run = lua
            .load(include_str!("runtime.lua"))
            .set_name("naive.runtime")
            .eval()?;
        api.get::<Table>("projects")?.set(
            "current",
            lua.create_function(|lua, ()| {
                Ok(lua.app_data_ref::<PathBuf>().map(|path| path.clone()))
            })?,
        )?;
        api.get::<Table>("sessions")?.set(
            "options",
            lua.create_function(|lua, ()| match lua.app_data_ref::<SessionOptions>() {
                Some(options) => crate::workspace::option_list(
                    lua,
                    options.0.iter().map(|(spec, value)| (spec, value.as_str())),
                ),
                None => lua.create_table(),
            })?,
        )?;
        api.get::<Table>("windows")?.set(
            "current",
            lua.create_function(|lua, ()| {
                let Some(panels) = lua.app_data_ref::<Panels>() else {
                    return Ok(None);
                };
                let id = panels.focused();
                let Some(view) = panels.window(id) else {
                    return Ok(None);
                };
                let snapshot = lua.create_table()?;
                snapshot.set("id", id.get())?;
                snapshot.set("resource", Resource(view.resource))?;
                if matches!(view.resource, ResourceId::Conversation(_)) {
                    snapshot.set("following", view.anchor.is_none())?;
                }
                snapshot.set("zoomed", view.zoomed)?;
                snapshot.set("cursor", view.cursor.map(|turn| turn + 1))?;
                snapshot.set("selection_start", view.selection.map(|turn| turn + 1))?;
                Ok(Some(snapshot))
            })?,
        )?;
        api.set(
            "transcript",
            lua.load("return require('naive.transcript')")
                .eval::<Table>()?,
        )?;
        let pickers = lua.load("return require('naive.pickers')").eval()?;
        lua.load("require('naive.defaults.keymaps')").exec()?;
        lua.load("require('naive.defaults').setup()").exec()?;
        Ok(Self {
            scene: Scene::default(),
            lua,
            run,
            pickers,
            callbacks: vec![],
            picker: None,
            discovery: None,
        })
    }

    pub fn binding(&mut self, function: Function) -> mlua::Result<Binding> {
        // Preserve hints and the shared mouse/startup actions for the stock functions.
        if function == self.pickers.get::<Function>("projects")? {
            return Ok(Binding::Pick);
        }
        if function == self.pickers.get::<Function>("new_session")? {
            return Ok(Binding::NewSession);
        }
        let id = self.callbacks.len();
        self.callbacks.push(function);
        Ok(Binding::Callback(id))
    }

    // Resolve function identities only after remaps, deletions and leader expansion.
    pub(crate) fn install_hints(&self, map: &naive_client::Keymap) -> mlua::Result<()> {
        let hints = self.lua.create_table()?;
        for (binding, hint) in map.hints() {
            let function: Function = match binding {
                Binding::NewSession => self.pickers.get("new_session")?,
                Binding::Pick => self.pickers.get("projects")?,
                Binding::Callback(id) => self.callbacks[id].clone(),
                _ => continue,
            };
            hints.set(function, hint)?;
        }
        for (name, hint) in map.command_hints() {
            hints.set(name, hint)?;
        }
        let api: Table = self.lua.globals().get("naive")?;
        api.get::<Table>("keymap")?.set(
            "hint",
            self.lua.create_function(move |_, action: mlua::Value| {
                hints.get::<Option<String>>(action)
            })?,
        )
    }

    /// External callers need the result of a resize or zoom to decide whether
    /// to handle the key locally. Keep failures out of the user's status line.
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

    pub fn update(&mut self, app: &mut App, msg: Msg) -> Update {
        self.scene.invalidate(app, &msg);
        let version = |app: &App| {
            app.current().map(|s| {
                (
                    s.id,
                    s.draft_revision(),
                    s.options_revision,
                    app.anchor(s.id),
                )
            })
        };
        let previous = version(app);
        let mut update = app.update(msg);
        while let Effect::Ui(event) = update.effect {
            update.effect = self.handle(app, event).unwrap_or_else(|err| {
                app.close_picker();
                app.notify(format!("Lua · {err}"));
                Effect::None
            });
        }
        if app.picker().is_none() {
            self.picker = None;
            self.discovery = None;
        }
        update.persist |= previous != version(app);
        update
    }

    fn handle(&mut self, app: &mut App, event: UiEvent) -> mlua::Result<Effect> {
        match event {
            UiEvent::Input(panel, action) => {
                if let Some(handler) = self.scene.input_handler(panel, action)
                    && let Some(buffer) = app.panels.get(panel).and_then(|p| p.input.as_ref())
                {
                    let text = match buffer {
                        InputBuffer::Local(value) => value,
                        InputBuffer::Draft(id) => {
                            let Some(session) = app.current().filter(|s| s.id == *id) else {
                                return Ok(Effect::None);
                            };
                            &session.draft
                        }
                    };
                    return self.call(app, handler, text.clone());
                }
                Ok(Effect::None)
            }
            UiEvent::Activate(panel, key) => {
                let Some((callback, item)) = self.scene.action(panel, key.as_ref()) else {
                    return Ok(Effect::None);
                };
                self.call(app, callback, item)
            }
            UiEvent::Projects => self.call(app, self.pickers.get("projects")?, ()),
            UiEvent::NewSession => self.call(app, self.pickers.get("new_session")?, ()),
            UiEvent::Callback(id) => {
                let callback = self
                    .callbacks
                    .get(id)
                    .cloned()
                    .ok_or_else(|| mlua::Error::runtime("Unknown callback"))?;
                self.call(app, callback, ())
            }
            UiEvent::Filter => self.refresh(app),
            UiEvent::Choose(index) => {
                let Some(spec) = &self.picker else {
                    return Ok(Effect::None);
                };
                self.call(app, spec.get("choose")?, index.map(|i| i + 1))
            }
            UiEvent::Discovered(paths) => {
                let Some(done) = self.discovery.take() else {
                    return Ok(Effect::None);
                };
                let items = self.project_items(app, paths)?;
                let pending = self.invoke(app, done, items)?;
                if pending.is_empty() && self.picker.is_some() {
                    return self.refresh(app);
                }
                self.apply(app, pending)
            }
        }
    }

    // Lend the registry only to action callbacks. Building rows is read-only.
    fn invoke(
        &self,
        app: &mut App,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Table> {
        if let Some(current) = app.current() {
            self.lua.set_app_data(current.directory.clone());
            let options = app.options(current.id).into_iter();
            self.lua.set_app_data(SessionOptions(
                options
                    .map(|(spec, c)| (spec.clone(), c.id.clone()))
                    .collect(),
            ));
        }
        self.lua.set_app_data(app.terminals().to_vec());
        self.lua.set_app_data(std::mem::take(&mut app.panels));
        let result = self.run.call((callback, self.scene.requests.clone(), args));
        self.lua.remove_app_data::<PathBuf>();
        self.lua.remove_app_data::<SessionOptions>();
        self.lua.remove_app_data::<Vec<LiveTerminal>>();
        app.panels = self.lua.remove_app_data::<Panels>().unwrap();
        result
    }

    fn call(
        &mut self,
        app: &mut App,
        callback: Function,
        args: impl IntoLuaMulti,
    ) -> mlua::Result<Effect> {
        let pending = self.invoke(app, callback, args)?;
        self.apply(app, pending)
    }

    fn apply(&mut self, app: &mut App, pending: Table) -> mlua::Result<Effect> {
        let picker = pending.get::<Option<Table>>("picker")?;
        let discover = pending.get::<Option<Function>>("discover")?;
        let open = pending.get::<Option<Table>>("open")?;
        let notice = pending.get::<Option<String>>("notice")?;
        let focus = pending.get::<Option<usize>>("focus")?;
        let draft = pending.get::<Option<Table>>("draft")?;
        let window = pending.get::<Option<Table>>("window")?;
        let options = pending.get::<Option<Vec<Table>>>("options")?;
        let effect = if let Some(choices) = options {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || picker.is_some()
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
            app.close_picker();
            let choices = choices
                .iter()
                .map(|spec| Ok((spec.get("id")?, spec.get("value")?)))
                .collect::<mlua::Result<Vec<_>>>()?;
            // In order, because a new model can bring other reasoning levels.
            for (option, value) in choices {
                app.dispatch(Command::SetOption {
                    session,
                    option,
                    value,
                });
            }
            Effect::None
        } else if let Some(spec) = pending.get::<Option<Table>>("response")? {
            if window.is_some()
                || draft.is_some()
                || focus.is_some()
                || open.is_some()
                || picker.is_some()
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
            };
            app.close_picker();
            app.dispatch(Command::Respond(response))
        } else if let Some(spec) = window {
            if draft.is_some()
                || focus.is_some()
                || open.is_some()
                || picker.is_some()
                || discover.is_some()
            {
                return Err(mlua::Error::runtime("A window action must run on its own"));
            }
            let action = match spec.get::<String>("action")?.as_str() {
                "right" => WindowAction::SplitRight,
                "down" => WindowAction::SplitDown,
                "close" => WindowAction::Close,
                "zoom" => WindowAction::Zoom,
                "swap" => WindowAction::Swap,
                "resize" => WindowAction::Resize(spec.get("amount")?),
                "previous_turn" => WindowAction::PreviousTurn,
                "next_turn" => WindowAction::NextTurn,
                "select_turn" => WindowAction::SelectTurn,
                _ => return Err(mlua::Error::runtime("Unknown window action")),
            };
            app.dispatch(Command::Window(action))
        } else if let Some(draft) = draft {
            if focus.is_some() || open.is_some() || picker.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot edit or submit a draft and navigate together",
                ));
            }
            let id = draft.get::<usize>("id")?;
            let session = app
                .current()
                .filter(|s| s.id.index() + 1 == id)
                .ok_or_else(|| mlua::Error::runtime("Draft requires the active session"))?
                .id;
            if draft.get::<bool>("submit")? {
                app.dispatch(Command::SubmitDraft(session))
            } else {
                let multiline = self.scene.modal_input(app.panels.prompt());
                let text = draft
                    .get::<String>("text")?
                    .replace("\r\n", "\n")
                    .replace(|c: char| c.is_control() && !(multiline && c == '\n'), " ");
                app.dispatch(Command::SetDraft { session, text })
            }
        } else if let Some(id) = focus {
            if open.is_some() || picker.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot focus a session and open another view together",
                ));
            }
            let session = id
                .checked_sub(1)
                .and_then(|i| app.sessions().get(i))
                .ok_or_else(|| mlua::Error::runtime("Unknown session"))?;
            app.dispatch(naive_client::Command::Focus(session.id))
        } else if let Some(open) = open {
            if picker.is_some() || discover.is_some() {
                return Err(mlua::Error::runtime(
                    "Cannot open a directory and a picker together",
                ));
            }
            let intent = if let Some(argv) = open.get::<Option<Vec<String>>>("argv")? {
                if argv.iter().any(|s| s.contains('\0'))
                    || argv.first().is_some_and(String::is_empty)
                {
                    return Err(mlua::Error::runtime("Invalid terminal command"));
                }
                let split = open
                    .get::<Option<String>>("split")?
                    .map(|direction| TerminalSplit {
                        target: app.panel(),
                        side_by_side: direction == "right",
                    });
                OpenIntent::Terminal(argv, split)
            } else if open.get::<bool>("create")? {
                OpenIntent::Create
            } else {
                OpenIntent::Resume
            };
            self.discovery = None;
            app.resolve(open.get("path")?, intent)
        } else if picker.is_some() || discover.is_some() {
            let spec = match &picker {
                Some(table) => table.clone(),
                None => self.lua.create_table()?,
            };
            let mut view = Picker::default();
            view.prompt = text(&spec, "prompt", "Select")?;
            view.header = text(&spec, "header", &view.prompt)?;
            view.action = text(&spec, "action", "select")?;
            view.placeholder = text(&spec, "placeholder", "Filter…")?;
            view.empty = text(&spec, "empty", "No matches.")?;
            view.start_on_marked = spec.get("start_on_marked")?;
            if self.picker.is_none()
                && let Some(loading) = app.picker()
            {
                view.inherit_query(loading);
            }
            self.picker = picker;
            self.discovery = discover;
            let effect = app.show_picker(view, self.discovery.is_some());
            let selection = self.refresh(app)?;
            if effect == Effect::None {
                selection
            } else {
                effect
            }
        } else {
            app.close_picker();
            Effect::None
        };
        if let Some(notice) = notice {
            app.notify(notice);
        }
        Ok(effect)
    }

    fn refresh(&self, app: &mut App) -> mlua::Result<Effect> {
        let (Some(spec), Some(view)) = (&self.picker, app.picker()) else {
            return Ok(Effect::None);
        };
        let rows: Table = spec.get::<Function>("rows")?.call(view.query.as_str())?;
        let choices = rows
            .sequence_values::<Table>()
            .map(|row| {
                let row = row?;
                Ok(Choice {
                    label: row.get::<String>("label")?.replace(char::is_control, " "),
                    detail: text(&row, "detail", "")?,
                    marked: row.get("marked")?,
                })
            })
            .collect::<mlua::Result<_>>()?;
        Ok(app.set_rows(choices))
    }

    fn project_items(&self, app: &App, mut paths: Vec<PathBuf>) -> mlua::Result<Table> {
        paths.sort_by_cached_key(|p| project_name(p).to_lowercase());
        let open = app
            .sessions()
            .iter()
            .map(|session| (&session.directory, true));
        let mut seen = HashSet::new();
        let items = self.lua.create_table()?;
        for (path, active) in open.chain(paths.iter().map(|p| (p, false))) {
            if !seen.insert(path) {
                continue;
            }
            let item = self.lua.create_table()?;
            item.set("name", project_name(path).as_ref())?;
            item.set("path", path.as_path())?;
            item.set("open", active)?;
            items.raw_push(item)?;
        }
        Ok(items)
    }
}

fn text(table: &Table, key: &str, default: &str) -> mlua::Result<String> {
    Ok(table
        .get::<Option<mlua::LuaString>>(key)?
        .map(|s| s.to_string_lossy())
        .as_deref()
        .unwrap_or(default)
        .replace(char::is_control, " "))
}
