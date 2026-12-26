//! Read the same entry points at build time and in live Lua checkouts.
use std::{
    collections::BTreeMap,
    fs, io,
    io::{BufRead, BufReader},
    path::Path,
};

pub fn entries(runtime: &Path) -> io::Result<BTreeMap<String, String>> {
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir(runtime.join("pack/opt"))? {
        let dir = entry?.path();
        let path = dir.join("init.lua");
        if !path.is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy();
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            continue;
        }
        let base = runtime.join("lua/naive").join(name.as_ref());
        if base.is_dir() || base.with_extension("lua").exists() {
            return Err(io::Error::other(format!(
                "optional plugin shadows naive.{name}"
            )));
        }
        let mut line = String::new();
        BufReader::new(fs::File::open(path)?).read_line(&mut line)?;
        entries.insert(name.into_owned(), line);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_only_entry_points_and_rejects_shadowing() {
        let root = tempfile::tempdir().unwrap();
        let opt = root.path().join("pack/opt");
        fs::create_dir_all(opt.join("board")).unwrap();
        fs::create_dir_all(opt.join("empty")).unwrap();
        fs::write(opt.join("board/init.lua"), "-- Notes\nerror('unexpected')").unwrap();
        fs::write(opt.join("board/view.lua"), "return {}").unwrap();
        let index = entries(root.path()).unwrap();
        assert_eq!(index.len(), 1);
        assert_eq!(index["board"], "-- Notes\n");
        fs::create_dir_all(root.path().join("lua/naive/board")).unwrap();
        assert!(entries(root.path()).is_err());
    }
}
