//! The backend supplies presentation metadata separately from the streamed body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Running,
    Completed,
    Failed,
    Declined,
    Interrupted,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ItemInfo {
    pub kind: String,
    pub status: ItemStatus,
    pub title: String,
    pub data: serde_json::Value,
}

impl ItemInfo {
    pub fn is_tool(&self) -> bool {
        !matches!(self.kind.as_str(), "message" | "prompt")
    }

    pub fn message(status: ItemStatus) -> Self {
        Self {
            kind: "message".into(),
            status,
            title: String::new(),
            data: serde_json::Value::Null,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ItemSnapshot {
    pub id: String,
    pub info: ItemInfo,
    /// None preserves accumulated output. An empty string explicitly clears it.
    pub text: Option<String>,
}

#[derive(Debug)]
pub struct Item {
    pub id: String,
    pub info: ItemInfo,
    pub text: String,
    pub revision: u64,
}
