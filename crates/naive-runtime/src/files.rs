//! Keep directory discovery, FFF locks and fuzzy matching off the UI thread.
use fff_search::{
    FilePickerOptions, FuzzySearchOptions, PaginationArgs, QueryParser, SharedFilePicker,
    SharedFrecency, file_picker::FilePicker,
};
use mlua::{Function, Lua};
use std::{sync::mpsc, time::Duration};

type Paths = Result<Vec<String>, String>;

struct Search {
    query: String,
    limit: usize,
    reply: mpsc::Sender<Paths>,
}

fn open(base_path: String) -> Result<SharedFilePicker, String> {
    let index = SharedFilePicker::default();
    FilePicker::new_with_shared_state(
        index.clone(),
        SharedFrecency::default(),
        FilePickerOptions {
            base_path,
            ..Default::default()
        },
    )
    .map_err(|err| err.to_string())?;
    if !index.wait_for_scan(Duration::from_secs(30)) {
        index.cancel();
        return Err("File indexing timed out".into());
    }
    Ok(index)
}

fn search(index: &SharedFilePicker, text: &str, limit: usize) -> Paths {
    let guard = index.read().map_err(|err| err.to_string())?;
    let picker = guard.as_ref().ok_or("File index unavailable")?;
    let parser = QueryParser::default();
    let query = parser.parse(text);
    let result = picker.fuzzy_search(
        &query,
        None,
        FuzzySearchOptions {
            pagination: PaginationArgs { offset: 0, limit },
            ..Default::default()
        },
    );
    Ok(result
        .items
        .iter()
        .map(|file| file.relative_path(picker))
        .collect())
}

pub fn list_files(path: String, query: &str, limit: usize) -> Result<Vec<String>, String> {
    let index = open(path)?;
    let result = search(&index, query, limit);
    index.cancel();
    result
}
pub fn index(lua: &Lua, path: String) -> mlua::Result<Function> {
    let (send, receive) = mpsc::channel::<Search>();
    std::thread::Builder::new()
        .name("file-index".into())
        .spawn(move || {
            let index = open(path);
            for request in receive {
                let result = match &index {
                    Ok(index) => search(index, &request.query, request.limit),
                    Err(err) => Err(err.clone()),
                };
                let _ = request.reply.send(result);
            }
        })
        .map_err(mlua::Error::external)?;
    lua.create_function(move |lua, (query, limit): (String, usize)| {
        if limit == 0 {
            return Err(mlua::Error::runtime(
                "Expected a positive file search limit",
            ));
        }
        let (reply, result) = mpsc::channel();
        send.send(Search {
            query,
            limit,
            reply,
        })
        .map_err(|_| mlua::Error::runtime("File index closed"))?;
        lua.create_function(move |_, ()| match result.try_recv() {
            Ok(Ok(paths)) => Ok(Some(paths)),
            Ok(Err(err)) => Err(mlua::Error::runtime(err)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(mlua::Error::runtime("File index closed")),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_search_returns_relative_paths_and_respects_ignores() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        for path in ["src/composer.lua", "composer_old.lua"] {
            std::fs::write(dir.path().join(path), "").unwrap();
        }
        std::fs::write(dir.path().join(".ignore"), "composer_old.lua\n").unwrap();
        let index = open(dir.path().to_str().unwrap().into()).unwrap();
        assert_eq!(search(&index, "cmpsr", 10).unwrap(), ["src/composer.lua"]);
    }
}
