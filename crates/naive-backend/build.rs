//! Bundle backend Lua modules by their require paths so adding a module needs no Rust edits.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const SHARED: [(&str, &str); 3] = [
    ("naive.rpc", "../../runtime/lua/naive/rpc.lua"),
    (
        "naive.link_target",
        "../../runtime/lua/naive/link_target.lua",
    ),
    ("naive.video", "../../runtime/lua/naive/video.lua"),
];

fn entry(name: &str, path: &str, sources: &mut String) {
    let normalized = path.replace('\\', "/");
    sources.push_str(&format!(
        "({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {normalized:?}))),\n"
    ));
}

fn collect(dir: &Path, prefix: &str, sources: &mut String) {
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for file in paths {
        let Some(file_name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if file_name.starts_with('.') {
            continue;
        }
        if file.is_dir() {
            collect(&file, &format!("{prefix}.{file_name}"), sources);
        } else if file.extension().is_some_and(|ext| ext == "lua") {
            let stem = file.file_stem().unwrap().to_str().unwrap();
            let name = if stem == "init" {
                prefix.to_owned()
            } else {
                format!("{prefix}.{stem}")
            };
            println!("cargo::rerun-if-changed={}", file.display());
            entry(&name, file.to_str().unwrap(), sources);
        }
    }
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut sources = String::from("[\n");
    for (name, path) in SHARED {
        println!("cargo::rerun-if-changed={path}");
        entry(name, path, &mut sources);
    }
    collect(
        Path::new("../../runtime/lua/naive/backends"),
        "naive.backends",
        &mut sources,
    );
    sources.push_str("]\n");
    fs::write(out.join("modules.rs"), sources).unwrap();
}
