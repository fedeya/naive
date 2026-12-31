//! The backend supplies presentation metadata separately from the streamed body.
use std::{ops::Deref, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Cheaply cloneable JSON payload. Avoids heap allocation when `Null`.
#[derive(Clone, Debug, Default)]
pub enum SharedValue {
    #[default]
    Null,
    Shared(Arc<serde_json::Value>),
}

static NULL_VALUE: serde_json::Value = serde_json::Value::Null;

impl SharedValue {
    pub fn as_value(&self) -> &serde_json::Value {
        match self {
            Self::Null => &NULL_VALUE,
            Self::Shared(arc) => arc,
        }
    }

    pub fn share(&self) -> Option<Arc<serde_json::Value>> {
        match self {
            Self::Null => None,
            Self::Shared(arc) => Some(Arc::clone(arc)),
        }
    }
}

impl Deref for SharedValue {
    type Target = serde_json::Value;

    fn deref(&self) -> &Self::Target {
        self.as_value()
    }
}

impl From<serde_json::Value> for SharedValue {
    fn from(value: serde_json::Value) -> Self {
        if value.is_null() {
            Self::Null
        } else {
            Self::Shared(Arc::new(value))
        }
    }
}

impl std::str::FromStr for SharedValue {
    type Err = serde_json::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(serde_json::from_str::<serde_json::Value>(s)?.into())
    }
}

impl PartialEq for SharedValue {
    fn eq(&self, other: &Self) -> bool {
        self.as_value() == other.as_value()
    }
}

impl Eq for SharedValue {}

impl PartialEq<serde_json::Value> for SharedValue {
    fn eq(&self, other: &serde_json::Value) -> bool {
        self.as_value() == other
    }
}

impl Serialize for SharedValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SharedValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(serde_json::Value::deserialize(deserializer)?.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemStatus {
    Running,
    Completed,
    Failed,
    Declined,
    Interrupted,
}
impl ItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Declined => "declined",
            Self::Interrupted => "interrupted",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "declined" => Some(Self::Declined),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemInfo {
    pub kind: String,
    pub status: ItemStatus,
    pub title: String,
    pub data: SharedValue,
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
            data: SharedValue::Null,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSnapshot {
    pub id: String,
    pub info: ItemInfo,
    /// None preserves accumulated output. An empty string explicitly clears it.
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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
