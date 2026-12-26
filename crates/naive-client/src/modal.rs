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
    pub target: Target,
    pub argument: Option<char>,
    pub operator: Option<char>,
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
pub trait Modal {
    fn parse_reader(&self, keys: &str, mode: Mode) -> Result<Option<ModalAction>, String>;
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
