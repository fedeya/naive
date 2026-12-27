//! Parse a prefix against the live binding tables. Readers never run here.
use super::{Bindings, Scope};
use mlua::{Result, Table, Value};
use naive_client::modal::{ModalAction, Mode, Op, Shape, Target};

const MAX_COUNT: usize = 9999;

fn count(input: &mut &str) -> usize {
    if input.starts_with('0') {
        return 0;
    }
    let mut n = 0;
    while let Some(digit @ b'0'..=b'9') = input.as_bytes().first().copied() {
        n = (10 * n + usize::from(digit - b'0')).min(MAX_COUNT);
        *input = &input[1..];
    }
    n
}

fn lookup(spec: &Table, group: &str, key: &str) -> Result<Option<String>> {
    match spec.raw_get::<Option<Table>>(group)? {
        Some(table) => table.raw_get(key),
        None => Ok(None),
    }
}

fn object(table: &Table, key: &str, text: bool) -> Result<Option<Target>> {
    Ok(match table.raw_get::<Value>(key)? {
        Value::Nil => None,
        _ if !text => Some(Target::Object(key.into())),
        Value::Function(_) => Some(Target::Object(key.into())),
        Value::String(name) => Some(Target::Primitive(name.to_str()?.to_string())),
        _ => {
            return Err(mlua::Error::runtime(
                "Expected an object reader or primitive",
            ));
        }
    })
}

fn partial(table: &Table, prefix: &str) -> Result<bool> {
    for pair in table.clone().pairs::<String, Value>() {
        if pair?.0.starts_with(prefix) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) struct Parser<'a> {
    pub lua: &'a mlua::Lua,
    pub bindings: &'a Bindings,
    pub scope: Scope,
    pub spec: &'a Table,
    pub hints: Option<&'a Table>,
}

impl Parser<'_> {
    fn hint(&self, suffix: &str, desc: Option<&str>) -> Result<()> {
        if let Some(hints) = self.hints
            && !suffix.is_empty()
        {
            let entry = self.lua.create_table()?;
            entry.set("keys", suffix)?;
            entry.set("desc", desc)?;
            hints.raw_push(entry)?;
        }
        Ok(())
    }

    fn mapped(&self, mode: Mode, prefix: &str, cmd: &mut ModalAction) -> Result<bool> {
        let maps = self.bindings.maps.borrow();
        let Some(map) = maps.get(&(self.scope, mode == Mode::OperatorPending)) else {
            return Ok(false);
        };
        if let Some(entry) = map.get(prefix) {
            cmd.target = Target::Mapping(prefix.into());
            if entry.get::<bool>("object")? {
                if matches!(mode, Mode::Visual(_)) {
                    cmd.action = Op::Select;
                }
            } else {
                cmd.action = Op::Callback;
            }
            return Ok(true);
        }
        let mut matched = false;
        for (key, entry) in map {
            if let Some(suffix) = key.strip_prefix(prefix) {
                self.hint(suffix, entry.get::<Option<String>>(3)?.as_deref())?;
                matched = true;
            }
        }
        if matched {
            cmd.action = Op::Pending(mode);
        }
        Ok(matched)
    }

    pub fn resolve(&self, keys: &str, mode: Mode) -> Result<Option<ModalAction>> {
        self.parse(keys, mode, true)
    }

    pub fn parse(&self, mut keys: &str, mode: Mode, mappings: bool) -> Result<Option<ModalAction>> {
        let visual = matches!(mode, Mode::Visual(_));
        let text = self.scope.text();
        if keys.ends_with('\x1b') {
            return Ok(if keys.len() > 1 {
                Some(ModalAction::new(Op::Ignore))
            } else {
                visual.then(|| ModalAction::new(Op::Cancel))
            });
        }
        let mut cmd = ModalAction::new(Op::Pending(mode));
        if let Some(rest) = keys.strip_prefix('"') {
            let Some(name) = rest.chars().next() else {
                return Ok(Some(cmd));
            };
            if !name.is_ascii_lowercase() {
                return Ok(None);
            }
            cmd.register = Some(name);
            keys = &rest[1..];
        }
        cmd.count = count(&mut keys);
        let Some(first) = keys.chars().next() else {
            return Ok(Some(cmd));
        };
        if visual && mappings && self.mapped(mode, keys, &mut cmd)? {
            return Ok(Some(cmd));
        }

        let head = &keys[..first.len_utf8()];
        let plugin = self
            .bindings
            .operators
            .borrow()
            .get(&first)
            .cloned()
            .filter(|_| self.scope != Scope::Field);
        let operator = if plugin.is_some() {
            Some(Op::Operator)
        } else {
            match lookup(self.spec, "operators", head)?.as_deref() {
                Some("delete") => Some(Op::Delete),
                Some("change") => Some(Op::Change),
                Some("yank") => Some(Op::Yank),
                Some(_) => return Err(mlua::Error::runtime("Unknown operator primitive")),
                None => None,
            }
        };
        let objects = self.spec.raw_get::<Table>("objects")?;
        let waiting = if let Some(op) = operator {
            cmd.operator = Some(first);
            cmd.action = op;
            if visual {
                cmd.target = Target::Selection;
                return Ok(Some(cmd));
            }
            keys = &keys[head.len()..];
            let second = count(&mut keys);
            if cmd.count != 0 || second != 0 {
                cmd.count = (cmd.count.max(1) * second.max(1)).min(MAX_COUNT);
            }
            let mapped = mappings && self.mapped(Mode::OperatorPending, keys, &mut cmd)?;
            if self.hints.is_some() {
                if keys.is_empty() {
                    self.hint(head, Some("Current item"))?;
                }
                for pair in objects.pairs::<String, Value>() {
                    let (key, _) = pair?;
                    if let Some(suffix) = key.strip_prefix(keys) {
                        let desc = lookup(self.spec, "descriptions", &key)?;
                        self.hint(suffix, Some(desc.as_deref().unwrap_or(&key)))?;
                    }
                }
            }
            if keys.is_empty() {
                cmd.pending_operator = Some(op);
                cmd.action = Op::Pending(Mode::OperatorPending);
                return Ok(Some(cmd));
            }
            if mapped {
                return Ok(Some(cmd));
            }
            if keys == head {
                cmd.target = match plugin.and_then(|op| op.default) {
                    Some(key) => object(&objects, &key, text)?,
                    None => None,
                }
                .unwrap_or(Target::Unit);
                return Ok(Some(cmd));
            }
            Mode::OperatorPending
        } else {
            let group = if visual { "visual" } else { "normal" };
            if let Some(name) = lookup(self.spec, group, keys)? {
                cmd.action = match name.as_str() {
                    "visual" => mode.toggle(Shape::Character),
                    "line" => mode.toggle(Shape::Line),
                    "block" => mode.toggle(Shape::Block),
                    "swap" => Op::Swap,
                    "ignore" => Op::Ignore,
                    "put" => Op::Put,
                    "before" => Op::Before,
                    "repeat" => Op::Repeat,
                    "delete" => Op::Delete,
                    "change" => Op::Change,
                    _ => {
                        cmd.target = Target::Primitive(name);
                        Op::Edit
                    }
                };
                return Ok(Some(cmd));
            }
            cmd.action = Op::Move;
            mode
        };

        if let Some(ch) = keys.chars().next()
            && let Some(motion) = lookup(self.spec, "arguments", &keys[..ch.len_utf8()])?
            && !(operator.is_some() && motion == "replace_char")
        {
            let mut chars = keys[ch.len_utf8()..].chars();
            cmd.argument = chars.next();
            if cmd.argument.is_none() {
                cmd.action = Op::Pending(waiting);
            }
            cmd.target = Target::Primitive(motion);
            return Ok(chars.next().is_none().then_some(cmd));
        }
        if operator.is_some() || visual {
            if let Some(obj) = object(&objects, keys, text)? {
                cmd.target = obj;
                cmd.action = operator.unwrap_or(Op::Select);
                return Ok(Some(cmd));
            }
            if partial(&objects, keys)? {
                return Ok(Some(ModalAction::new(Op::Pending(waiting))));
            }
        }
        let field = if operator.is_some() {
            "field_operator_motions"
        } else {
            "field_motions"
        };
        if self.scope == Scope::Field
            && let Some(name) = lookup(self.spec, field, keys)?
        {
            cmd.target = Target::Primitive(name);
            return Ok(Some(cmd));
        }
        let motions = self.spec.raw_get::<Table>("motions")?;
        if motions.contains_key(keys)? {
            cmd.target = if text {
                Target::Primitive(motions.raw_get(keys)?)
            } else {
                Target::Motion(keys.into())
            };
            return Ok(Some(cmd));
        }
        Ok(partial(&motions, keys)?.then(|| ModalAction::new(Op::Pending(waiting))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::Lua;
    use naive_client::modal::feed;

    struct Fixture {
        lua: Lua,
        spec: Table,
        bindings: Bindings,
    }

    impl Fixture {
        fn new() -> Result<Self> {
            let lua = Lua::new();
            let spec = lua
                .load(
                    r#"
            return {
                operators = { ["λ"] = "yank" },
                normal = { s = "block" },
                visual = { s = "block", l = "line" },
                motions = { ["0"] = "start" },
                arguments = { f = "f" },
                objects = { ix = function() error("reader ran during parsing") end },
            }
        "#,
                )
                .eval()?;
            Ok(Self {
                lua,
                spec,
                bindings: Bindings::default(),
            })
        }

        fn parser(&self) -> Parser<'_> {
            Parser {
                lua: &self.lua,
                bindings: &self.bindings,
                scope: Scope::Draft,
                spec: &self.spec,
                hints: None,
            }
        }
    }

    #[test]
    fn streams_isolate_prefixes_and_compose_register_operator_and_counts() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let parse = |keys: &str| parser.resolve(keys, Mode::Normal);
        let mut a = String::new();
        let mut b = String::new();
        for ch in "\"a2λ3i".chars() {
            let cmd = feed(&mut a, ch, parse)?.unwrap();
            assert!(matches!(cmd.action, Op::Pending(_)));
        }
        assert_eq!(
            parse(&a)?.unwrap().action,
            Op::Pending(Mode::OperatorPending)
        );
        assert_eq!(
            feed(&mut b, 's', parse)?.unwrap().action,
            Op::Begin(Shape::Block)
        );
        let cmd = feed(&mut a, 'x', parse)?.unwrap();
        assert_eq!(cmd.action, Op::Yank);
        assert_eq!(cmd.target, Target::Object("ix".into()));
        assert_eq!(
            (cmd.register, cmd.count, cmd.operator),
            (Some('a'), 6, Some('λ'))
        );
        assert!(a.is_empty() && b.is_empty());
        Ok(())
    }

    #[test]
    fn visual_bindings_toggle_or_switch_shape() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let block = Mode::Visual(Shape::Block);
        assert_eq!(parser.resolve("s", block)?.unwrap().action, Op::End);
        assert_eq!(
            parser.resolve("l", block)?.unwrap().action,
            Op::Begin(Shape::Line)
        );
        Ok(())
    }

    #[test]
    fn zero_motion_and_unicode_argument_survive_an_operator() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let parse = |keys: &str| parser.resolve(keys, Mode::Normal);
        assert_eq!(
            parse("λ0")?.unwrap().target,
            Target::Primitive("start".into())
        );
        assert_eq!(parse("λf界")?.unwrap().argument, Some('界'));
        Ok(())
    }

    #[test]
    fn large_counts_saturate_before_and_after_multiplication() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let parse = |keys: &str| parser.resolve(keys, Mode::Normal);
        assert_eq!(
            parse("999999999999999999999λ999λ")?.unwrap().count,
            MAX_COUNT
        );
        Ok(())
    }

    #[test]
    fn escape_cancels_a_prefix_before_exiting_visual_mode() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let parse = |keys: &str| parser.resolve(keys, Mode::Normal);
        let block = Mode::Visual(Shape::Block);
        assert_eq!(parser.resolve("i\x1b", block)?.unwrap().action, Op::Ignore);
        assert_eq!(parse("λi\x1b")?.unwrap().action, Op::Ignore);
        assert_eq!(parser.resolve("\x1b", block)?.unwrap().action, Op::Cancel);
        Ok(())
    }

    #[test]
    fn only_an_unclaimed_first_key_falls_through() -> Result<()> {
        let fixture = Fixture::new()?;
        let parser = fixture.parser();
        let parse = |keys: &str| parser.resolve(keys, Mode::Normal);
        let mut prefix = String::new();
        assert!(feed(&mut prefix, '?', parse)?.is_none());
        feed(&mut prefix, 'λ', parse)?;
        assert_eq!(feed(&mut prefix, '?', parse)?.unwrap().action, Op::Ignore);
        assert!(prefix.is_empty());
        assert!(feed(&mut prefix, '?', parse)?.is_none());
        Ok(())
    }
}
