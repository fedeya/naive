use std::path::Path;

/// A filesystem root may not have a final component.
pub fn project_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

/// A presentation snapshot. The host retains the original objects and callbacks.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub detail: String,
    pub marked: bool,
}

#[derive(Default)]
pub struct Picker {
    pub header: String,
    pub prompt: String,
    pub placeholder: String,
    pub action: String,
    pub empty: String,
    pub query: String,
    pub selected: usize,
    /// Without a filter, select the marked row instead of the first one.
    pub start_on_marked: bool,
    pub rows: Vec<Choice>,
    pub(crate) scan: Option<u64>,
    pub(crate) confirm_on_discovery: bool,
}

impl Picker {
    /// Carry input from a loading screen to the selector built by its callback.
    pub fn inherit_query(&mut self, loading: &Self) {
        self.query.clone_from(&loading.query);
        self.confirm_on_discovery = loading.confirm_on_discovery;
    }

    pub fn searching(&self) -> bool {
        self.scan.is_some()
    }
}
