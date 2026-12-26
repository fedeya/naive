//! Read the same entry points at build time and in live Lua checkouts.
use std::{
    collections::BTreeMap,
    fs, io,
    io::{BufRead, BufReader},
    path::Path,
};

pub fn entries(runtime: &Path) -> io::Result<BTreeMap<String, (String, String)>> {
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir(runtime.join("pack/opt"))? {
        let dir = entry?.path();
        // A package can have one entry point or one for each role.
        let Some(path) = ["init.lua", "client.lua", "daemon.lua"]
            .map(|file| dir.join(file))
            .into_iter()
            .find(|path| path.is_file())
        else {
            continue;
        };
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
        let readme = match fs::read_to_string(dir.join("README.md")) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        entries.insert(name.into_owned(), (line, readme));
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
        fs::write(opt.join("board/README.md"), "# Board").unwrap();
        fs::create_dir_all(opt.join("plain")).unwrap();
        fs::write(opt.join("plain/init.lua"), "return {}").unwrap();
        fs::create_dir_all(opt.join("split")).unwrap();
        fs::write(opt.join("split/daemon.lua"), "-- Only tools\nreturn {}").unwrap();
        let index = entries(root.path()).unwrap();
        assert_eq!(index.len(), 3);
        assert_eq!(index["split"].0, "-- Only tools\n");
        assert_eq!(index["board"].0, "-- Notes\n");
        assert_eq!(index["board"].1, "# Board");
        assert!(index["plain"].1.is_empty());
        fs::create_dir_all(root.path().join("lua/naive/board")).unwrap();
        assert!(entries(root.path()).is_err());
    }
}
