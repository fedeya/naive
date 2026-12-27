use super::*;
use std::collections::HashSet;

#[derive(PartialEq)]
pub(super) enum Version {
    Text(String),
    Integer(i64),
}

#[derive(PartialEq)]
pub(super) struct SourceLine {
    pub id: String,
    pub text: String,
    pub spans: Vec<Span>,
    pub version: Option<Version>,
    pub prefix: Option<Span>,
    pub continuation: Option<Span>,
    pub fill: Option<Span>,
}

#[derive(PartialEq)]
pub(super) struct Item {
    pub id: Rc<str>,
    pub parent: Option<String>,
    pub lines: Vec<SourceLine>,
    pub limit: Option<Function>,
    pub folded: bool,
    pub foldable: bool,
    pub words: bool,
    pub preview: Option<Span>,
    pub open: Option<Span>,
    pub closed: Option<Span>,
    pub leaf: Option<Span>,
}

impl Item {
    /// Compare everything but the lines.
    pub fn same_settings(&self, other: &Self) -> bool {
        let Self {
            id,
            parent,
            lines: _,
            limit,
            folded,
            foldable,
            words,
            preview,
            open,
            closed,
            leaf,
        } = self;
        *id == other.id
            && *parent == other.parent
            && *limit == other.limit
            && *folded == other.folded
            && *foldable == other.foldable
            && *words == other.words
            && *preview == other.preview
            && *open == other.open
            && *closed == other.closed
            && *leaf == other.leaf
    }
}

fn id(t: &Table) -> Result<String> {
    match t.get::<Value>("id")? {
        Value::String(s) if !s.as_bytes().is_empty() => Ok(s.to_str()?.to_string()),
        _ => Err(Error::runtime("expected a nonempty string ID")),
    }
}
pub(super) fn span(t: Table) -> Result<Span> {
    let Value::String(text) = t.get("text")? else {
        return Err(Error::runtime("expected a UTF-8 source line"));
    };
    let text = text.to_str()?.to_string();
    if text.contains(['\n', '\r']) {
        return Err(Error::runtime("expected a UTF-8 source line"));
    }
    let style = match t.get::<Value>("style")? {
        Value::Nil => String::new(),
        Value::String(s) => s.to_str()?.to_string(),
        _ => return Err(Error::runtime("expected a highlight name")),
    };
    Ok(Span {
        text,
        style,
        bold: t.get("bold")?,
        italic: t.get("italic")?,
    })
}
fn part(t: &Table, k: &str) -> Result<Option<Span>> {
    t.get::<Option<Table>>(k)?.map(span).transpose()
}
fn parse(t: Table) -> Result<Rc<Item>> {
    let mut lines = vec![];
    let mut seen = HashSet::new();
    for row in t.get::<Table>("lines")?.sequence_values::<Table>() {
        let row = row?;
        let name = id(&row)?;
        if !seen.insert(name.clone()) {
            return Err(Error::runtime("duplicate line ID"));
        }
        let spans = if let Some(parts) = row.get::<Option<Table>>("spans")? {
            if row.contains_key("text")? {
                return Err(Error::runtime("supply text or spans"));
            }
            parts
                .sequence_values::<Table>()
                .map(|s| span(s?))
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![span(row.clone())?]
        };
        let text: String = spans.iter().map(|p| p.text.as_str()).collect();
        let version = match row.get("version")? {
            Value::Nil => None,
            Value::Integer(n) => Some(Version::Integer(n)),
            Value::String(s) => Some(Version::Text(s.to_str()?.to_string())),
            _ => return Err(Error::runtime("expected a string or integer version")),
        };
        let prefix = part(&row, "prefix")?;
        let continuation = part(&row, "continuation")?;
        let fill = part(&row, "fill")?;
        if continuation
            .as_ref()
            .is_some_and(|c| Some(c.text.width()) != prefix.as_ref().map(|p| p.text.width()))
        {
            return Err(Error::runtime("expected equal prefix widths"));
        }
        if fill
            .as_ref()
            .is_some_and(|f| f.text.width() != 1 || !text.is_empty())
        {
            return Err(Error::runtime("expected a one-cell fill on an empty line"));
        }
        lines.push(SourceLine {
            id: name,
            text,
            spans,
            version,
            prefix,
            continuation,
            fill,
        });
    }
    if lines.is_empty() {
        return Err(Error::runtime("expected at least one line"));
    }
    let limit = t.get("line_limit")?;
    let foldable = t.get::<Option<bool>>("foldable")? != Some(false);
    if Option::<Function>::is_some(&limit) && (foldable || lines.iter().any(|l| !l.text.is_empty()))
    {
        return Err(Error::runtime("expected a nonfolding placeholder"));
    }
    let (open, closed, leaf) = if let Some(g) = t.get::<Option<Table>>("gutter")? {
        let open = span(g.get("open")?)?;
        let closed = part(&g, "closed")?;
        let leaf = part(&g, "leaf")?;
        if closed
            .iter()
            .chain(&leaf)
            .any(|s| s.text.width() != open.text.width())
        {
            return Err(Error::runtime("expected equal gutter widths"));
        }
        (Some(open), closed, leaf)
    } else {
        (None, None, None)
    };
    Ok(Rc::new(Item {
        id: id(&t)?.into(),
        lines,
        limit,
        foldable,
        open,
        closed,
        leaf,
        parent: t.get("parent")?,
        folded: t.get("folded")?,
        words: t.get("wrap_words")?,
        preview: part(&t, "preview")?,
    }))
}

#[derive(Default)]
pub(super) struct Store {
    pub revision: u64,
    pub items: Vec<Rc<Item>>,
    pub ids: Rc<HashMap<Rc<str>, usize>>,
    pub parents: HashSet<Rc<str>>,
}
impl Store {
    fn commit(&mut self, mut items: Vec<Rc<Item>>) -> Result<u64> {
        let mut ids = HashMap::with_capacity(items.len());
        let mut parents = HashSet::new();
        for (i, item) in items.iter_mut().enumerate() {
            if let Some(parent) = &item.parent {
                let Some((key, _)) = ids.get_key_value(parent.as_str()) else {
                    return Err(Error::runtime("parent must precede its children"));
                };
                parents.insert(Rc::clone(key));
            }
            if ids.insert(Rc::clone(&item.id), i).is_some() {
                return Err(Error::runtime("duplicate item ID"));
            }
            if let Some(&j) = self.ids.get(&item.id)
                && !Rc::ptr_eq(&self.items[j], item)
                && self.items[j] == *item
            {
                *item = Rc::clone(&self.items[j])
            }
        }
        self.items = items;
        self.ids = Rc::new(ids);
        self.parents = parents;
        self.revision += 1;
        Ok(self.revision)
    }
    fn patch(&mut self, base: u64, ops: Table) -> Result<Option<u64>> {
        if base != self.revision {
            return Ok(None);
        }
        for entry in ops.pairs::<String, Table>() {
            let (key, array) = entry?;
            if !matches!(key.as_str(), "updated" | "inserted" | "removed" | "moved") {
                return Err(Error::runtime("unknown patch operation"));
            }
            let len = array.raw_len();
            let mut count = 0;
            for pair in array.pairs::<Value, Value>() {
                if !matches!(pair?.0, Value::Integer(i) if i > 0 && i as usize <= len) {
                    return Err(Error::runtime(format!("expected a dense array for {key}")));
                }
                count += 1;
            }
            if count != len {
                return Err(Error::runtime(format!("expected a dense array for {key}")));
            }
        }
        let mut updates = vec![];
        let mut seen = HashSet::new();
        let mut structural = false;
        for t in ops
            .raw_get::<Option<Vec<Table>>>("updated")?
            .unwrap_or_default()
        {
            let item = parse(t)?;
            let i = *self
                .ids
                .get(&item.id)
                .ok_or_else(|| Error::runtime("unknown update"))?;
            if !seen.insert(i) {
                return Err(Error::runtime("duplicate update"));
            }
            structural |= self.items[i].parent != item.parent;
            if self.items[i] != item {
                updates.push((i, item))
            }
        }
        if !structural
            && !ops.contains_key("removed")?
            && !ops.contains_key("inserted")?
            && !ops.contains_key("moved")?
        {
            for (i, item) in updates {
                self.items[i] = item
            }
            self.revision += 1;
            return Ok(Some(self.revision));
        }
        let mut items = self.items.clone();
        for (i, item) in updates {
            items[i] = item
        }
        for key in ops
            .raw_get::<Option<Vec<String>>>("removed")?
            .unwrap_or_default()
        {
            let i = items
                .iter()
                .position(|x| *x.id == key)
                .ok_or_else(|| Error::runtime("unknown removal"))?;
            items.remove(i);
        }
        for op in ["moved", "inserted"] {
            for t in ops.raw_get::<Option<Vec<Table>>>(op)?.unwrap_or_default() {
                let item = if op == "moved" {
                    let key = id(&t)?;
                    let i = items
                        .iter()
                        .position(|x| *x.id == key)
                        .ok_or_else(|| Error::runtime("unknown move"))?;
                    items.remove(i)
                } else {
                    parse(t.get("item")?)?
                };
                let at = match t.get::<Value>("index")? {
                    Value::Nil => items.len() + 1,
                    Value::Integer(i) if i > 0 => i as usize,
                    _ => return Err(Error::runtime("invalid patch index")),
                };
                if at == 0 || at > items.len() + 1 {
                    return Err(Error::runtime("invalid patch index"));
                }
                items.insert(at - 1, item);
            }
        }
        self.commit(items).map(Some)
    }
}
impl UserData for Store {
    fn add_methods<M: mlua::UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("replace", |_, s, items: Table| {
            s.commit(
                items
                    .sequence_values::<Table>()
                    .map(|t| parse(t?))
                    .collect::<Result<_>>()?,
            )
        });
        m.add_method_mut("patch", |_, s, (base, ops): (u64, Table)| {
            s.patch(base, ops)
        });
    }
}
