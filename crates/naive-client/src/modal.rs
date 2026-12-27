//! Device-independent input state. One input stream owns one prefix.
//! Surface storage owns the anchor so switching windows preserves selections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Character,
    Line,
    Block,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Visual(Shape),
    OperatorPending,
}

impl Mode {
    pub fn indexed(selected: bool) -> Self {
        if selected {
            Self::Visual(Shape::Character)
        } else {
            Self::Normal
        }
    }

    pub fn toggle(self, shape: Shape) -> Op {
        if self == Self::Visual(shape) {
            Op::End
        } else {
            Op::Begin(shape)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Workspace,
    List,
    Draft { empty: bool },
    Field,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Op {
    #[default]
    Ignore,
    Pending(Mode),
    Cancel,
    Begin(Shape),
    End,
    Swap,
    Move,
    Select,
    Yank,
    Delete,
    Change,
    Callback,
    Operator,
    Put,
    Before,
    Repeat,
    Edit,
}

/// Plugin keys occupy separate namespaces from built-in edit primitives.
/// A motion, object and mapping can all have the same name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    None,
    Unit,
    Selection,
    Primitive(String),
    Motion(String),
    Object(String),
    Mapping(String),
    Span {
        first: usize,
        last: usize,
        shape: Shape,
        inclusive: bool,
        motion: bool,
    },
    Deferred(u64),
}

impl Target {
    pub fn primitive(&self) -> &str {
        match self {
            Self::Primitive(name) => name,
            Self::Unit => "unit",
            _ => "",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModalAction {
    pub action: Op,
    pub pending_operator: Option<Op>,
    pub target: Target,
    pub argument: Option<char>,
    pub operator: Option<char>,
    pub callback: Option<u64>,
    pub span: Option<(usize, usize)>,
    pub reader_key: Option<(String, u64)>,
    pub count: usize,
    pub register: Option<char>,
}

impl ModalAction {
    pub fn new(action: Op) -> Self {
        Self {
            action,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub text: String,
    pub kind: String,
}

/// Only an unclaimed first key may fall through to workspace shortcuts.
pub fn feed<E>(
    prefix: &mut String,
    key: char,
    resolve: impl FnOnce(&str) -> Result<Option<ModalAction>, E>,
) -> Result<Option<ModalAction>, E> {
    let claimed = !prefix.is_empty();
    prefix.push(key);
    let result = resolve(prefix);
    if !matches!(&result, Ok(Some(cmd)) if matches!(cmd.action, Op::Pending(_))) {
        prefix.clear();
    }
    match result {
        Ok(None) if claimed => Ok(Some(ModalAction::new(Op::Ignore))),
        other => other,
    }
}

/// The frontend supplies geometry and text. The runtime supplies the bindings.
pub enum TextView<'a> {
    Reader(i64),
    Draft {
        text: &'a str,
        revision: u64,
        cursor: usize,
        anchor: Option<usize>,
    },
}

pub enum Step {
    Pending(Mode),
    Action(ModalAction),
    Binding(crate::Binding),
    Pass,
}

pub trait TextStream {
    fn key(&mut self, view: TextView, mode: Mode, ch: char) -> Result<Step, String>;
    fn hint(&self) -> Option<(String, bool)>;
    /// Some(true) keeps draining, Some(false) consumes, None starts a new command.
    fn discard(&mut self, generation: i64, ch: char) -> Option<bool>;
    fn queued(&self) -> Option<char>;
    /// Consume a queued literal without trying normal-mode mappings.
    fn pop_literal(&mut self) -> Option<char>;
    fn pending(&self) -> bool;
    fn take_motion(&mut self) -> Option<ModalAction>;
}

pub trait Modal {
    fn refresh(
        self: std::rc::Rc<Self>,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        visual: Option<(usize, Shape)>,
    ) -> Option<ModalAction>;
    fn stream(self: std::rc::Rc<Self>) -> Box<dyn TextStream>;
    fn parse(
        &self,
        surface: Surface,
        keys: &str,
        mode: Mode,
    ) -> Result<Option<ModalAction>, String>;
    fn range(
        &self,
        cmd: &ModalAction,
        text: &str,
        cursor: usize,
        anchor: Option<usize>,
    ) -> Result<Option<(usize, usize)>, String>;
    fn read(&self, name: Option<char>) -> Result<Option<TextSelection>, String>;
    fn write(&self, name: Option<char>, value: TextSelection, session: usize)
    -> Result<(), String>;
}
