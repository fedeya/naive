use super::*;

fn run(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let lua = Lua::new();
    let root = fs::canonicalize(dir.path()).unwrap();
    lua.globals().set("fs", fs_api(&lua).unwrap()).unwrap();
    lua.globals().set("root", root).unwrap();
    lua.load(script).exec().unwrap();
    dir
}

#[test]
fn reads_and_writes_bytes_and_reports_errors_as_values() {
    run(r#"
        local path = root .. "/data.bin"
        assert(fs.write(path, "\0\255\n") == true and fs.read(path) == "\0\255\n")
        assert(fs.write(path, "b", { append = true }) and fs.read(path) == "\0\255\nb")
        local value, message, code = fs.read(root .. "/missing")
        assert(value == nil and message:find(root, 1, true) and code == "not_found")
        assert(select(3, fs.read(root)) == "is_directory")
        assert(select(3, fs.write(root, "x")) == "is_directory")
        assert(select(3, fs.write(root .. "/missing/file", "x")) == "not_found")
        for _, name in ipairs({ "stat", "list", "read", "mkdir", "remove", "readlink", "realpath", "lock" }) do
          assert(select(3, fs[name]("relative")) == "invalid", name)
        end
        assert(select(3, fs.write("relative", "x")) == "invalid")
        assert(select(3, fs.rename(path, "relative")) == "invalid")
        assert(fs.stat(path), "a refused rename keeps the file")
    "#);
}

#[test]
fn replacing_a_file_keeps_its_symlink_and_permissions() {
    run(r#"
        local real, link = root .. "/real", root .. "/link"
        assert(fs.write(real, "old", { mode = "600" }))
        assert(fs.symlink("real", link))
        assert(fs.write(link, "new"))
        assert(fs.read(real) == "new" and fs.stat(real).mode == "600")
        assert(fs.stat(link, { follow = false }).type == "link" and fs.readlink(link) == "real")
        assert(fs.realpath(link) == real)
        assert(#fs.list(root) == 2, "no temporary files left")
        assert(not pcall(fs.write, real, "x", { mode = "9" }))
        assert(not pcall(fs.write, real, "x", { append = true, exclusive = true }))
    "#);
}

#[test]
fn an_exclusive_write_never_replaces_a_file() {
    run(r#"
        local path = root .. "/claim"
        assert(fs.write(path, "first", { exclusive = true }))
        assert(select(3, fs.write(path, "second", { exclusive = true })) == "exists")
        assert(fs.read(path) == "first" and #fs.list(root) == 1)
        assert(fs.symlink("nowhere", root .. "/dangling"))
        assert(select(3, fs.write(root .. "/dangling", "x", { exclusive = true })) == "exists")
    "#);
}

#[test]
fn a_read_only_file_stays_read_only() {
    if rustix::process::getuid().is_root() {
        return;
    }
    run(r#"
        local path = root .. "/file"
        assert(fs.write(path, "old") and fs.chmod(path, "400"))
        assert(select(3, fs.write(path, "new")) == "denied")
        assert(fs.read(path) == "old")
    "#);
}

#[test]
fn removing_never_follows_a_symlink() {
    run(r#"
        local outside, tree = root .. "/outside", root .. "/tree"
        assert(fs.mkdir(outside) and fs.write(outside .. "/keep", "x"))
        assert(fs.mkdir(tree .. "/a/b") and fs.mkdir(tree .. "/a/b"))
        assert(fs.symlink(outside, tree .. "/a/link"))
        assert(select(3, fs.remove(tree)) == "not_empty")
        assert(fs.remove(tree, { recursive = true }) and not fs.stat(tree))
        assert(fs.symlink(outside, tree) and fs.remove(tree, { recursive = true }))
        assert(fs.read(outside .. "/keep") == "x")
        assert(select(3, fs.remove(tree)) == "not_found")
        assert(select(3, fs.remove("/", { recursive = true })) == "invalid")
        assert(select(3, fs.remove("/tmp/../..", { recursive = true })) == "invalid")
    "#);
}

#[test]
fn copies_lists_and_creates_temporary_directories() {
    run(r#"
        assert(fs.write(root .. "/b", "text") and fs.mkdir(root .. "/a", { mode = "700" }))
        assert(fs.copy(root .. "/b", root .. "/c") and fs.read(root .. "/c") == "text")
        assert(fs.copy(root .. "/b", root .. "/b") and fs.read(root .. "/b") == "text")
        assert(fs.rename(root .. "/c", root .. "/a/c"))
        local rows = fs.list(root)
        assert(#rows == 2 and rows[1].name == "a" and rows[1].type == "directory")
        assert(rows[2].name == "b" and rows[2].type == "file")
        assert(fs.stat(root .. "/a").mode == "700")
        local one, two = fs.tempdir(root, "run-"), fs.tempdir(root, "run-")
        assert(one ~= two and fs.basename(one):find("^run%-%w%w%w%w%w%w%w%w$"))
        assert(fs.stat(one).type == "directory" and fs.stat(one).mode == "700")
        assert(not pcall(fs.tempdir, root, "../run-"))
    "#);
}

#[test]
fn a_pipe_cannot_block_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(made.unwrap().success());
    assert_eq!(read(&path).unwrap_err().kind(), ErrorKind::InvalidInput);
    assert!(write(&path, b"x", None, false).is_err());
    assert!(append(&path, b"x", None).is_err());
    assert!(copy(&path, &dir.path().join("copy")).is_err());
    assert!(lock(&path).is_err());
}

#[test]
fn a_lock_has_one_owner_until_its_release() {
    run(r#"
        local path = root .. "/lock"
        local first = assert(fs.lock(path))
        assert(select(3, fs.lock(path)) == "locked")
        first:release()
        first:release()
        do
          local second <close> = assert(fs.lock(path))
          assert(select(3, fs.lock(path)) == "locked")
        end
        assert(not pcall(function()
          local third <close> = assert(fs.lock(path))
          error("failed while holding it")
        end))
        assert(fs.lock(path))
    "#);
}

#[test]
fn releasing_a_lock_frees_it_while_a_program_still_shares_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lock");
    let file = lock(&path).unwrap();
    // What a child holds between fork and exec.
    let _shared = file.try_clone().unwrap();
    let mut owner = Lock(Some(file));
    assert_eq!(lock(&path).unwrap_err().kind(), ErrorKind::WouldBlock);
    owner.release();
    drop(lock(&path).unwrap());
}

#[test]
fn path_helpers_handle_roots_dots_and_trailing_slashes() {
    run(r#"
        local function eq(want, got) assert(want == got, tostring(want) .. " ~= " .. tostring(got)) end
        eq("/a/b/c", fs.join("/a/", "b", "", "c"))
        eq("/b", fs.join("/a", "/b"))
        eq("/a", fs.join("/", "a"))
        eq("/a/c", fs.normalize("/a//b/.././c/"))
        eq("/", fs.normalize("/../.."))
        eq("../../a", fs.normalize("../../a"))
        eq(".", fs.normalize("a/.."))
        eq("/work/src", fs.normalize("./src", "/work"))
        eq("/abs", fs.normalize("/abs", "/work"))
        eq(os.getenv("HOME") .. "/x", fs.normalize("~/x", "/work"))
        eq("~x", fs.normalize("~x"))
        eq("c", fs.basename("/a/c/"))
        eq("/", fs.basename("/"))
        eq("/a", fs.dirname("/a/b/"))
        eq("/", fs.dirname("/a"))
        eq("/", fs.dirname("/"))
        eq(".", fs.dirname("a"))
        eq("gz", fs.extension("/a.b/c.tar.gz"))
        eq(nil, fs.extension("/a.b/.env"))
        eq("b/c", fs.relative("/a/b/c", "/a/"))
        eq(".", fs.relative("/a", "/a"))
        eq(nil, fs.relative("/ab", "/a"))
        eq("a", fs.relative("/a", "/"))
        assert(fs.mkdir(root .. "/repo/src/deep") and fs.mkdir(root .. "/repo/.git"))
        eq(root .. "/repo", fs.root(root .. "/repo/src/deep", { "missing-marker", ".git" }))
        eq(nil, fs.root(root .. "/repo", "missing-marker-1f0c"))
    "#);
}
