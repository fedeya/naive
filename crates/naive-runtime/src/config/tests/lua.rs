//! Run Lua specs against the bundled configuration without a terminal.
use super::*;
use mlua::{Error, Result, UserData, UserDataMethods};
use naive_client::{ItemId, ResourceId, TerminalPlacement, TerminalSpec};

struct TestApp {
    app: App,
    runtime: Runtime,
    dialog_size: (u16, u16),
}

impl TestApp {
    fn dispatch(&mut self, command: Command) -> Result<Option<&'static str>> {
        self.update(Msg::Command(command))
    }

    fn update(&mut self, msg: Msg) -> Result<Option<&'static str>> {
        let update = self.runtime.update(&mut self.app, msg);
        self.check_error()?;
        let mut outcome = None;
        for effect in update.effects {
            outcome = self.apply(effect)?.or(outcome);
        }
        Ok(outcome)
    }

    fn apply(&mut self, effect: Effect) -> Result<Option<&'static str>> {
        match effect {
            Effect::Open(token, path) => self.update(Msg::Resolved(token, Ok(path))),
            Effect::Relations(token, _) => {
                self.update(Msg::Related(token, Err("No local storage".into())))
            }
            Effect::None | Effect::Connect(..) => Ok(None),
            Effect::Terminal(
                spec,
                placement @ (TerminalPlacement::Window
                | TerminalPlacement::Startup
                | TerminalPlacement::NewSplit(_)),
            ) => {
                self.app
                    .show_terminal(spec, placement)
                    .map_err(Error::runtime)?;
                Ok(None)
            }
            Effect::CloseTerminal(id) => {
                self.app.terminal_exited(ResourceId::Terminal(id));
                Ok(None)
            }
            Effect::Quit => Ok(Some("quit")),
            _ => Err(Error::runtime(format!("unhandled effect: {effect:?}"))),
        }
    }

    fn check_error(&self) -> Result<()> {
        if let Some(error) = self.app.notice().filter(|s| s.starts_with("Lua · ")) {
            return Err(Error::runtime(error));
        }
        Ok(())
    }

    fn dialog(&mut self, lua: &Lua, width: u16, height: u16) -> Result<Option<Table>> {
        let Some(view) = self.runtime.float(&mut self.app, width, height) else {
            self.check_error()?;
            return Ok(None);
        };
        self.dialog_size = (width, height);
        let menu = dialog_contents(&view);
        let table = lua.create_table()?;
        table.set("text", self.app.float().map(|dialog| dialog.text.as_str()))?;
        table.set("title", menu.title)?;
        table.set("rows", menu.rows)?;
        table.set("selected", menu.selected.map(|i| i + 1))?;
        table.set("width", view.bounds.width)?;
        table.set("height", view.bounds.height)?;
        table.set("x", view.bounds.x)?;
        table.set("y", view.bounds.y)?;
        for (bounds, node) in view.views {
            if let FloatNode::Text {
                lines,
                clickable: true,
                ..
            } = &node
            {
                let highlights: Vec<Vec<_>> = lines
                    .iter()
                    .map(|line| {
                        line.spans
                            .iter()
                            .filter(|s| s.bold)
                            .map(|s| s.text.as_str())
                            .collect()
                    })
                    .collect();
                table.set("highlights", highlights)?;
            }
            if let FloatNode::Text {
                lines,
                layout: naive_ui::TextLayout { wrap: true, .. },
                ..
            } = node
            {
                let preview: Vec<String> = lines
                    .into_iter()
                    .map(|line| line.spans.into_iter().map(|span| span.text).collect())
                    .collect();
                table.set("preview", preview)?;
                table.set("preview_x", bounds.x)?;
                table.set("preview_y", bounds.y)?;
            }
        }
        Ok(Some(table))
    }
}

impl UserData for TestApp {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("workers", |_, this, ()| {
            while this.runtime.workers_pending() {
                let msg = this.runtime.wait_worker();
                this.update(msg)?;
            }
            Ok(())
        });
        methods.add_method_mut("timers", |_, this, ()| {
            this.runtime.update(&mut this.app, Msg::Timer);
            this.check_error()
        });
        methods.add_method_mut("open", |_, this, path: PathBuf| {
            let effect = this.app.open(path);
            this.apply(effect)?;
            this.runtime.scene.refresh();
            Ok(())
        });
        methods.add_method_mut("terminal_tab", |_, this, ()| {
            let cwd = this
                .app
                .current()
                .map_or_else(|| "/work".into(), |s| s.directory.clone());
            this.app
                .show_terminal(
                    TerminalSpec {
                        host: None,
                        cwd,
                        argv: vec![],
                    },
                    TerminalPlacement::Window,
                )
                .map_err(Error::runtime)?;
            Ok(())
        });
        methods.add_method("window_terminal", |_, this, key: String| {
            Ok(this
                .app
                .terminal_windows()
                .find_map(|(k, resource)| match resource {
                    ResourceId::Terminal(id) if k == key => Some(id),
                    _ => None,
                }))
        });
        methods.add_method_mut("restore", |_, this, rows: Vec<Table>| {
            if !this.app.sessions().is_empty() {
                return Err(Error::runtime("restore requires an empty workspace"));
            }
            for n in 1..=rows.len() {
                this.app.open(format!("/work/project-{n}").into());
            }
            let mut state = this.app.saved_state();
            for (i, row) in rows.iter().enumerate() {
                if let Some(parent) = row.get::<Option<usize>>("parent")? {
                    if parent == 0 || parent > i {
                        return Err(Error::runtime("parent must name an earlier session"));
                    }
                    state.sessions[i].parent_uuid = Some(state.sessions[parent - 1].uuid);
                }
                state.sessions[i].updated_at = row.get::<Option<i64>>("updated_at")?.unwrap_or(0);
                state.sessions[i].stage = row.get("stage")?;
                state.sessions[i].title = row.get("title")?;
            }
            let (mut app, first) = App::restore(state);
            this.runtime.bind_hooks(&mut app);
            app.keymap = std::mem::take(&mut this.app.keymap);
            app.panels = std::mem::take(&mut this.app.panels);
            this.app = app;
            if !rows.is_empty() {
                this.dispatch(first)?;
            }
            Ok(())
        });
        methods.add_method_mut(
            "mount",
            |lua, this, (host, rows): (String, Option<Vec<Table>>)| {
                this.runtime
                    .host_changed(&host, Some(&host), None)
                    .map_err(Error::runtime)?;
                let ids = lua.create_table()?;
                for row in rows.unwrap_or_default() {
                    let workspace = this.app.workspace_mut();
                    let id = workspace.restore_on_host(
                        Some(host.clone()),
                        row.get::<PathBuf>("cwd")?,
                        Default::default(),
                    );
                    if let Some(title) = row.get("title")? {
                        workspace.set_title(id, title);
                    }
                    ids.push(id.index() + 1)?;
                }
                this.runtime.projection_changed();
                this.runtime.update(&mut this.app, Msg::Timer);
                this.check_error()?;
                Ok(ids)
            },
        );
        methods.add_method("current", |lua, this, ()| {
            this.app
                .current()
                .map(|s| crate::workspace::session_item(lua, &this.app, s, &this.app.label(s)))
                .transpose()
        });
        methods.add_method_mut("feed", |_, this, keys: String| {
            if let Some(dialog) = this.app.float() {
                let parsed = naive_client::parse_keys(&keys).map_err(Error::runtime)?;
                if dialog.find(&parsed) != naive_client::KeyMatch::Complete {
                    return Err(Error::runtime(format!("unbound dialog key: {keys}")));
                }
                return this.dispatch(Command::Float(
                    dialog.id(),
                    FloatAction::Key(parsed.concat()),
                ));
            }
            let mut pending = PendingKeys::default();
            let mut binding = None;
            let rest = if let Some(rest) = keys.strip_prefix("<prefix>") {
                pending.start_global(&this.app.keymap);
                rest
            } else {
                keys.as_str()
            };
            let expanded = rest
                .replace('\t', "<Tab>")
                .replace("<leader>", &this.app.keymap.leader().to_string());
            for token in naive_client::parse_keys(&expanded).map_err(Error::runtime)? {
                if binding.is_some() {
                    return Err(Error::runtime("feed expects one mapping"));
                }
                let resolve = |action| match action {
                    Binding::Callback(id) => Some(Command::Callback(id)),
                    Binding::Expression(_) => None,
                };
                binding = match naive_client::Key::canonical(token) {
                    naive_client::Key::Char(ch) if !pending.is_global() => {
                        pending.push_for(&this.app, ch, resolve)
                    }
                    naive_client::Key::Ctrl(ch) => {
                        pending.push_control(&this.app.keymap, ch).and_then(resolve)
                    }
                    key => pending.push_key(&this.app.keymap, key).and_then(resolve),
                };
                if binding.is_none() && pending.prefix().is_empty() {
                    return Err(Error::runtime(format!("unknown mapping: {keys}")));
                }
            }
            let Some(command) = binding else {
                return Err(Error::runtime(format!("expected a Lua mapping: {keys}")));
            };
            this.dispatch(command)
        });
        methods.add_method("notice", |_, this, ()| {
            Ok(this
                .app
                .notice()
                .map(str::to_owned)
                .or_else(|| notification(&this.runtime)))
        });
        methods.add_method_mut(
            "dialog",
            |lua, this, (width, height): (Option<u16>, Option<u16>)| {
                this.dialog(lua, width.unwrap_or(110), height.unwrap_or(30))
            },
        );
        methods.add_method_mut(
            "filter",
            |_, this, (text, mode): (String, Option<String>)| {
                let dialog = this
                    .app
                    .float()
                    .ok_or_else(|| Error::runtime("no dialog"))?;
                let mode = match mode.as_deref() {
                    None => dialog.mode,
                    Some("n") => Mode::Normal,
                    Some("i") => Mode::Insert,
                    _ => return Err(Error::runtime("expected mode n or i")),
                };
                this.dispatch(Command::Float(
                    dialog.id(),
                    FloatAction::Edit { text, mode },
                ))
            },
        );
        methods.add_method_mut("close", |_, this, ()| {
            let dialog = this
                .app
                .float()
                .ok_or_else(|| Error::runtime("no dialog"))?;
            this.dispatch(Command::Float(dialog.id(), FloatAction::Close))
        });
        methods.add_method_mut("click", |_, this, row: usize| {
            let command = click_command(
                &mut this.runtime,
                &mut this.app,
                this.dialog_size,
                row.checked_sub(1)
                    .ok_or_else(|| Error::runtime("rows start at 1"))?,
            )
            .ok_or_else(|| Error::runtime("no clickable dialog row"))?;
            this.dispatch(command)
        });
        methods.add_method_mut(
            "key_preview",
            |lua, this, (prefix, global, width, height): (String, Option<bool>, Option<u16>, Option<u16>)| {
                let mut pending=PendingKeys::default();
                let hint=if !global.unwrap_or(false) && this.app.focused_list().is_some_and(|l| l.document.is_some()){
                    for ch in prefix.chars(){ pending.push_for(&this.app,ch,|_|None); }
                    pending.hint()
                }else{None};
                let text_mode=hint.as_ref().map(|(_,operator)|if *operator {"o"} else if this.app.visual_selection() {"x"} else {"n"});
                let prefix=hint.map_or(prefix,|h| h.0);
                let (views, _) = this.runtime.passive_floats(
                    &mut this.app, width.unwrap_or(90), height.unwrap_or(16),
                    Some(naive_ui::KeyPreview{prefix:&prefix, global:global.unwrap_or(false),text_mode}),
                );
                this.check_error()?;
                let Some(view) = views.last() else { return Ok(None) };
                let mut title = String::new();
                let mut text = String::new();
                for (_, node) in &view.views {
                    match node {
                        FloatNode::Frame(naive_ui::FrameView {title: spans, ..}) => title.extend(spans.iter().map(|s| s.text.as_str())),
                        FloatNode::Text {lines, ..} => text.extend(lines.iter().flat_map(|l| &l.spans).map(|s| s.text.as_str())),
                        _ => {}
                    }
                }
                let table = lua.create_table()?;
                table.set("title", title.trim())?;
                table.set("text", text)?;
                Ok(Some(table))
            },
        );
        methods.add_method_mut("turn", |_, this, (text, reply): (String, String)| {
            use naive_client::{AgentEvent, Change, Outcome};
            let session = this
                .app
                .current()
                .ok_or_else(|| Error::runtime("no session"))?
                .id;
            this.app.dispatch(Command::SetDraft { session, text });
            this.app.dispatch(Command::Submit);
            let run = this
                .app
                .current()
                .unwrap()
                .active_turn()
                .ok_or_else(|| Error::runtime("no turn"))?
                .id;
            for change in [
                Change::Started(sessions::conversation(session.index() + 1)),
                Change::Delta {
                    item: format!("reply-{}", run.index),
                    text: reply,
                },
                Change::Finished(Outcome::Completed),
            ] {
                this.runtime
                    .update(&mut this.app, Msg::Agent(AgentEvent::turn(run, change)));
            }
            this.runtime.compose(&mut this.app, 100, 24);
            this.dispatch(Command::Normal)
        });
        methods.add_method_mut("open_deferred", |_, this, path: String| {
            let (id, _) = this
                .app
                .create_shared(
                    path.into(),
                    naive_client::NewSession {
                        prepare: true,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(Error::runtime)?;
            this.runtime.projection_changed();
            Ok(id.index() + 1)
        });
        methods.add_method_mut("begin_setup", |_, this, step: Option<String>| {
            let id = this
                .app
                .current()
                .ok_or_else(|| Error::runtime("no current session"))?
                .id;
            let started = this.app.begin_setup(id);
            if let Some(step) = step {
                this.app.report_setup(id, step);
            }
            this.runtime.projection_changed();
            Ok(started)
        });
        methods.add_method_mut("fail_setup", |_, this, reason: String| {
            let id = this
                .app
                .current()
                .ok_or_else(|| Error::runtime("no current session"))?
                .id;
            this.app.fail_setup(id, reason);
            this.runtime.projection_changed();
            Ok(())
        });
        methods.add_method_mut("focus_transcript", |_, this, ()| {
            let panel = this.app.panels.transcript();
            this.dispatch(Command::FocusPanel(panel))
        });
        methods.add_method_mut("doc_enter", |_, this, ()| {
            let mut pending = PendingKeys::default();
            let cmd = pending
                .push_for(&this.app, '\r', |_| None)
                .ok_or_else(|| Error::runtime("no <CR> document binding on focused panel"))?;
            this.dispatch(cmd)
        });
        methods.add_method_mut("insert", |_, this, ()| {
            this.runtime.compose(&mut this.app, 100, 24);
            this.check_error()?;
            this.dispatch(Command::EditField(this.app.panels.prompt()))
        });
        methods.add_method_mut("normal", |_, this, ()| this.dispatch(Command::Normal));
        methods.add_method_mut("input_key", |_, this, key: String| {
            use naive_client::InputAction;
            let action = match key.as_str() {
                "<CR>" => InputAction::Submit,
                "<Tab>" => InputAction::Control('\t'),
                "<Esc>" => InputAction::Control('\x1b'),
                "<Up>" => InputAction::Up,
                "<Down>" => InputAction::Down,
                _ => match naive_client::Keymap::control_chord(&key) {
                    Some(ch) => InputAction::Control(ch),
                    None => return Err(Error::runtime(format!("unknown input key: {key}"))),
                },
            };
            this.dispatch(Command::Input(this.app.panel(), action))
        });
        methods.add_method_mut(
            "passive_floats",
            |lua, this, (width, height): (Option<u16>, Option<u16>)| {
                let (views, _) = this.runtime.passive_floats(
                    &mut this.app,
                    width.unwrap_or(100),
                    height.unwrap_or(24),
                    None,
                );
                this.check_error()?;
                let out = lua.create_table()?;
                for view in views {
                    let entry = lua.create_table()?;
                    entry.set("x", view.bounds.x)?;
                    entry.set("y", view.bounds.y)?;
                    entry.set("width", view.bounds.width)?;
                    entry.set("height", view.bounds.height)?;
                    entry.set("background", view.background.as_str())?;
                    let rows = lua.create_table()?;
                    let clickable = lua.create_table()?;
                    let scrollable = lua.create_table()?;
                    for (vi, (_, node)) in view.views.iter().enumerate() {
                        if let FloatNode::Text {
                            lines,
                            clickable: click,
                            scrollable: scroll,
                            ..
                        } = node
                        {
                            for line in lines {
                                let text: String =
                                    line.spans.iter().map(|s| s.text.as_str()).collect();
                                rows.raw_push(text)?;
                            }
                            if *click {
                                clickable.raw_push(vi + 1)?;
                            }
                            if *scroll {
                                scrollable.raw_push(vi + 1)?;
                            }
                        }
                    }
                    entry.set("rows", rows)?;
                    entry.set("clickable", clickable)?;
                    entry.set("scrollable", scrollable)?;
                    out.raw_push(entry)?;
                }
                Ok(out)
            },
        );
        methods.add_method_mut(
            "click_passive",
            |_, this, (float, view, row): (usize, usize, usize)| {
                let action = naive_client::FloatAction::Click {
                    view: view.saturating_sub(1),
                    row: row.saturating_sub(1),
                };
                this.dispatch(Command::PassiveFloat(float.saturating_sub(1), action))
            },
        );
        methods.add_method_mut(
            "scroll_passive",
            |_, this, (float, view, step): (usize, usize, isize)| {
                let action = naive_client::FloatAction::Scroll {
                    view: view.saturating_sub(1),
                    step,
                    at: naive_client::Pointer {
                        column: 0,
                        row: 0,
                        width: 1,
                        height: 1,
                    },
                };
                this.dispatch(Command::PassiveFloat(float.saturating_sub(1), action))
            },
        );
        methods.add_method("draft_text", |_, this, ()| {
            Ok(this
                .app
                .current()
                .map(|s| s.draft.clone())
                .unwrap_or_default())
        });
        methods.add_method_mut("draft", |_, this, text: String| {
            let session = this
                .app
                .current()
                .ok_or_else(|| Error::runtime("no current session"))?
                .id;
            this.dispatch(Command::SetDraft { session, text })
        });
        methods.add_method_mut("submit", |_, this, ()| {
            this.runtime.compose(&mut this.app, 100, 24);
            this.check_error()?;
            this.dispatch(Command::EditField(this.app.panels.prompt()))?;
            this.dispatch(Command::Submit)
        });
        methods.add_method_mut("panes", |lua, this, (width, height): (u16, u16)| {
            let panes = this.runtime.compose(&mut this.app, width, height);
            let rows = lua.create_table()?;
            for pane in panes {
                let row = lua.create_table()?;
                let bounds = lua.create_table()?;
                bounds.set("x", pane.bounds.x)?;
                bounds.set("y", pane.bounds.y)?;
                bounds.set("width", pane.bounds.width)?;
                bounds.set("height", pane.bounds.height)?;
                row.set("bounds", bounds)?;
                if let Some(text) = pane.text() {
                    let spans = lua.create_table()?;
                    for (span, clickable) in text
                        .lines
                        .iter()
                        .flat_map(|line| &line.spans)
                        .zip(&text.clickable)
                    {
                        let part = lua.create_table()?;
                        part.set("text", span.text.as_str())?;
                        part.set("style", span.style.as_str())?;
                        part.set("clickable", *clickable)?;
                        spans.raw_push(part)?;
                    }
                    row.set("spans", spans)?;
                }
                row.set(
                    "key",
                    this.app.panels.get(pane.id).and_then(|p| p.local_key()),
                )?;
                row.set("focused", this.app.panel() == pane.id)?;
                row.set("prompt", this.app.panels.prompt() == pane.id)?;
                row.set("transcript", this.app.panels.transcript() == pane.id)?;
                if let Some(view) = pane.document() {
                    let shown = lua.create_table()?;
                    for line in &view.rows {
                        let part = lua.create_table()?;
                        part.set("item", &*line.geometry.item)?;
                        let text = line.line.spans.iter().map(|s| s.text.as_str());
                        part.set("text", text.collect::<String>())?;
                        shown.raw_push(part)?;
                    }
                    row.set("rows", shown)?;
                }
                if let Some(text) = pane.text() {
                    row.set(
                        "lines",
                        text.lines
                            .iter()
                            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>())
                            .collect::<Vec<_>>(),
                    )?;
                }
                if let Some(input) = pane.input() {
                    row.set("vim", input.vim)?;
                    row.set("margin_top", pane.frame.map_or(0, |(_, margin)| margin))?;
                }
                rows.push(row)?;
            }
            this.check_error()?;
            Ok(rows)
        });
        methods.add_method_mut("exit_terminal", |_, this, id: u64| {
            this.app.terminal_exited(ResourceId::Terminal(id));
            this.check_error()
        });
        methods.add_method_mut("click_span", |_, this, (key, index): (String, i64)| {
            let panel = this
                .app
                .panels
                .iter()
                .find(|(_, p)| p.passive && p.local_key() == Some(&key))
                .map(|(id, _)| id)
                .ok_or_else(|| Error::runtime(format!("missing text: {key}")))?;
            this.dispatch(Command::Activate(panel, Some(ItemId::Integer(index - 1))))
        });
        methods.add_method_mut("select", |_, this, (key, id): (String, mlua::Value)| {
            let id = match id {
                mlua::Value::Integer(n) => ItemId::Integer(n),
                mlua::Value::String(text) => ItemId::Text(text.to_str()?.to_owned()),
                _ => return Err(Error::runtime("expected an item ID")),
            };
            this.runtime.compose(&mut this.app, 100, 24);
            let panel = this
                .app
                .panels
                .iter()
                .find(|(_, p)| p.local_key() == Some(&key) && p.list().is_some())
                .map(|(id, _)| id)
                .ok_or_else(|| Error::runtime(format!("missing document: {key}")))?;
            this.dispatch(Command::FocusPanel(panel))?;
            let item = match id {
                ItemId::Integer(n) => n.to_string(),
                ItemId::Text(text) => text,
            };
            move_to(&mut this.runtime, &mut this.app, &key, &item);
            this.runtime.compose(&mut this.app, 100, 24);
            this.check_error()
        });
        methods.add_method("focused", |_, this, ()| {
            Ok(this
                .app
                .panels
                .get(this.app.panel())
                .and_then(|p| p.key.as_ref().map(ToString::to_string)))
        });
        methods.add_method_mut("list_ids", |lua, this, key: String| {
            let panes = this.runtime.compose(&mut this.app, 100, 24);
            if let Some((_, view)) = document_pane(panes, &this.app, &key) {
                let ids = lua.create_table()?;
                for item in view.rows.iter().map(|row| &*row.geometry.item) {
                    match item.parse::<i64>() {
                        Ok(id) => ids.push(id)?,
                        Err(_) => ids.push(item)?,
                    }
                }
                return Ok(ids);
            }
            Err(Error::runtime(format!("missing document: {key}")))
        });
    }
}

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/tests");

fn load_spec(path: &Path) -> Result<(TestApp, Table)> {
    let config = parse(&format!(
        "package.path = {DIR:?} .. '/?.lua'; dofile({path:?})"
    ))?;
    let lua = &config.runtime.lua;
    let suite: Table = lua.globals().get::<Function>("require")?.call("test")?;
    suite.set("host", &config.runtime.lent)?;
    let mut app = App::default();
    config.runtime.bind_hooks(&mut app);
    app.keymap = config.keymap;
    app.panels = config.panels;
    Ok((
        TestApp {
            app,
            runtime: config.runtime,
            dialog_size: (110, 30),
        },
        suite.get("cases")?,
    ))
}

fn run_spec(path: &Path, failures: &mut Vec<String>) -> Result<()> {
    let file = path.file_name().unwrap().to_string_lossy();
    let (mut host, mut cases) = load_spec(path)?;
    let mut names = cases
        .pairs::<String, Function>()
        .map(|pair| pair.map(|(name, _)| name))
        .collect::<Result<Vec<_>>>()?;
    if names.is_empty() {
        return Err(Error::runtime("no cases registered"));
    }
    names.sort();
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            (host, cases) = load_spec(path)?;
        }
        let run: Function = cases.get(name.as_str())?;
        let lua = host.runtime.lua.clone();
        eprintln!("{file} / {name}");
        if let Err(err) =
            lua.scope(|scope| run.call::<()>(scope.create_userdata_ref_mut(&mut host)?))
        {
            failures.push(format!("{file} / {name}\n{err}"));
        }
    }
    Ok(())
}

#[test]
fn lua_specs() {
    let mut specs = fs::read_dir(DIR)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with("_spec.lua"))
        .collect::<Vec<_>>();
    specs.sort();
    assert!(!specs.is_empty(), "no Lua specs in {DIR}");
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let failures = std::thread::scope(|scope| {
        let jobs: Vec<_> = specs
            .chunks(specs.len().div_ceil(workers))
            .map(|chunk| {
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    for path in chunk {
                        if let Err(err) = run_spec(path, &mut failures) {
                            failures.push(format!("{}: {err}", path.display()));
                        }
                    }
                    failures
                })
            })
            .collect();
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
