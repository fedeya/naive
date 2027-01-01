//! Bundle Lua modules by their require paths so adding a component needs no Rust edits.
#[path = "src/optional.rs"]
mod optional;

use std::{
    env, fs,
    path::{Path, PathBuf},
};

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
            if prefix != "naive.backends" {
                modules(&file, &name, sources);
            }
        } else if file.extension().is_some_and(|ext| ext == "lua")
            && (prefix != "naive.backends" || matches!(stem, "options" | "locate"))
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
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let runtime = Path::new("../../runtime");
    let dir = runtime.join("lua/naive");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut sources = String::from("[\n");
    modules(&dir, "naive", &mut sources);
    sources.push_str("]\n");
    fs::write(out.join("modules.rs"), sources).unwrap();

    let opt = runtime.join("pack/opt");
    println!("cargo::rerun-if-changed={}", opt.display());
    let entries = optional::entries(runtime).unwrap();
    let mut sources = String::from("[\n");
    for name in entries.keys() {
        modules(&opt.join(name), &format!("naive.{name}"), &mut sources);
    }
    sources.push_str("]\n");
    fs::write(out.join("optional_modules.rs"), sources).unwrap();
    let index = entries.into_iter().collect::<Vec<_>>();
    fs::write(out.join("optional.rs"), format!("{index:?}")).unwrap();
}
