//! Bundle Lua modules by their require paths so adding a component needs no Rust edits.
use std::{env, fs, path::Path};

#[path = "src/bundle.rs"]
mod bundle;

fn modules(dir: &Path, prefix: &str, sources: &mut String) {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for file in paths {
        let stem = file.file_stem().unwrap().to_str().unwrap();
        let name = if stem == "init" {
            prefix.to_owned()
        } else {
            format!("{prefix}.{stem}")
        };
        if file.is_dir() {
            if name != "naive.backends" {
                modules(&file, &name, sources);
            }
        } else if file.extension().is_some_and(|ext| ext == "lua")
            && !matches!(name.as_str(), "naive.rpc" | "naive.defaults.backends")
        {
            let path = file.to_str().unwrap();
            sources.push_str(&format!("({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {path:?}))),\n"));
        }
    }
}

fn main() {
    if env::var_os("CARGO_FEATURE_LIVE_LUA").is_some() {
        println!("cargo::rerun-if-changed=build.rs");
        return;
    }
    let dir = Path::new("../../runtime/lua/naive");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut sources = String::from("[\n");
    modules(dir, "naive", &mut sources);
    sources.push_str("]\n");
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    fs::write(out.join("modules.rs"), sources).unwrap();

    let root = Path::new("../..");
    for path in ["README.md", "docs", "examples", "runtime/types"] {
        println!("cargo::rerun-if-changed={}", root.join(path).display());
    }
    let mut files = String::from("[\n");
    for name in bundle::files(root) {
        files.push_str(&format!(
            "({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../\", {name:?}))),\n"
        ));
    }
    files.push_str("]\n");
    fs::write(out.join("files.rs"), files).unwrap();
}
