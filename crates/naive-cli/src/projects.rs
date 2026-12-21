use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub fn roots() -> Vec<PathBuf> {
    match env::var_os("NAIVE_PROJECTS") {
        Some(paths) => env::split_paths(&paths)
            .filter(|p| !p.as_os_str().is_empty())
            .collect(),
        None => env::home_dir()
            .map(|home| home.join("pro"))
            .into_iter()
            .collect(),
    }
}

/// Look one level below each root. Opening a project is a separate, explicit action.
pub fn discover(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for root in roots {
        // Match the resolved paths of already-open sessions, including when
        // a search root itself is a symlink.
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let mut path = entry.path();
            if entry.file_type().is_ok_and(|ty| ty.is_symlink()) {
                let Ok(resolved) = path.canonicalize() else {
                    continue;
                };
                path = resolved;
            }
            if path.is_dir() {
                paths.push(path);
            }
        }
    }
    paths
}

/// A relative path starts where the user ran `naive`.
pub async fn resolve(base: &Path, path: &Path) -> io::Result<PathBuf> {
    let expanded = match (path.strip_prefix("~"), env::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => base.join(path),
    };
    let path = tokio::fs::canonicalize(expanded).await?;
    if !tokio::fs::metadata(&path).await?.is_dir() {
        return Err(io::Error::from(io::ErrorKind::NotADirectory));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_root_can_contain_non_git_projects_and_files() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("app");
        let file = tmp.path().join("readme");
        fs::create_dir(&app).unwrap();
        fs::create_dir(tmp.path().join(".cache")).unwrap();
        fs::write(&file, "").unwrap();
        assert_eq!(
            discover(&[tmp.path().to_owned()]),
            [app.canonicalize().unwrap()]
        );
        assert_eq!(
            resolve(&app, Path::new("../app")).await.unwrap(),
            app.canonicalize().unwrap()
        );
        assert!(resolve(&app, &file).await.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn discovery_uses_the_same_paths_as_open_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("projects");
        let app = tmp.path().join("app");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&app).unwrap();
        std::os::unix::fs::symlink(&app, root.join("alias")).unwrap();
        assert_eq!(discover(&[root]), [app.canonicalize().unwrap()]);
    }
}
