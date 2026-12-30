//! One text input stream per focused reader or draft. Keep the parsed
//! register/count/operator separate from keys still eligible for mapping.
use super::{Grammar, Scope, checked_range};
use mlua::{Error, Value};
use mlua::{Function, Result, Table};
use naive_client::modal::{ModalAction, Mode, Op, Surface, Target};
use naive_client::{
    Binding,
    modal::{Shape, Step, TextStream, TextView},
};
use std::collections::VecDeque;
use std::{cell::RefCell, rc::Rc};

impl Grammar {
    fn defer(&self, run: Function) -> u64 {
        let id = self.serial.get() + 1;
        self.serial.set(id);
        self.deferred.replace(Some((id, run)));
        id
    }
    pub fn take_action(&self, id: u64) -> Result<Function> {
        self.deferred
            .borrow_mut()
            .take_if(|(n, _)| *n == id)
            .map(|(_, f)| f)
            .ok_or_else(|| Error::runtime("Expired mapping"))
    }
}

enum Match {
    Complete(String, Table),
    Prefix,
    Miss,
}

impl Grammar {
    fn visit(
        &self,
        frame: Option<&Table>,
        mode: &str,
        layer: u8,
        mut offer: impl FnMut(&str, &Table),
    ) -> Result<()> {
        if layer == 0 {
            if let Some(frame) = frame {
                let local = frame.get::<Table>("maps")?.get::<Table>(mode)?;
                for pair in local.pairs::<String, Table>() {
                    let (key, entry) = pair?;
                    offer(
                        &key.replace("<leader>", &self.bindings.leader.get().to_string())
                            .replace("<Tab>", "\t")
                            .replace("<CR>", "\r"),
                        &entry,
                    );
                }
            } else if matches!(mode, "x" | "o")
                && let Some(local) = self
                    .bindings
                    .maps
                    .borrow()
                    .get(&(Scope::Draft, mode == "o"))
            {
                for (key, entry) in local {
                    offer(key, entry);
                }
            }
        } else {
            for ((default, m, key), entry) in self.layers.borrow().iter() {
                if m == mode
                    && *default == (layer == 2)
                    && !key.contains("<C-")
                    && !key.contains("<c-")
                    && !(key.starts_with('<') && key.contains('>'))
                {
                    offer(key, entry)
                }
            }
        }
        Ok(())
    }

    fn lookup(
        &self,
        frame: Option<&Table>,
        mode: &str,
        prefix: &str,
        remap: bool,
    ) -> Result<Match> {
        for layer in if remap { 0..3 } else { 2..3 } {
            let mut result = Match::Miss;
            self.visit(frame, mode, layer, |key, entry| {
                if prefix.starts_with(key) {
                    if !matches!(&result,Match::Complete(k,_) if k.len()<=key.len()) {
                        result = Match::Complete(key.into(), entry.clone());
                    }
                } else if key.starts_with(prefix) && matches!(result, Match::Miss) {
                    result = Match::Prefix;
                }
            })?;
            if !matches!(result, Match::Miss) {
                return Ok(result);
            }
        }
        Ok(Match::Miss)
    }

    pub(crate) fn text_hints(
        &self,
        generation: Option<i64>,
        mode: &str,
        prefix: &str,
        matches: &Table,
    ) -> Result<()> {
        let frame = generation
            .map(|id| {
                self.lent
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .get::<Function>("reader_frame")?
                    .call::<Option<Table>>(id)
            })
            .transpose()?
            .flatten();
        let mut candidates = std::collections::BTreeMap::new();
        for layer in 0..3 {
            self.visit(frame.as_ref(), mode, layer, |key, entry| {
                if key.starts_with(prefix)
                    && key != prefix
                    && !key.contains(|c: char| c.is_control() && c != '\t')
                {
                    candidates
                        .entry(key.to_owned())
                        .or_insert_with(|| entry.clone());
                }
            })?;
        }
        for (key, entry) in candidates {
            if matches!(self.lookup(frame.as_ref(),mode,&key,true)?,Match::Complete(k,_) if k==key)
            {
                let suffix = &key[prefix.len()..];
                let desc = entry.get::<Option<String>>(3)?.or(entry.get("motion")?);
                let hint = self.lua.create_table()?;
                hint.set("keys", suffix.replace('\t', "<Tab>"))?;
                hint.set("desc", desc)?;
                matches.raw_push(hint)?;
            }
        }
        Ok(())
    }
}

struct Custom {
    keys: String,
    base: String,
    run: Function,
    default: Option<String>,
}

#[derive(Default)]
struct Reply {
    tail: VecDeque<(char, bool)>,
    operator: Option<Custom>,
    motion: Option<ModalAction>,
}

pub(super) struct Stream {
    grammar: Rc<Grammar>,
    reply: Rc<RefCell<Reply>>,
    base: String,
    queue: VecDeque<(char, bool)>,
    operator: Option<String>,
    more: bool,
    origin: Option<(Table, u64, String)>,
    literal: bool,
    register: bool,
    expansions: usize,
}

fn shape(name: &str) -> Result<Shape> {
    match name {
        "character" => Ok(Shape::Character),
        "line" => Ok(Shape::Line),
        "block" => Ok(Shape::Block),
        _ => Err(Error::runtime("expected character, line or block")),
    }
}

struct Context {
    ctx: Table,
    offset: Option<Function>,
    size: usize,
    at: usize,
    frame: Option<Table>,
}

impl Context {
    fn point(&self, pos: Value) -> Result<usize> {
        if let Some(offset) = &self.offset {
            return offset.call(pos);
        }
        let Value::Integer(i) = pos else {
            return Err(Error::runtime("expected a draft byte position"));
        };
        if i < 1 || i as usize > self.size + 1 {
            return Err(Error::runtime("outside draft"));
        }
        Ok(i as usize - 1)
    }
    fn target(
        &self,
        result: Value,
        last: Option<usize>,
        mut cmd: ModalAction,
    ) -> Result<Option<ModalAction>> {
        let (first, last, shape, inclusive, motion) = match result {
            Value::Table(t) => {
                let motion = match t.get::<String>("kind")?.as_str() {
                    "motion" => true,
                    "range" if cmd.action != Op::Move || self.frame.is_some() => {
                        if cmd.action == Op::Move {
                            cmd.action = Op::Select;
                        }
                        false
                    }
                    "none" | "handled" => return Ok(None),
                    _ => return Err(Error::runtime("invalid mapping result")),
                };
                let first = if motion && self.frame.is_some() {
                    self.point(self.ctx.get("cursor")?)?
                } else if motion {
                    self.at
                } else {
                    self.point(t.get("first")?)?
                };
                let last = self.point(t.get("last")?)?;
                let inclusive = match t.get::<String>("rule")?.as_str() {
                    "inclusive" => true,
                    "exclusive" => false,
                    _ => return Err(Error::runtime("invalid end rule")),
                };
                (
                    first,
                    last,
                    shape(&t.get::<String>("shape")?)?,
                    inclusive,
                    motion,
                )
            }
            Value::Integer(a) if self.offset.is_none() && last.is_some() => {
                let (a, b) = checked_range((Some(a as usize), last), self.size)?.unwrap();
                (a - 1, b, Shape::Character, false, false)
            }
            _ => return Ok(None),
        };
        if motion && cmd.action == Op::Select {
            cmd.action = Op::Move;
        }
        cmd.target = Target::Span {
            first,
            last,
            shape,
            inclusive,
            motion,
        };
        Ok(Some(cmd))
    }
}

fn document_action(
    frame: &Table,
    cmd: ModalAction,
    operator: Option<Function>,
    resume: Option<Function>,
    range: Value,
) -> Result<Function> {
    frame.get::<Function>("input")?.bind((
        crate::document::Resolved(cmd),
        Value::Nil,
        operator,
        resume,
        range,
    ))
}

impl Stream {
    pub fn new(grammar: Rc<Grammar>) -> Self {
        Self {
            grammar,
            reply: Default::default(),
            base: String::new(),
            queue: Default::default(),
            operator: None,
            more: false,
            origin: None,
            literal: false,
            register: false,
            expansions: 0,
        }
    }

    fn context(
        &self,
        view: &TextView,
        frame: Option<Table>,
        mode: Mode,
        cmd: &ModalAction,
    ) -> Result<Context> {
        let g = &self.grammar;
        let (ctx, offset, at, size) = if let Some(frame) = &frame {
            let (t, offset): (Table, Function) = frame.get::<Function>("context")?.call(())?;
            let at = if let Some(p) = t.get::<Option<Table>>("cursor")? {
                offset.call(p)?
            } else {
                0
            };
            (t, Some(offset), at, 0)
        } else if let TextView::Draft {
            text,
            revision,
            cursor,
            anchor,
        } = view
        {
            let t = g.lua.create_table()?;
            t.set("text", *text)?;
            t.set("revision", *revision)?;
            t.set("cursor", cursor + 1)?;
            t.set("anchor", anchor.map(|p| p + 1))?;
            t.set("scope", "draft")?;
            t.set("size", text.len())?;
            (t, None, *cursor, text.len())
        } else {
            return Err(Error::runtime("stale reader"));
        };
        let name = match mode {
            Mode::Normal => "n",
            Mode::Visual(shape) => {
                ctx.set("shape", crate::document::name(shape))?;
                "x"
            }
            Mode::OperatorPending => "o",
        };
        ctx.set("mode", name)?;
        ctx.set("count", cmd.count.max(1))?;
        ctx.set("count_given", cmd.count != 0)?;
        ctx.set("register", cmd.register.map(|c| c.to_string()))?;
        ctx.set("operator", self.operator.as_deref())?;
        let ctx = g
            .lent
            .borrow()
            .as_ref()
            .unwrap()
            .get::<Function>("key_context")?
            .call(ctx)?;
        Ok(Context {
            ctx,
            offset,
            at,
            size,
            frame,
        })
    }

    pub(super) fn refresh(
        &mut self,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        visual: Option<(usize, Shape)>,
    ) -> Result<Option<ModalAction>> {
        let Some((key, id)) = &cmd.reader_key else {
            return Ok(None);
        };
        let (name, mode) = match visual {
            Some((_, shape)) => ("x", Mode::Visual(shape)),
            None => ("o", Mode::OperatorPending),
        };
        let Match::Complete(_, entry) = self.grammar.lookup(None, name, key, true)? else {
            return Ok(None);
        };
        if entry.get::<u64>("version")? != *id {
            return Ok(None);
        }
        let run: Function = entry.get(2)?;
        self.operator = cmd.operator.map(|ch| ch.to_string());
        let ctx = self.context(
            &TextView::Draft {
                text,
                revision: 0,
                cursor,
                anchor: visual.map(|v| v.0),
            },
            None,
            mode,
            cmd,
        )?;
        let (value, end) = run.call(ctx.ctx.clone())?;
        ctx.target(value, end, cmd.clone())
    }

    fn expand(&mut self, keys: &str, remap: bool) -> Result<()> {
        self.expansions += 1;
        if self.expansions > 64 || keys.len() + self.queue.len() > 4096 {
            return Err(Error::runtime(
                "Recursive mapping or expansion limit exceeded",
            ));
        }
        let keys = keys
            .replace("<leader>", &self.grammar.bindings.leader.get().to_string())
            .replace("<Esc>", "\x1b")
            .replace("<CR>", "\r")
            .replace("<C-v>", "\x16")
            .replace("<C-r>", "\x12");
        for ch in keys.chars().rev() {
            self.queue.push_front((ch, remap));
        }
        Ok(())
    }

    fn continuation(&self, mut tail: VecDeque<(char, bool)>) -> Result<Option<Function>> {
        if tail.is_empty() {
            return Ok(None);
        }
        let reply = Rc::downgrade(&self.reply);
        self.grammar
            .lua
            .create_function_mut(move |_, ()| {
                if let Some(reply) = reply.upgrade() {
                    reply.borrow_mut().tail = std::mem::take(&mut tail);
                }
                Ok(())
            })
            .map(Some)
    }

    fn finish(&mut self, frame: Option<&Table>, cmd: ModalAction) -> Result<Step> {
        self.finish_range(frame, cmd, Value::Nil)
    }

    /// Hand the document the range returned by an object along with its target.
    fn finish_range(
        &mut self,
        frame: Option<&Table>,
        mut cmd: ModalAction,
        range: Value,
    ) -> Result<Step> {
        let custom = self.reply.borrow_mut().operator.take();
        let run = custom.map(|op| op.run);
        if run.is_some() {
            cmd.action = Op::Operator;
        }
        if frame.is_some() && matches!(cmd.action, Op::Delete | Op::Change | Op::Edit | Op::Ignore)
        {
            return Ok(Step::Action(ModalAction::new(Op::Ignore)));
        }
        if let Some(frame) = frame {
            let tail = std::mem::take(&mut self.queue);
            let resume = self.continuation(tail)?;
            return Ok(self.action(document_action(frame, cmd, run, resume, range)?));
        } else if let Some(run) = run {
            cmd.callback = Some(self.grammar.defer(run));
        }
        Ok(Step::Action(cmd))
    }

    fn action(&self, run: Function) -> Step {
        let mut cmd = ModalAction::new(Op::Callback);
        let ticket = self.grammar.defer(run);
        cmd.callback = Some(ticket);
        cmd.target = Target::Deferred(ticket);
        Step::Action(cmd)
    }

    fn parse(&self, view: &TextView, mode: Mode, keys: &str) -> Result<Option<ModalAction>> {
        match view {
            TextView::Reader(_) => self.grammar.reader_command(keys, mode),
            TextView::Draft { text, .. } => self.grammar.resolve(
                Surface::Draft {
                    empty: text.is_empty(),
                },
                keys,
                mode,
                false,
            ),
        }
    }

    fn defer_mapping(
        &self,
        ctx: Context,
        cmd: ModalAction,
        run: Function,
        lhs: String,
        name: &'static str,
        tail: VecDeque<(char, bool)>,
    ) -> Result<Step> {
        let g = &self.grammar;
        let lent = g.lent.borrow().as_ref().unwrap().clone();
        let frame = &ctx.frame;
        let base = self.base.clone();
        let resume = if frame.is_some() {
            self.continuation(tail.clone())?
        } else {
            None
        };
        let reply = Rc::downgrade(&self.reply);
        let table = ctx.ctx.clone();
        let custom = if name == "o" {
            self.reply.borrow_mut().operator.take()
        } else {
            None
        };
        let operator = lent.get::<Function>("key_operator")?;
        let valid = frame
            .as_ref()
            .map(|f| f.get::<Function>("valid"))
            .transpose()?;
        let finish = g.lua.create_function(
            move |_, (value, last, current): (Value, Option<usize>, Option<Table>)| {
                let resumed = current
                    .map(|frame| {
                        let (ctx, offset): (Table, Function) =
                            frame.get::<Function>("context")?.call(())?;
                        Ok::<_, Error>(Context {
                            ctx,
                            offset: Some(offset),
                            at: 0,
                            size: 0,
                            frame: Some(frame),
                        })
                    })
                    .transpose()?;
                let ctx = resumed.as_ref().unwrap_or(&ctx);
                if let Value::Table(t) = &value
                    && t.get::<Option<String>>("kind")?.as_deref() == Some("operator")
                    && name == "n"
                {
                    let Some(reply) = reply.upgrade() else {
                        return Ok(None);
                    };
                    let run = operator.bind((t.get::<Function>("run")?, ctx.ctx.clone()))?;
                    reply.borrow_mut().tail = tail.clone();
                    reply.borrow_mut().operator = Some(Custom {
                        keys: lhs.clone(),
                        base: base.clone(),
                        run,
                        default: t.get("default")?,
                    });
                } else if let Some(target) = ctx.target(value.clone(), last, cmd.clone())? {
                    if let Some(frame) = &ctx.frame {
                        let mut target = target;
                        if custom.is_some() {
                            target.action = Op::Operator;
                        }
                        return document_action(
                            frame,
                            target,
                            custom.as_ref().map(|op| op.run.clone()),
                            resume.clone(),
                            value,
                        )
                        .map(Some);
                    }
                    let Some(reply) = reply.upgrade() else {
                        return Ok(None);
                    };
                    reply.borrow_mut().tail = tail.clone();
                    reply.borrow_mut().motion = Some(target);
                }
                Ok(None)
            },
        )?;
        Ok(self.action(
            lent.get::<Function>("key_action")?
                .bind((run, table, valid, finish))?,
        ))
    }

    fn resolve(&mut self, view: TextView, mode: Mode, ch: char) -> Result<Step> {
        let g = self.grammar.clone();
        let lent = g.lent.borrow().as_ref().unwrap().clone();
        let frame = match view {
            TextView::Reader(id) => Some(lent.get::<Function>("reader_frame")?.call::<Table>(id)?),
            _ => None,
        };
        let mode = match (&frame, mode) {
            (Some(f), Mode::Visual(_)) => {
                Mode::Visual(shape(&f.get::<Table>("reader")?.get::<String>("shape")?)?)
            }
            _ => mode,
        };
        if let Some(frame) = &frame {
            let origin = (
                frame.get::<Table>("buffer")?,
                frame.get::<u64>("revision")?,
                frame.get::<String>("key")?,
            );
            if self.more && self.origin.as_ref() != Some(&origin) {
                return Ok(Step::Pass);
            }
            self.origin = Some(origin);
        }
        if !self.more && ch == '\x1b' && self.pending() {
            return Ok(Step::Action(ModalAction::new(Op::Ignore)));
        }
        if let Some(custom) = &self.reply.borrow().operator
            && self.operator.is_none()
        {
            self.operator = Some(custom.keys.clone());
            self.base.clone_from(&custom.base);
            self.base.push('y');
        }
        if !self.more {
            self.queue.push_back((ch, true));
        }
        let mut claimed =
            std::mem::take(&mut self.more) || !self.base.is_empty() || self.queue.len() > 1;
        loop {
            let waiting = if self.operator.is_some() {
                Mode::OperatorPending
            } else {
                mode
            };
            let name = match waiting {
                Mode::Normal => "n",
                Mode::Visual(_) => "x",
                Mode::OperatorPending => "o",
            };
            let Some(&(first, remap)) = self.queue.front() else {
                return Ok(Step::Pending(waiting));
            };
            let prefix: String = self.queue.iter().map(|p| p.0).collect();
            let count = first.is_ascii_digit()
                && (first != '0' || self.base.ends_with(|c: char| c.is_ascii_digit()));
            let builtin = self.literal
                || self.register
                || first == '\x1b'
                || count && self.base.ends_with(|c: char| c.is_ascii_digit());
            if !builtin && let Some(op) = &self.operator {
                if op.starts_with(&prefix) && *op != prefix {
                    return Ok(Step::Pending(waiting));
                }
                if prefix.starts_with(op) {
                    self.queue.drain(..op.chars().count());
                    let default = self
                        .reply
                        .borrow()
                        .operator
                        .as_ref()
                        .and_then(|o| o.default.clone());
                    if let Some(keys) = default {
                        self.expand(&keys, remap)?;
                        continue;
                    }
                    let head = self
                        .base
                        .trim_end_matches(|c: char| c.is_ascii_digit())
                        .chars()
                        .last()
                        .unwrap();
                    let Some(cmd) = self.parse(&view, mode, &format!("{}{head}", self.base))?
                    else {
                        return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                    };
                    return self.finish(frame.as_ref(), cmd);
                }
            }
            if !builtin {
                let found = g.lookup(frame.as_ref(), name, &prefix, remap)?;
                if matches!(found, Match::Prefix) {
                    return Ok(Step::Pending(waiting));
                }
                if let Match::Complete(lhs, entry) = found {
                    if !claimed
                        && matches!(view, TextView::Draft { text: "", .. })
                        && name == "n"
                        && entry.get::<bool>("default")?
                        && !entry.get::<bool>("expr")?
                        && entry.get::<Value>(2)?.is_function()
                        && self.parse(&view, mode, &lhs)?.is_none()
                    {
                        return Ok(Step::Pass);
                    }
                    claimed = true;
                    self.queue.drain(..lhs.chars().count());
                    if frame.is_none() && entry.get::<bool>("scope")? {
                        self.base.push_str(&lhs);
                        let Some(cmd) = g.parser(Scope::Draft).resolve(&self.base, mode)? else {
                            return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                        };
                        return self.finish(None, cmd);
                    }
                    let mut rhs = entry.get::<Value>(2)?;
                    let recursive = entry.get::<bool>("remap")?;
                    if let Some(motion) = entry.get::<Option<String>>("motion")? {
                        let mut cmd = self.parse(&view, mode, &self.base)?.unwrap_or_default();
                        cmd.action = cmd.pending_operator.unwrap_or(Op::Move);
                        cmd.target = Target::Primitive(motion);
                        return self.finish(frame.as_ref(), cmd);
                    }
                    if let Value::Function(run) = rhs {
                        let mut cmd = self.parse(&view, mode, &self.base)?.unwrap_or_default();
                        cmd.action = cmd.pending_operator.unwrap_or(if name == "x" {
                            Op::Select
                        } else {
                            Op::Move
                        });
                        let ctx = self.context(&view, frame.clone(), waiting, &cmd)?;
                        if entry.get::<bool>("target")? && ctx.ctx.get::<Value>("target")?.is_nil()
                        {
                            return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                        }
                        if entry.get::<bool>("expr")? {
                            rhs = run.call(ctx.ctx)?;
                        } else if name == "o" && frame.is_none() {
                            cmd.reader_key = Some((lhs, entry.get("version")?));
                            let (result, last): (Value, _) = run.call(ctx.ctx.clone())?;
                            let Some(target) = ctx.target(result.clone(), last, cmd)? else {
                                return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                            };
                            return self.finish_range(frame.as_ref(), target, result);
                        } else {
                            if name == "x" && frame.is_none() {
                                cmd.reader_key = Some((lhs.clone(), entry.get("version")?));
                            }
                            let tail = std::mem::take(&mut self.queue);
                            return self.defer_mapping(ctx, cmd, run, lhs, name, tail);
                        }
                    }
                    let Value::String(keys) = rhs else {
                        return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                    };
                    let keys = keys.to_str()?;
                    if let Some(command) = keys
                        .strip_prefix("<Cmd>")
                        .and_then(|s| s.strip_suffix("<CR>"))
                    {
                        if let Ok(binding) = Binding::named(command) {
                            return Ok(Step::Binding(binding));
                        }
                        return Ok(self.action(
                            lent.get::<Function>("run_command")?
                                .bind(command.to_string())?,
                        ));
                    }
                    if keys.is_empty() {
                        return Ok(Step::Action(ModalAction::new(Op::Ignore)));
                    }
                    self.expand(&keys, recursive && remap)?;
                    continue;
                }
            }
            self.queue.pop_front();
            if claimed && first == '\x1b' {
                self.reply.borrow_mut().operator = None;
                return self.finish(frame.as_ref(), ModalAction::new(Op::Cancel));
            }
            let register = std::mem::take(&mut self.register);
            self.base.push(first);
            let Some(cmd) = self.parse(&view, mode, &self.base)? else {
                return Ok(if claimed || frame.is_some() {
                    Step::Action(ModalAction::new(Op::Ignore))
                } else {
                    Step::Pass
                });
            };
            if let Op::Pending(next) = cmd.action {
                let op = cmd.operator.is_some() || next == Mode::OperatorPending;
                let start_op = op && self.operator.is_none();
                if start_op {
                    self.operator = Some(cmd.operator.unwrap_or(first).to_string())
                }
                self.register = self.base == "\"";
                self.literal = !(register || self.register || count || start_op);
                claimed = true;
                continue;
            }
            return self.finish(frame.as_ref(), cmd);
        }
    }
}

impl TextStream for Stream {
    fn key(&mut self, view: TextView, mode: Mode, ch: char) -> std::result::Result<Step, String> {
        if !self.pending() {
            self.reply = Default::default();
            self.expansions = 0;
        }
        if !self.reply.borrow().tail.is_empty() {
            self.queue = std::mem::take(&mut self.reply.borrow_mut().tail);
            self.more = true;
        }
        let result = self.resolve(view, mode, ch);
        if !matches!(result, Ok(Step::Pending(_))) {
            self.more = !self.queue.is_empty()
                && matches!(&result, Ok(Step::Action(cmd)) if cmd.callback.is_none()
                    && !matches!(cmd.action, Op::Ignore | Op::Callback | Op::Operator));
            if !self.more {
                self.queue.clear();
                if !matches!(&result, Ok(Step::Action(cmd)) if cmd.callback.is_some()) {
                    self.expansions = 0;
                }
            }
            self.literal = false;
            self.register = false;
            self.base.clear();
            if !matches!(&result, Ok(Step::Action(cmd)) if cmd.callback.is_some()) {
                self.reply = Default::default();
            }
            self.operator = None;
        }
        result.map_err(|e| e.to_string())
    }
    fn hint(&self) -> Option<(String, bool)> {
        if self.more || !self.pending() {
            return None;
        }
        let mut prefix: String = self.queue.iter().map(|p| p.0).collect();
        if self.literal {
            prefix.insert(0, self.base.chars().last()?);
        }
        Some((
            prefix,
            self.operator.is_some() || self.reply.borrow().operator.is_some(),
        ))
    }

    fn discard(&mut self, generation: i64, ch: char) -> Option<bool> {
        if let Some(op) = &self.reply.borrow().operator
            && self.operator.is_none()
        {
            self.operator = Some(op.keys.clone());
            self.base = op.base.clone();
            self.base.push('y');
        }
        let Some(op) = &self.operator else {
            return Some(false);
        };
        self.queue.push_back((ch, true));
        let suffix: String = self.queue.iter().map(|p| p.0).collect();
        if op.starts_with(&suffix) {
            return Some(op != &suffix);
        }
        let frame = self
            .grammar
            .lent
            .borrow()
            .as_ref()?
            .get::<Function>("reader_frame")
            .ok()?
            .call::<Table>(generation)
            .ok()?;
        if !self.literal {
            match self.grammar.lookup(Some(&frame), "o", &suffix, true).ok()? {
                Match::Prefix => return Some(true),
                Match::Complete(..) => return Some(false),
                Match::Miss => {}
            }
        }
        let keys = format!("{}{}", self.base, suffix);
        let cmd = self.grammar.reader_command(&keys, Mode::Normal).ok()??;
        Some(matches!(cmd.action, Op::Pending(_)))
    }

    fn queued(&self) -> Option<char> {
        self.more
            .then(|| self.queue[0].0)
            .or_else(|| self.reply.borrow().tail.front().map(|k| k.0))
    }
    fn pop_literal(&mut self) -> Option<char> {
        if !self.more {
            return None;
        }
        let (ch, _) = self.queue.pop_front()?;
        self.more = !self.queue.is_empty();
        Some(ch)
    }
    fn pending(&self) -> bool {
        self.queued().is_some()
            || !self.queue.is_empty()
            || !self.base.is_empty()
            || self.reply.borrow().operator.is_some()
    }
    fn take_motion(&mut self) -> Option<ModalAction> {
        self.reply.borrow_mut().motion.take()
    }
}
