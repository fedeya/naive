//! Files that Naive ships. The build script embeds them and `live-lua` builds
//! read them from the checkout.
use std::{fs, path::Path};

/// Names relative to the repository, in order.
pub fn files(root: &Path) -> Vec<String> {
    let mut found = vec!["README.md".to_owned()];
    for (dir, extension) in [
        ("docs", "md"),
        ("examples", "lua"),
        ("runtime/lua/naive", "lua"),
        ("runtime/types", "lua"),
    ] {
        walk(root, dir, extension, &mut found);
    }
    found
}

fn walk(root: &Path, dir: &str, extension: &str, found: &mut Vec<String>) {
    let mut names: Vec<_> = fs::read_dir(root.join(dir))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        let path = format!("{dir}/{name}");
        if root.join(&path).is_dir() {
            walk(root, &path, extension, found);
        } else if Path::new(&name).extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
}
