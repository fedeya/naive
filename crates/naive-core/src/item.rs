//! The backend supplies presentation metadata separately from the streamed body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Running,
    Completed,
    Failed,
    Declined,
    Interrupted,
}

/// Small RGBA samples and an optional handle to a cached full-size preview.
#[derive(Debug, PartialEq, Eq)]
pub struct ImagePreview {
    pub graphic: Option<String>,
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    pub rgba: String,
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

impl Item {
    /// Reasoning may expose only its timing, with no body to expand.
    pub fn is_foldable(&self) -> bool {
        self.info.is_tool() && (self.info.kind != "thinking" || !self.text.is_empty())
    }
}
