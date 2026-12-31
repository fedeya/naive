//! Keep directory discovery and fuzzy path matching off the UI thread.
use crate::fuzzy::{Corpus, MatchOptions, SearchOptions};
use ignore::WalkBuilder;
use mlua::{Function, Lua};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

type Paths = Result<Vec<String>, String>;

struct Search {
    query: String,
    limit: usize,
    reply: tokio::sync::oneshot::Sender<Paths>,
}

struct FileIndex {
    paths: Vec<String>,
    corpus: Corpus,
}

impl FileIndex {
    fn open(base_path: String, cancelled: &AtomicBool) -> Result<Self, String> {
        let base = PathBuf::from(&base_path);
        let meta = std::fs::metadata(&base).map_err(|err| format!("{base_path}: {err}"))?;
        if !meta.is_dir() {
            return Err(format!("{base_path}: not a directory"));
        }
        let mut paths = Vec::new();
        let started = Instant::now();
        let walker = WalkBuilder::new(&base)
            .hidden(false)
            .require_git(false)
            .filter_entry(|entry| {
                !(entry.depth() > 0
                    && entry.file_type().is_some_and(|ft| ft.is_dir())
                    && entry.file_name() == ".git")
            })
            .build();
        for (seen, entry) in walker.enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return Err("File indexing cancelled".into());
            }
            if seen & 1023 == 0 && started.elapsed() > SCAN_TIMEOUT {
                return Err("File indexing timed out".into());
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(&base) else {
                continue;
            };
            let text = relative.to_string_lossy();
            #[cfg(windows)]
            let text = text.replace('\\', "/");
            #[cfg(not(windows))]
            let text = text.into_owned();
            if !text.is_empty() {
                paths.push(text);
            }
        }
        paths.sort();
        let corpus = Corpus::from_slice(
            &paths,
            MatchOptions {
                paths: true,
                ..Default::default()
            },
        );
        Ok(Self { paths, corpus })
    }

    fn search(&self, query: &str, limit: usize) -> Vec<String> {
        let hits = self.corpus.search(
            query,
            SearchOptions {
                matching: MatchOptions {
                    paths: true,
                    ..Default::default()
                },
                limit: Some(limit),
                positions: false,
            },
        );
        hits.into_iter()
            .map(|hit| self.paths[hit.index].clone())
            .collect()
    }
}

struct CancelGuard(Arc<AtomicBool>);

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub fn index(lua: &Lua, path: String) -> mlua::Result<Function> {
    let (send, receive) = mpsc::channel::<Search>();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancelled);
    std::thread::Builder::new()
        .name("file-index".into())
        .spawn(move || {
            let index = FileIndex::open(path, &worker_cancel);
            for request in receive {
                if request.reply.is_closed() {
                    continue;
                }
                let result = match &index {
                    Ok(index) => Ok(index.search(&request.query, request.limit)),
                    Err(err) => Err(err.clone()),
                };
                let _ = request.reply.send(result);
            }
        })
        .map_err(mlua::Error::external)?;
    let guard = Arc::new(CancelGuard(cancelled));
    lua.create_function(move |lua, (query, limit): (String, usize)| {
        if limit == 0 {
            return Err(mlua::Error::runtime(
                "Expected a positive file search limit",
            ));
        }
        let (reply, result) = tokio::sync::oneshot::channel();
        let mut request = Some((
            send.clone(),
            Search {
                query,
                limit,
                reply,
            },
        ));
        let mut result = Some((result, Arc::clone(&guard)));
        lua.create_function_mut(
            move |_, (cancel, wake): (bool, Option<mlua::AnyUserData>)| {
                if cancel {
                    result.take();
                    return Ok((true, None));
                }
                let wake = wake.ok_or_else(|| mlua::Error::runtime("Missing file search waker"))?;
                let wake = wake.borrow::<std::task::Waker>()?;
                let mut cx = std::task::Context::from_waker(&wake);
                let Some((rx, _guard)) = &mut result else {
                    return Ok((true, None));
                };
                match std::pin::Pin::new(rx).poll(&mut cx) {
                    std::task::Poll::Pending => {
                        if let Some((send, request)) = request.take() {
                            send.send(request)
                                .map_err(|_| mlua::Error::runtime("File index closed"))?;
                        }
                        Ok((false, None))
                    }
                    std::task::Poll::Ready(paths) => {
                        result.take();
                        let paths = paths.map_err(|_| mlua::Error::runtime("File index closed"))?;
                        Ok((true, Some(paths.map_err(mlua::Error::runtime)?)))
                    }
                }
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_search_returns_relative_paths_and_respects_ignores() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::create_dir(dir.path().join(".github")).unwrap();
        for path in [
            "src/composer.lua",
            "composer_old.lua",
            ".git/config",
            ".github/ci.yml",
        ] {
            std::fs::write(dir.path().join(path), "").unwrap();
        }
        std::fs::write(dir.path().join(".ignore"), "composer_old.lua\n").unwrap();
        let index =
            FileIndex::open(dir.path().to_str().unwrap().into(), &AtomicBool::new(false)).unwrap();
        assert_eq!(index.search("cmpsr", 10), ["src/composer.lua"]);
        assert_eq!(index.search("ci", 10), [".github/ci.yml"]);
        assert!(index.search("config", 10).is_empty());
    }

    #[test]
    fn missing_directory_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        assert!(
            FileIndex::open(missing.to_str().unwrap().into(), &AtomicBool::new(false)).is_err()
        );
    }
}
